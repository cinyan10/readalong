#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TtsSettings {
    pub url: String,
    pub token: String,
    pub engine: String,
}

impl Default for TtsSettings {
    fn default() -> Self {
        Self {
            url: String::new(),
            token: String::new(),
            engine: "qwen".into(),
        }
    }
}

fn read_tts_settings(data_dir: &Path) -> Result<TtsSettings, String> {
    let path = data_dir.join("tts-settings.json");
    if !path.exists() {
        return Ok(TtsSettings::default());
    }
    serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_tts_settings(state: State<'_, AppState>) -> Result<TtsSettings, String> {
    read_tts_settings(&state.data_dir)
}

#[tauri::command]
pub async fn save_tts_settings(
    settings: TtsSettings,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let _guard = state.audio_generation.try_lock().map_err(|_| {
        "Wait for audio generation to finish before changing the server.".to_string()
    })?;
    if !["qwen", "kokoro"].contains(&settings.engine.as_str()) {
        return Err("Choose Qwen or Kokoro.".into());
    }
    if !settings.url.is_empty() {
        let url = reqwest::Url::parse(&settings.url)
            .map_err(|_| "Enter a valid server URL.".to_string())?;
        if !["http", "https"].contains(&url.scheme())
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("Enter an HTTP server URL without credentials.".into());
        }
        if settings.token.trim().is_empty() {
            return Err("Enter the server access token.".into());
        }
    }
    let path = state.data_dir.join("tts-settings.json");
    let temporary = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    use std::io::Write;
    file.write_all(&serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    fs::rename(temporary, path).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_tts_connection(settings: TtsSettings) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(format!("{}/v1/voices", settings.url.trim_end_matches('/')))
        .bearer_auth(&settings.token)
        .send()
        .await
        .map_err(|_| {
            "Unable to reach the PC. Check its address, launcher, and firewall.".to_string()
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "Server connection failed (HTTP {}).",
            response.status()
        ));
    }
    Ok("Connected to the audio server.".into())
}

