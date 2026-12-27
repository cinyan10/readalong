struct AudioJobLock {
    _file: fs::File,
}

impl AudioJobLock {
    fn acquire(data_dir: &Path) -> Result<Self, String> {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data_dir.join("audio-generation.lock"))
            .map_err(|e| e.to_string())?;
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                "Audio generation is already running in another reader or CLI process.".to_string()
            }
            error => format!("Unable to lock audio generation: {error}"),
        })?;
        let cancel = data_dir.join("audio-generation.stop");
        if cancel.exists() {
            fs::remove_file(cancel).map_err(|e| e.to_string())?;
        }
        Ok(Self { _file: file })
    }
}

fn audio_job_active(data_dir: &Path) -> Result<bool, String> {
    let path = data_dir.join("audio-generation.lock");
    if !path.exists() {
        return Ok(false);
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    match file.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Debug, PartialEq)]
struct CliOptions {
    action: String,
    book_id: Option<i64>,
    speed: f64,
    data_dir: Option<PathBuf>,
}

fn parse_cli(mut args: Vec<String>) -> Result<CliOptions, String> {
    fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
        let Some(index) = args.iter().position(|arg| arg == name) else {
            return Ok(None);
        };
        if index + 1 >= args.len() {
            return Err(format!("{name} requires a value."));
        }
        args.remove(index);
        Ok(Some(args.remove(index)))
    }
    let data_dir = option(&mut args, "--data-dir")?.map(PathBuf::from);
    let speed_arg = option(&mut args, "--speed")?;
    let speed: f64 = speed_arg
        .as_deref()
        .unwrap_or("1")
        .parse()
        .map_err(|_| "Invalid speed.".to_string())?;
    if !speed.is_finite() || !(0.5..=2.0).contains(&speed) {
        return Err("Speed must be between 0.5 and 2.0.".into());
    }
    let (action, book_id) = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["books"] => ("books", None),
        ["audio", "check"] => ("check", None),
        ["audio", "stop"] => ("stop", None),
        ["audio", action @ ("status" | "generate"), id] => {
            let id: i64 = id.parse().map_err(|_| "Book ID must be a positive integer.".to_string())?;
            if id <= 0 { return Err("Book ID must be a positive integer.".into()); }
            (*action, Some(id))
        }
        _ => return Err("Usage: readalong books | audio check | audio status BOOK_ID [--speed 1] | audio generate BOOK_ID [--speed 1] | audio stop. Optional: --data-dir PATH".into()),
    };
    if speed_arg.is_some() && !["status", "generate"].contains(&action) {
        return Err("--speed applies to audio status or generate.".into());
    }
    Ok(CliOptions {
        action: action.into(),
        book_id,
        speed,
        data_dir,
    })
}

fn cli_audio_status(
    connection: &rusqlite::Connection,
    data_dir: &Path,
    book_id: i64,
    speed: f64,
) -> Result<serde_json::Value, String> {
    let voice = audio_voice(connection, book_id)?;
    let title: String = connection
        .query_row("SELECT title FROM books WHERE id=?", [book_id], |row| {
            row.get(0)
        })
        .map_err(|e| e.to_string())?;
    let parts = readable_book_audio_parts(connection, book_id).map_err(|e| e.to_string())?;
    let mut statuses = Vec::new();
    for part in &parts {
        let audio = db::get_part_audio(
            connection,
            book_id,
            part.chapter_index,
            part.part_index,
            &voice,
        )
        .map_err(|e| e.to_string())?;
        let complete = audio
            .as_ref()
            .is_some_and(|a| a.alignment_available && Path::new(&a.audio_path).is_file())
            && cached_audio_matches_current_format(
                connection,
                book_id,
                part.chapter_index,
                part.part_index,
                &voice,
                speed,
            )
            .map_err(|e| e.to_string())?;
        statuses.push(serde_json::json!({"chapter_index":part.chapter_index,"part_index":part.part_index,"complete":complete,"duration_seconds":audio.filter(|_| complete).map(|a| a.duration_seconds)}));
    }
    let completed = statuses
        .iter()
        .filter(|part| part["complete"] == true)
        .count();
    let progress = fs::read(data_dir.join("audio-progress.json"))
        .ok()
        .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok());
    let error = fs::read(data_dir.join("audio-error.json"))
        .ok()
        .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok());
    Ok(
        serde_json::json!({"book_id":book_id,"title":title,"voice":voice,"speed":speed,"generation_running":audio_job_active(data_dir)?,"completed_parts":completed,"total_parts":parts.len(),"parts":statuses,"last_progress":progress.filter(|p| p["book_id"] == book_id),"last_error":error.filter(|e| e["book_id"] == book_id)}),
    )
}

