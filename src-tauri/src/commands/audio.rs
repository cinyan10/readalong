#[tauri::command]
pub fn get_part_audio(
    book_id: i64,
    chapter_index: i64,
    part_index: i64,
    state: State<'_, AppState>,
) -> Result<Option<PartAudioPayload>, String> {
    let connection = state
        .db
        .lock()
        .map_err(|_| "Database lock failed.".to_string())?;
    let audio = db::get_part_audio(
        &connection,
        book_id,
        chapter_index,
        part_index,
        &audio_voice(&connection, book_id)?,
    )
    .map_err(|error| error.to_string())?;
    Ok(audio.filter(|payload| Path::new(&payload.audio_path).exists()))
}

#[tauri::command]
pub async fn generate_audio_preview(
    speed: f64,
    state: State<'_, AppState>,
) -> Result<AudioPreviewPayload, String> {
    let _job = AudioJobLock::acquire(&state.data_dir)?;
    if !speed.is_finite() || !(0.5..=2.0).contains(&speed) {
        return Err("Audio speed must be between 0.5 and 2.0.".to_string());
    }
    let _generation_guard = state.audio_generation.lock().await;

    const PREVIEW_TEXT: &str =
        "A quiet morning is the perfect time to open a book and discover somewhere new.";
    let settings = read_tts_settings(&state.data_dir)?;
    let preview_voice = if settings.url.is_empty() { DEFAULT_AUDIO_VOICE.to_string() } else { format!("remote-{}", settings.engine) };
    let output_dir = state
        .data_dir
        .join("audio")
        .join("previews")
        .join(&preview_voice)
        .join(format!("speed-{:03}", (speed * 100.0).round() as u32));
    fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;

    let request_path = output_dir.join("request.json");
    let response_path = output_dir.join("response.json");
    let request = GeneratorRequest {
        voice: preview_voice,
        speed,
        part_output_path: path_to_string(output_dir.join("preview.wav")),
        paragraphs: vec![GeneratorRequestParagraph {
            block_index: 0,
            text: PREVIEW_TEXT.to_string(),
            output_path: path_to_string(output_dir.join("sample.wav")),
        }],
    };
    fs::write(
        &request_path,
        generator_request_json(&request, &state.data_dir, None)?,
    )
    .map_err(|error| error.to_string())?;

    let generator_request_path = request_path.clone();
    let generator_response_path = response_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        run_kokoro_generator(
            &generator_request_path,
            &generator_response_path,
            |_| {},
        )
    })
    .await
    .map_err(|error| format!("Audio preview task failed: {error}"))??;

    let response: GeneratorResponse = serde_json::from_slice(
        &fs::read(&response_path)
            .map_err(|error| format!("Unable to read preview response: {error}"))?,
    )
    .map_err(|error| format!("Invalid preview response: {error}"))?;

    Ok(AudioPreviewPayload {
        text: PREVIEW_TEXT.to_string(),
        voice: response.voice,
        speed,
        audio_path: response.part_path,
        duration_seconds: response.duration_seconds,
    })
}