fn audio_voice(connection: &rusqlite::Connection, book_id: i64) -> Result<String, String> {
    let data_dir = Path::new(connection.path().ok_or("Database path unavailable.")?)
        .parent()
        .ok_or("Database directory unavailable.")?;
    let settings = read_tts_settings(data_dir)?;
    if settings.url.is_empty() {
        return Ok(DEFAULT_AUDIO_VOICE.into());
    }
    let hash: String = connection
        .query_row(
            "SELECT content_hash FROM books WHERE id = ?",
            [book_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let path = data_dir.join("book-audio").join(hash).join("manifest.json");
    if !path.exists() {
        return Ok(DEFAULT_AUDIO_VOICE.into());
    }
    let plan = fs::read(path).map_err(|e| e.to_string())?;
    Ok(remote_audio_voice(&settings.engine, &plan))
}

fn remote_audio_voice(engine: &str, plan: &[u8]) -> String {
    format!("remote-{engine}-{}", hash_text(&format!("{}\nparagraph_pause_seconds={PARAGRAPH_SILENCE_SECONDS:.2}", String::from_utf8_lossy(plan))))
}

#[tauri::command]
pub fn get_tts_revision(book_id: i64, state: State<'_, AppState>) -> Result<String, String> {
    let connection = state
        .db
        .lock()
        .map_err(|_| "Database lock failed.".to_string())?;
    tts_revision(&connection, &state.data_dir, book_id)
}

fn tts_revision(
    connection: &rusqlite::Connection,
    data_dir: &Path,
    book_id: i64,
) -> Result<String, String> {
    Ok(hash_text(&format!(
        "{}:{}",
        audio_voice(connection, book_id)?,
        serde_json::to_string(&read_tts_settings(data_dir)?).map_err(|e| e.to_string())?
    )))
}

fn generator_request_json(
    request: &GeneratorRequest,
    data_dir: &Path,
    book_part: Option<(i64, &Path)>,
) -> Result<Vec<u8>, String> {
    let mut value = serde_json::to_value(request).map_err(|e| e.to_string())?;
    value["paragraph_pause_seconds"] = PARAGRAPH_SILENCE_SECONDS.into();
    value["cancel_path"] = data_dir.join("audio-generation.stop").to_string_lossy().to_string().into();
    let settings = read_tts_settings(data_dir)?;
    if !settings.url.is_empty() {
        let plan_path = if let Some((id, _)) = book_part {
            let connection = rusqlite::Connection::open_with_flags(
                data_dir.join("readalong.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .map_err(|e| e.to_string())?;
            let hash: String = connection
                .query_row("SELECT content_hash FROM books WHERE id=?", [id], |r| {
                    r.get(0)
                })
                .map_err(|e| e.to_string())?;
            Some(data_dir.join("book-audio").join(hash).join("manifest.json"))
        } else {
            None
        };
        let book_content_hash = plan_path
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str());
        value["remote"] = serde_json::json!({
            "url": settings.url,
            "settings_path": data_dir.join("tts-settings.json"),
            "engine": settings.engine,
            "plan_path": plan_path,
            "preview": book_part.is_none(),
            "book_content_hash": book_content_hash,
            "transport": "stdio",
            "pronunciation_revision": "kokoro-v1"
        });
        if let Some((id, part_dir)) = book_part {
            let book_dir = data_dir.join("audio").join(format!("book-{id}"));
            value["remote"]["segment_cache_dir"] = serde_json::json!(book_dir.join("segments"));
            // Older versions saved interrupted work under the voice of each part.
            let old_caches = fs::read_dir(part_dir)
                .map_err(|error| error.to_string())?
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("remote-"))
                .map(|entry| entry.path().join("segments"))
                .filter(|dir| dir.is_dir())
                .collect::<Vec<_>>();
            value["remote"]["legacy_segment_dirs"] = serde_json::json!(old_caches);
        }
    }
    serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())
}

fn tts_http_request(
    settings: &TtsSettings,
    message: &serde_json::Value,
    path: &Path,
) -> Result<serde_json::Value, String> {
    let endpoint = message["endpoint"]
        .as_str()
        .ok_or("Missing TTS endpoint.")?;
    if ![
        "/health",
        "/v1/voices",
        "/v1/capabilities",
        "/v1/tts/segment",
    ]
    .contains(&endpoint)
    {
        return Err("Unsupported TTS endpoint.".into());
    }
    tauri::async_runtime::block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(600))
            .read_timeout(std::time::Duration::from_secs(600))
            .connect_timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let url = format!("{}{}", settings.url.trim_end_matches('/'), endpoint);
        let mut body = message["body"].clone();
        if body["engine"] == "kokoro" {
            if let Some(text) = body["text"].as_str() {
                body["text"] = tts_pronunciation_text(text).into();
            }
        }
        let mut request = if body.is_null() {
            client.get(url)
        } else {
            client
                .post(url)
                .header("Content-Type", "application/json")
                .body(serde_json::to_vec(&body).map_err(|e| e.to_string())?)
        };
        request = request.bearer_auth(&settings.token);
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                "The PC audio request timed out. Check the service logs and retry to resume saved segments.".to_string()
            } else {
                format!("Unable to reach the PC audio service: {error:?}. Check its launcher, address, and firewall.")
            }
        })?;
        let status = response.status().as_u16();
        let headers: HashMap<String, String> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_string(), value.to_string()))
            })
            .collect();
        let data = response.bytes().await.map_err(|_| {
            "Audio download was interrupted. Retry to resume completed segments.".to_string()
        })?;
        fs::write(path, data).map_err(|e| e.to_string())?;
        Ok(serde_json::json!({"status":status,"headers":headers,"path":path}))
    })
}

#[cfg(test)]
mod tts_tests {
    use super::*;

    #[test]
    #[ignore = "Requires the LAN TTS service and an agent-prepared request"]
    fn render_live_tts_request() {
        let request = PathBuf::from(
            std::env::var("READALONG_TTS_ACCEPTANCE_REQUEST")
                .expect("Set the acceptance request path"),
        );
        let response = request.with_file_name("response.json");
        run_kokoro_generator(&request, &response, |progress| {
            println!(
                "{}: {}/{}",
                progress.stage, progress.completed, progress.total
            );
        })
        .expect("LAN render failed; completed segments remain available for resume");
        let result: GeneratorResponse =
            serde_json::from_slice(&fs::read(response).unwrap()).unwrap();
        assert!(result.duration_seconds > 0.0);
        assert!(!result.paragraphs.is_empty());
        assert!(Path::new(&result.part_path).exists());
    }