pub fn run_cli(args: Vec<String>) -> Result<(), String> {
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        println!("readalong books\nreadalong audio check\nreadalong audio status BOOK_ID [--speed 1]\nreadalong audio generate BOOK_ID [--speed 1]\nreadalong audio stop\n\nAll commands accept --data-dir PATH. Generate resumes cached segments and includes local word alignment. Output is JSON; generation emits progress as JSON lines.");
        return Ok(());
    }
    let options = parse_cli(args)?;
    let data_dir = options.data_dir.unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join("Library/Application Support/com.cinyan10.readalong")
    });
    if !data_dir.join("readalong.sqlite3").exists() {
        return Err("Reader database not found. Import a book first or pass --data-dir.".into());
    }
    // Audio paths are persisted and must survive a different working directory.
    let data_dir = std::path::absolute(data_dir).map_err(|error| error.to_string())?;
    if options.action == "check" {
        let settings = read_tts_settings(&data_dir)?;
        if settings.url.is_empty() {
            return Err("No remote audio server is configured.".into());
        }
        println!(
            "{}",
            serde_json::json!({"message":tauri::async_runtime::block_on(check_tts_connection(settings))?})
        );
        return Ok(());
    }
    if options.action == "stop" {
        if !audio_job_active(&data_dir)? {
            return Err("No audio generation is running.".into());
        }
        fs::write(data_dir.join("audio-generation.stop"), b"stop").map_err(|e| e.to_string())?;
        println!(
            "{}",
            serde_json::json!({"stop_requested":true,"message":"Stops after the current synthesis request; completed segments remain saved."})
        );
        return Ok(());
    }
    let connection = rusqlite::Connection::open_with_flags(
        data_dir.join("readalong.sqlite3"),
        if options.action == "generate" {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        },
    )
    .map_err(|e| e.to_string())?;
    connection
        .busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    if options.action == "books" {
        let mut books = db::list_books(&connection).map_err(|e| e.to_string())?;
        for book in &mut books {
            populate_book_audio_availability(&connection, book).map_err(|e| e.to_string())?;
        }
        println!(
            "{}",
            serde_json::to_string(&books).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let book_id = options.book_id.ok_or("Book ID is required.")?;
    if options.action == "status" {
        println!(
            "{}",
            cli_audio_status(&connection, &data_dir, book_id, options.speed)?
        );
        return Ok(());
    }
    let _job = AudioJobLock::acquire(&data_dir)?;
    let error_path = data_dir.join("audio-error.json");
    if error_path.exists() {
        fs::remove_file(&error_path).map_err(|e| e.to_string())?;
    }
    let revision = tts_revision(&connection, &data_dir, book_id)?;
    let parts = readable_book_audio_parts(&connection, book_id).map_err(|e| e.to_string())?;
    let state = AppState {
        data_dir: data_dir.clone(),
        db: Arc::new(std::sync::Mutex::new(connection)),
        progress_chapters: Arc::new(std::sync::Mutex::new(HashMap::new())),
        audio_generation: tauri::async_runtime::Mutex::new(()),
        prefetch_running: Arc::new(AtomicBool::new(false)),
    };
    let result = tauri::async_runtime::block_on(async {
        for (index, part) in parts.iter().enumerate() {
            if data_dir.join("audio-generation.stop").exists() {
                return Err("Audio generation stopped. Run audio generate to resume.".into());
            }
            println!(
                "{}",
                serde_json::json!({"event":"part_started","book_id":book_id,"part_number":index+1,"total_parts":parts.len(),"chapter_index":part.chapter_index,"part_index":part.part_index,"speed":options.speed})
            );
            let audio = generate_part_audio_inner(
                book_id,
                part.chapter_index,
                part.part_index,
                false,
                options.speed,
                Some(revision.clone()),
                &state,
                None,
            )
            .await?;
            if !audio.alignment_available {
                sync_part_alignment_inner(
                    book_id,
                    part.chapter_index,
                    part.part_index,
                    false,
                    &state,
                )
                .await
                .map_err(|error| format!("Audio saved, but word alignment failed: {error}"))?;
            }
        }
        Ok::<(), String>(())
    });
    if let Err(error) = result {
        let _ = fs::write(&error_path, serde_json::json!({"book_id":book_id,"speed":options.speed,"error":error,"updated_at":chrono::Utc::now().to_rfc3339()}).to_string());
        return Err(error);
    }
    println!(
        "{}",
        serde_json::json!({"event":"complete","book_id":book_id,"total_parts":parts.len(),"speed":options.speed})
    );
    Ok(())
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }
    #[test]
    fn parses_exact_speed_and_rejects_unsafe_inputs() {
        let parsed = parse_cli(args(&[
            "audio",
            "generate",
            "12",
            "--speed",
            "1",
            "--data-dir",
            "/tmp/test",
        ]))
        .unwrap();
        assert_eq!(parsed.speed, 1.0);
        assert_eq!(parsed.book_id, Some(12));
        for values in [
            &["audio", "generate", "0"][..],
            &["audio", "generate", "12", "--speed", "NaN"],
            &["audio", "generate", "12", "--speed", "3"],
            &["audio", "stop", "--speed", "1"],
            &["books", "--data-dir"],
            &["audio", "generate", "12", "--unknown"],
        ] {
            assert!(parse_cli(args(values)).is_err());
        }
    }
    #[test]
    fn generation_lock_prevents_two_workers_and_releases_on_drop() {
        let path = std::env::temp_dir().join(format!("readalong-cli-lock-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        let guard = AudioJobLock::acquire(&path).unwrap();
        assert!(audio_job_active(&path).unwrap());
        assert!(AudioJobLock::acquire(&path).is_err());
        drop(guard);
        assert!(!audio_job_active(&path).unwrap());
        fs::write(path.join("audio-generation.stop"), b"stop").unwrap();
        let guard = AudioJobLock::acquire(&path).unwrap();
        assert!(!path.join("audio-generation.stop").exists());
        drop(guard);
        fs::remove_dir_all(path).unwrap();
    }
}
