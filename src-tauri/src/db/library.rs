pub fn list_books(connection: &Connection) -> Result<Vec<BookSummary>> {
    let mut statement = connection.prepare(
        r#"
        SELECT
            b.id,
            b.title,
            b.author,
            b.cover_asset_path,
            COALESCE(rp.progress_percent, 0.0) AS progress_percent,
            rp.last_read_at,
            rp.last_block_index,
            b.created_at,
            b.updated_at
        FROM books b
        LEFT JOIN reading_progress rp ON rp.book_id = b.id
        ORDER BY COALESCE(rp.last_read_at, b.updated_at) DESC, b.title COLLATE NOCASE ASC
        "#,
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            BookSummary {
                id: row.get(0)?,
                title: row.get(1)?,
                author: row.get(2)?,
                cover_asset_path: row.get(3)?,
                progress_percent: row.get(4)?,
                audio_generated_parts: 0,
                audio_total_parts: 0,
                audio_percent: 0.0,
                last_read_at: row.get(5)?,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            },
            row.get::<_, Option<i64>>(6)?,
        ))
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(mut book, last_block_index)| {
            if let Some(block_index) = last_block_index {
                if let Some(percent) = progress_percent_for_block(connection, book.id, block_index)?
                {
                    book.progress_percent = percent;
                }
            }
            Ok(book)
        })
        .collect()
}

pub fn available_audio_parts(
    connection: &Connection,
    book_id: i64,
    voice: &str,
) -> Result<std::collections::HashSet<(i64, i64)>> {
    let mut statement = connection.prepare(
        "SELECT chapter_index, part_index, audio_path FROM audio_parts
         WHERE book_id = ? AND voice = ?",
    )?;
    let mut rows = statement.query(params![book_id, voice])?;
    let mut available = std::collections::HashSet::new();
    while let Some(row) = rows.next()? {
        if Path::new(&row.get::<_, String>(2)?).is_file() {
            available.insert((row.get(0)?, row.get(1)?));
        }
    }
    Ok(available)
}

pub fn import_book(
    connection: &mut Connection,
    data_dir: &Path,
    source_path: &Path,
) -> Result<ImportOutcome> {
    if !source_path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("epub"))
    {
        return Err(anyhow!("Only EPUB files can be imported."));
    }

    let mut source = fs::File::open(source_path)
        .with_context(|| format!("Unable to read {}", source_path.display()))?;
    if source.metadata()?.len() > epub::MAX_EPUB_BYTES {
        return Err(anyhow!("The EPUB exceeds 512 MiB."));
    }
    let books_dir = data_dir.join("books");
    fs::create_dir_all(&books_dir)?;
    let staged = books_dir.join(format!(
        ".import-{}-{}.tmp",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    ));
    let mut output = fs::File::create_new(&staged)?;
    let result = (|| {
        use std::io::{Read, Write};
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut total = 0_u64;
        loop {
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > epub::MAX_EPUB_BYTES {
                return Err(anyhow!("The EPUB exceeds 512 MiB."));
            }
            hasher.update(&buffer[..count]);
            output.write_all(&buffer[..count])?;
        }
        drop(output);
        let hash = format!("{:x}", hasher.finalize());
        import_staged_book(connection, data_dir, source_path, &staged, &hash)
    })();
    if staged.exists() {
        fs::remove_file(staged)?;
    }
    result
}

fn import_staged_book(
    connection: &mut Connection,
    data_dir: &Path,
    source_path: &Path,
    staged: &Path,
    hash: &str,
) -> Result<ImportOutcome> {
    let existing: Option<i64> = connection
        .query_row(
            "SELECT id FROM books WHERE content_hash = ?",
            params![hash],
            |row| row.get(0),
        )
        .optional()?;
    if existing.is_some() {
        return Ok(ImportOutcome::Skipped);
    }

    let mut archive = epub::Archive::open(staged)?;
    let extracted = epub::read_epub(&mut archive, source_path)
        .map_err(|error| anyhow!("Unable to parse {}. {error:#}", source_path.display()))?;
    if extracted.chapters.is_empty() {
        return Err(anyhow!("No readable chapters were found."));
    }

    let assets_dir = data_dir.join("assets").join(hash);
    fs::create_dir_all(&assets_dir)?;

    let stored_path = data_dir.join("books").join(format!("{hash}.epub"));

    let cover_asset_path = if let Some(cover) = extracted.cover {
        let extension = Path::new(&cover.path)
            .extension()
            .and_then(|value| value.to_str())
            .filter(|value| !value.is_empty())
            .unwrap_or("img");
        let path = assets_dir.join(format!("cover.{extension}"));
        fs::write(&path, cover.bytes)?;
        Some(path_to_string(path))
    } else {
        None
    };

    let timestamp = now_iso();
    let tx = connection.transaction()?;
    tx.execute(
        r#"
        INSERT INTO books (
            slug, title, author, content_hash, original_filename, stored_path, cover_asset_path, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
        params![
            slugify(&extracted.title),
            extracted.title,
            extracted.author,
            hash,
            source_path.file_name().and_then(|value| value.to_str()).unwrap_or("book.epub"),
            path_to_string(stored_path.clone()),
            cover_asset_path,
            timestamp,
            timestamp
        ],
    )?;
    let book_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO book_divider_cache (book_id, virtual_dividers) VALUES (?, '[]')",
        [book_id],
    )?;

    let mut block_index = 0_i64;
    let mut images = HashMap::new();
    for (chapter_index, chapter) in extracted.chapters.iter().enumerate() {
        let start_block_index = block_index;
        for block in &chapter.blocks {
            let asset_path = if let Some(path) = block.asset_path.as_deref() {
                if !images.contains_key(path) {
                    let local = materialize_epub_asset(&mut archive, &assets_dir, path)?;
                    images.insert(path, local.unwrap_or_else(|| path.to_string()));
                }
                images.get(path)
            } else {
                None
            };
            tx.execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (?, ?, ?, ?, ?, ?, ?)
                "#,
                params![
                    book_id,
                    chapter_index as i64,
                    block_index,
                    match block.kind {
                        ExtractedBlockKind::Paragraph => "paragraph",
                        ExtractedBlockKind::Image => "image",
                    },
                    block.text,
                    asset_path,
                    block.alt.clone()
                ],
            )?;
            block_index += 1;
        }
        tx.execute(
            r#"
            INSERT INTO book_chapters (
                book_id, chapter_index, title, source_href, start_block_index, end_block_index
            ) VALUES (?, ?, ?, ?, ?, ?)
            "#,
            params![
                book_id,
                chapter_index as i64,
                chapter.title,
                chapter.source_href,
                start_block_index,
                block_index.saturating_sub(1)
            ],
        )?;
    }
    ensure_book_word_frequency_cache(&tx, book_id)?;
    drop(archive);
    if !stored_path.exists() {
        fs::rename(staged, stored_path)?;
    }
    tx.commit()?;

    Ok(ImportOutcome::Imported)
}