    #[test]
    #[ignore = "Renders and registers the prepared Angel Next Door chapter using the LAN service"]
    fn render_angel_first_chapter() {
        let data = PathBuf::from(std::env::var("HOME").unwrap())
            .join("Library/Application Support/com.cinyan10.readalong");
        let _job = AudioJobLock::acquire(&data).unwrap();
        let engine = std::env::var("READALONG_TTS_ACCEPTANCE_ENGINE").unwrap_or("qwen".into());
        assert!(["qwen", "kokoro"].contains(&engine.as_str()));
        let mut connection = rusqlite::Connection::open(data.join("readalong.sqlite3")).unwrap();
        let chapter = db::get_reader(&connection, 12)
            .unwrap()
            .unwrap()
            .chapters
            .into_iter()
            .find(|c| c.title.contains("Meeting an Angel"))
            .unwrap();
        assert_eq!(chapter.parts.len(), 1);
        let paragraphs =
            db::part_audio_paragraphs(&connection, 12, chapter.chapter_index, 0).unwrap();
        assert_eq!(paragraphs.len(), 46);
        let mut request_paragraphs = Vec::new();
        let hash: String = connection
            .query_row("SELECT content_hash FROM books WHERE id=12", [], |r| {
                r.get(0)
            })
            .unwrap();
        let manifest = fs::read(data.join("book-audio").join(hash).join("manifest.json")).unwrap();
        let voice = remote_audio_voice(&engine, &manifest);
        let part_dir = data
            .join("audio/book-12")
            .join(format!("chapter-{}", chapter.chapter_index))
            .join("part-0");
        let voice_dir = part_dir.join(&voice);
        fs::create_dir_all(&voice_dir).unwrap();
        let mut files = PendingAudioFiles::create(&voice_dir, "render").unwrap();
        let output = &files.dir;
        request_paragraphs.push(GeneratorRequestParagraph {
            block_index: title_audio_block_index(chapter.chapter_index),
            text: chapter.title.clone(),
            output_path: path_to_string(output.join("chapter-title.wav")),
        });
        request_paragraphs.extend(paragraphs.iter().map(|p| GeneratorRequestParagraph {
            block_index: p.block_index,
            text: p.text.clone(),
            output_path: path_to_string(output.join(format!("block-{}.wav", p.block_index))),
        }));
        let request = GeneratorRequest {
            voice: voice.clone(),
            speed: 0.95,
            part_output_path: path_to_string(output.join("part.wav")),
            paragraphs: request_paragraphs,
        };
        let mut value: serde_json::Value =
            serde_json::from_slice(&generator_request_json(&request, &data, Some((12, &part_dir))).unwrap())
                .unwrap();
        value["remote"]["engine"] = engine.into();
        let request_path = output.join("request.json");
        let response_path = output.join("response.json");
        fs::write(&request_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        run_kokoro_generator(&request_path, &response_path, |p| {
            println!("{} {}/{}", p.stage, p.completed, p.total)
        })
        .unwrap();
        let result: GeneratorResponse =
            serde_json::from_slice(&fs::read(response_path).unwrap()).unwrap();
        assert_eq!(result.paragraphs.len(), 47);
        let generated = result
            .paragraphs
            .iter()
            .map(|p| {
                let original = &request
                    .paragraphs
                    .iter()
                    .find(|r| r.block_index == p.block_index)
                    .unwrap()
                    .text;
                let text = if voice.starts_with("remote-kokoro-") {
                    tts_pronunciation_text(original)
                } else {
                    original.clone()
                };
                GeneratedAudioParagraph {
                    block_index: p.block_index,
                    audio_path: p.path.clone(),
                    duration_seconds: p.duration_seconds,
                    text_hash: hash_audio_text(&text, request.speed),
                }
            })
            .collect::<Vec<_>>();
        let alignment = build_alignment_request(
            12,
            chapter.chapter_index,
            0,
            &voice,
            &result.part_path,
            result.duration_seconds,
            &paragraphs,
            &generated,
        )
        .unwrap();
        db::save_part_audio(
            &mut connection,
            &GeneratedPartAudio {
                book_id: 12,
                chapter_index: chapter.chapter_index,
                part_index: 0,
                voice: voice.clone(),
                audio_path: result.part_path.clone(),
                duration_seconds: result.duration_seconds,
                paragraphs: generated,
            },
        )
        .unwrap();
        files.publish(&data);
        let alignment_request = files.dir.join("alignment-request.json");
        let alignment_response = files.dir.join("alignment.json");
        fs::write(
            &alignment_request,
            serde_json::to_vec_pretty(&alignment).unwrap(),
        )
        .unwrap();
        run_alignment_worker(&alignment_request, &alignment_response).unwrap();
        let aligned: PartAlignmentPayload =
            serde_json::from_slice(&fs::read(&alignment_response).unwrap()).unwrap();
        db::save_part_alignment(&connection, &aligned, &alignment_response).unwrap();
        assert!(aligned.mapped_token_count > 0);
        println!("Chapter render and alignment saved: {}", result.part_path);
    }

    #[test]
    fn render_identity_separates_engines_and_plan_revisions_without_embedding_secrets() {
        let root = std::env::temp_dir().join(format!(
            "readalong-tts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("book-audio/hash")).unwrap();
        let connection = rusqlite::Connection::open(root.join("readalong.sqlite3")).unwrap();
        connection.execute_batch("CREATE TABLE books(id INTEGER, content_hash TEXT); INSERT INTO books VALUES(1,'hash');").unwrap();
        assert_eq!(audio_voice(&connection, 1).unwrap(), "bf_emma");
        let settings_path = root.join("tts-settings.json");
        fs::write(
            &settings_path,
            r#"{"url":"http://localhost:8765","token":"test-secret","engine":"qwen"}"#,
        )
        .unwrap();
        let first = audio_voice(&connection, 1).unwrap();
        fs::write(root.join("book-audio/hash/manifest.json"), "revision two").unwrap();
        let second = audio_voice(&connection, 1).unwrap();
        assert_ne!(first, second);
        fs::write(
            &settings_path,
            r#"{"url":"http://localhost:8765","token":"test-secret","engine":"kokoro"}"#,
        )
        .unwrap();
        assert_ne!(second, audio_voice(&connection, 1).unwrap());
        let book_dir = root.join("audio/book-1");
        let part_dir = book_dir.join("chapter-0/part-0");
        let legacy = part_dir.join("remote-qwen-old/segments");
        fs::create_dir_all(&legacy).unwrap();
        let request = GeneratorRequest {
            part_output_path: path_to_string(part_dir.join(&second).join("render-1/part.wav")),
            voice: second,
            speed: 1.0,
            paragraphs: vec![],
        };
        let json =
            String::from_utf8(generator_request_json(&request, &root, Some((1, &part_dir))).unwrap()).unwrap();
        assert!(!json.contains("test-secret"));
        assert!(json.contains("settings_path"));
        let payload = serde_json::from_str::<serde_json::Value>(&json).unwrap();
        assert_eq!(payload["paragraph_pause_seconds"], 0.75);
        assert_eq!(payload["remote"]["segment_cache_dir"], serde_json::json!(book_dir.join("segments")));
        assert_eq!(payload["remote"]["legacy_segment_dirs"], serde_json::json!([legacy]));
        assert_ne!(remote_audio_voice("qwen", b"revision two"), format!("remote-qwen-{}", hash_text("revision two")));
        drop(connection);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "Requires both completed chapter renders; run with the PC service stopped"]
    fn read_angel_audio_offline() {
        let data = PathBuf::from(std::env::var("HOME").unwrap())
            .join("Library/Application Support/com.cinyan10.readalong");
        let connection = rusqlite::Connection::open_with_flags(
            data.join("readalong.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let hash: String = connection
            .query_row("SELECT content_hash FROM books WHERE id=12", [], |r| {
                r.get(0)
            })
            .unwrap();
        let plan = fs::read(data.join("book-audio").join(hash).join("manifest.json")).unwrap();
        let chapter = db::get_reader(&connection, 12)
            .unwrap()
            .unwrap()
            .chapters
            .into_iter()
            .find(|c| c.title.contains("Meeting an Angel"))
            .unwrap();
        for engine in ["qwen", "kokoro"] {
            let voice = remote_audio_voice(engine, &plan);
            let audio = db::get_part_audio(&connection, 12, chapter.chapter_index, 0, &voice)
                .unwrap()
                .unwrap();
            assert!(Path::new(&audio.audio_path).exists());
            assert!(audio.alignment_available);
            assert!(cached_audio_matches_current_format(
                &connection,
                12,
                chapter.chapter_index,
                0,
                &voice,
                0.95
            )
            .unwrap());
            let alignment =
                db::get_part_alignment(&connection, 12, chapter.chapter_index, 0, &voice)
                    .unwrap()
                    .unwrap();
            assert!(
                alignment.mapped_token_count as f64 / alignment.source_token_count as f64 >= 0.9
            );
            assert!(alignment.tokens.iter().all(|t| 0.0 <= t.start_time
                && t.start_time <= t.end_time
                && t.end_time <= audio.duration_seconds));
            println!(
                "Offline {engine}: {:.2}s, {}/{} words aligned",
                audio.duration_seconds, alignment.mapped_token_count, alignment.source_token_count
            );
        }
    }
}