#[tauri::command]
pub fn get_part_alignment(
    book_id: i64,
    chapter_index: i64,
    part_index: i64,
    state: State<'_, AppState>,
) -> Result<Option<PartAlignmentPayload>, String> {
    let connection = state
        .db
        .lock()
        .map_err(|_| "Database lock failed.".to_string())?;
    db::get_part_alignment(
        &connection,
        book_id,
        chapter_index,
        part_index,
        &audio_voice(&connection, book_id)?,
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn sync_part_alignment(
    book_id: i64,
    chapter_index: i64,
    part_index: i64,
    regenerate: bool,
    state: State<'_, AppState>,
) -> Result<PartAlignmentPayload, String> {
    let _job = AudioJobLock::acquire(&state.data_dir)?;
    sync_part_alignment_inner(book_id, chapter_index, part_index, regenerate, &state).await
}

async fn sync_part_alignment_inner(
    book_id: i64,
    chapter_index: i64,
    part_index: i64,
    regenerate: bool,
    state: &AppState,
) -> Result<PartAlignmentPayload, String> {
    let _generation_guard = state.audio_generation.lock().await;
    if !regenerate {
        let connection = state
            .db
            .lock()
            .map_err(|_| "Database lock failed.".to_string())?;
        if let Some(alignment) = db::get_part_alignment(
            &connection,
            book_id,
            chapter_index,
            part_index,
            &audio_voice(&connection, book_id)?,
        )
        .map_err(|error| error.to_string())?
        {
            return Ok(alignment);
        }
    }

    let (audio, paragraphs, generated_paragraphs) = {
        let connection = state
            .db
            .lock()
            .map_err(|_| "Database lock failed.".to_string())?;
        let audio = db::get_part_audio(
            &connection,
            book_id,
            chapter_index,
            part_index,
            &audio_voice(&connection, book_id)?,
        )
        .map_err(|error| error.to_string())?
        .filter(|payload| Path::new(&payload.audio_path).exists())
        .ok_or_else(|| "Generate audio before syncing words.".to_string())?;
        let paragraphs = db::part_audio_paragraphs(&connection, book_id, chapter_index, part_index)
            .map_err(|error| error.to_string())?;
        let generated_paragraphs = db::generated_audio_paragraphs(
            &connection,
            book_id,
            chapter_index,
            part_index,
            &audio_voice(&connection, book_id)?,
        )
        .map_err(|error| error.to_string())?;
        (audio, paragraphs, generated_paragraphs)
    };

    let output_dir = Path::new(&audio.audio_path)
        .parent()
        .ok_or_else(|| "Audio path has no parent directory.".to_string())?
        .to_path_buf();
    run_and_store_part_alignment(
        &state,
        book_id,
        chapter_index,
        part_index,
        &audio.voice,
        &audio.audio_path,
        audio.duration_seconds,
        &paragraphs,
        &generated_paragraphs,
        &output_dir,
    )
    .await
}

#[tauri::command]
pub async fn generate_part_audio(
    book_id: i64,
    chapter_index: i64,
    part_index: i64,
    regenerate: bool,
    speed: f64,
    expected_tts_revision: Option<String>,
    state: State<'_, AppState>,
    window: Window,
) -> Result<PartAudioPayload, String> {
    let _job = AudioJobLock::acquire(&state.data_dir)?;
    generate_part_audio_inner(book_id, chapter_index, part_index, regenerate, speed,
        expected_tts_revision, &state, Some(window)).await
}

async fn generate_part_audio_inner(
    book_id: i64,
    chapter_index: i64,
    part_index: i64,
    regenerate: bool,
    speed: f64,
    expected_tts_revision: Option<String>,
    state: &AppState,
    window: Option<Window>,
) -> Result<PartAudioPayload, String> {
    if !speed.is_finite() || !(0.5..=2.0).contains(&speed) {
        return Err("Audio speed must be between 0.5 and 2.0.".to_string());
    }
    let _generation_guard = state.audio_generation.lock().await;
    {
        let connection = state
            .db
            .lock()
            .map_err(|_| "Database lock failed.".to_string())?;
        if let Some(expected) = expected_tts_revision {
            if expected != tts_revision(&connection, &state.data_dir, book_id)? {
                return Err("Audio settings or the voice plan changed. Restart the queue to use the new settings.".into());
            }
        }
        if !regenerate {
            if let Some(audio) = db::get_part_audio(
                &connection,
                book_id,
                chapter_index,
                part_index,
                &audio_voice(&connection, book_id)?,
            )
            .map_err(|error| error.to_string())?
            .filter(|payload| Path::new(&payload.audio_path).exists())
            {
                if cached_audio_matches_current_format(
                    &connection,
                    book_id,
                    chapter_index,
                    part_index,
                    &audio.voice,
                    speed,
                )
                .map_err(|error| error.to_string())?
                {
                    return Ok(audio);
                }
            }
        }
    }

    let (chapter_title, paragraphs) = {
        let connection = state
            .db
            .lock()
            .map_err(|_| "Database lock failed.".to_string())?;
        let chapter_title = db::reader_chapter_title(&connection, book_id, chapter_index)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Chapter not found.".to_string())?;
        let paragraphs = db::part_audio_paragraphs(&connection, book_id, chapter_index, part_index)
            .map_err(|error| error.to_string())?;
        (chapter_title, paragraphs)
    };
    if paragraphs.is_empty() {
        return Err("No paragraphs found for this part.".to_string());
    }

    let voice = {
        let connection = state.db.lock().map_err(|_| "Database lock failed.".to_string())?;
        audio_voice(&connection, book_id)?
    };
    let remote = !read_tts_settings(&state.data_dir)?.url.is_empty();
    let part_dir = state
        .data_dir
        .join("audio")
        .join(format!("book-{book_id}"))
        .join(format!("chapter-{chapter_index}"))
        .join(format!("part-{part_index}"));
    let voice_dir = part_dir.join(&voice);
    fs::create_dir_all(&voice_dir).map_err(|error| error.to_string())?;
    let mut files = PendingAudioFiles::create(&voice_dir, "render")?;
    let output_dir = &files.dir;

    let request_path = output_dir.join("request.json");
    let response_path = output_dir.join("response.json");
    let part_output_path = output_dir.join("part.wav");
    let mut paragraph_hashes = HashMap::new();
    let mut request_paragraphs = Vec::new();
    if part_index == 0 {
        let title = chapter_title.trim();
        if !title.is_empty() {
            let tts_text = if remote { title.to_string() } else { tts_pronunciation_text(title) };
            let block_index = title_audio_block_index(chapter_index);
            let hash_text = if voice.starts_with("remote-kokoro-") { tts_pronunciation_text(&tts_text) } else { tts_text.clone() };
            paragraph_hashes.insert(block_index, hash_audio_text(&hash_text, speed));
            request_paragraphs.push(GeneratorRequestParagraph {
                block_index,
                text: tts_text,
                output_path: path_to_string(output_dir.join("chapter-title.wav")),
            });
        }
    }
    request_paragraphs.extend(paragraphs.iter().map(|paragraph| {
        let tts_text = if remote { paragraph.text.clone() } else { tts_pronunciation_text(&paragraph.text) };
        let hash_text = if voice.starts_with("remote-kokoro-") { tts_pronunciation_text(&tts_text) } else { tts_text.clone() };
        let text_hash = hash_audio_text(&hash_text, speed);
        paragraph_hashes.insert(paragraph.block_index, text_hash);
        GeneratorRequestParagraph {
            block_index: paragraph.block_index,
            text: tts_text,
            output_path: path_to_string(
                output_dir.join(format!("block-{}.wav", paragraph.block_index)),
            ),
        }
    }));

    let request = GeneratorRequest {
        voice: voice.clone(),
        speed,
        part_output_path: path_to_string(part_output_path),
        paragraphs: request_paragraphs,
    };
    fs::write(
        &request_path,
        generator_request_json(&request, &state.data_dir, Some((book_id, &part_dir)))?,
    )
    .map_err(|error| error.to_string())?;

    let generator_request_path = request_path.clone();
    let generator_response_path = response_path.clone();
    let generator_window = window.clone();
    let progress_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        run_kokoro_generator(
            &generator_request_path,
            &generator_response_path,
            move |line| {
                let percent = match line.stage.as_str() {
                    "loading_model" => 2.0,
                    "rendering" => {
                        let rendered = line.completed as f64 / line.total.max(1) as f64;
                        5.0 + rendered * 85.0
                    }
                    "assembling" => 95.0,
                    _ => 0.0,
                };
                emit_audio_generation_progress(
                    generator_window.as_ref(),
                    &progress_dir,
                    book_id,
                    chapter_index,
                    part_index,
                    line.completed,
                    line.total,
                    percent,
                    &line.stage,
                );
            },
        )
    })
    .await
    .map_err(|error| format!("Audio generation task failed: {error}"))??;

    let response: GeneratorResponse = serde_json::from_slice(
        &fs::read(&response_path)
            .map_err(|error| format!("Unable to read generator response: {error}"))?,
    )
    .map_err(|error| format!("Invalid generator response: {error}"))?;

    if response.voice != request.voice
        || response.part_path != request.part_output_path
        || !Path::new(&response.part_path).is_file()
        || response.duration_seconds <= 0.0
        || response.paragraphs.len() != request.paragraphs.len()
        || response.paragraphs.iter().zip(&request.paragraphs).any(|(actual, expected)| {
            actual.block_index != expected.block_index || actual.path != expected.output_path
                || !Path::new(&actual.path).is_file() || actual.duration_seconds <= 0.0
        })
    {
        return Err("The audio worker returned an incomplete or mismatched recording.".into());
    }

    let generated = GeneratedPartAudio {
        book_id,
        chapter_index,
        part_index,
        voice: response.voice,
        audio_path: response.part_path,
        duration_seconds: response.duration_seconds,
        paragraphs: response
            .paragraphs
            .into_iter()
            .map(|paragraph| GeneratedAudioParagraph {
                block_index: paragraph.block_index,
                text_hash: paragraph_hashes
                    .remove(&paragraph.block_index)
                    .unwrap_or_else(|| "".to_string()),
                audio_path: paragraph.path,
                duration_seconds: paragraph.duration_seconds,
            })
            .collect(),
    };

    let saved = {
        let mut connection = state
            .db
            .lock()
            .map_err(|_| "Database lock failed.".to_string())?;
        db::save_part_audio(&mut connection, &generated).map_err(|error| error.to_string())?
    };
    files.publish(&state.data_dir);

    let saved = match run_and_store_part_alignment(
        &state,
        book_id,
        chapter_index,
        part_index,
        &saved.voice,
        &saved.audio_path,
        saved.duration_seconds,
        &paragraphs,
        &generated.paragraphs,
        &files.dir,
    )
    .await
    {
        Ok(_) => PartAudioPayload {
            alignment_available: true,
            alignment_error: None,
            ..saved
        },
        Err(error) => {
            let connection = state
                .db
                .lock()
                .map_err(|_| "Database lock failed.".to_string())?;
            db::save_part_alignment_error(
                &connection,
                book_id,
                chapter_index,
                part_index,
                &saved.voice,
                &saved.audio_path,
                &error,
            )
            .map_err(|error| error.to_string())?;
            PartAudioPayload {
                alignment_available: false,
                alignment_error: Some(error),
                ..saved
            }
        }
    };
    emit_audio_generation_progress(
        window.as_ref(),
        &state.data_dir,
        book_id,
        chapter_index,
        part_index,
        saved.paragraph_count.max(0) as usize,
        saved.paragraph_count.max(0) as usize,
        100.0,
        "complete",
    );
    Ok(saved)
}

#[tauri::command]
pub async fn clear_book_audio(book_id: i64, state: State<'_, AppState>) -> Result<(), String> {
    let _job = AudioJobLock::acquire(&state.data_dir)?;
    let _generation_guard = state.audio_generation.try_lock()
        .map_err(|_| "Wait for audio generation or word syncing to finish before clearing audio.".to_string())?;
    let database = Arc::clone(&state.db);
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut connection = database.lock().map_err(|_| "Database lock failed.".to_string())?;
        db::clear_book_audio(&mut connection, &data_dir, book_id)
            .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| format!("Audio cleanup task failed: {error}"))?
}
