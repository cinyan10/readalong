#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_only_selected_book_audio_and_preserves_reading_data() {
        let mut connection = search_test_connection();
        connection.execute_batch(
            "INSERT INTO books (id, slug, title, content_hash, original_filename, stored_path, created_at, updated_at)
             VALUES (2, 'other', 'Other', 'other', 'other.epub', '/tmp/other.epub', '', '');
             INSERT INTO reading_progress (book_id, last_read_at, progress_percent) VALUES (1, '', 75);
             INSERT INTO bookmarks (book_id, created_at, updated_at) VALUES (1, '', '');"
        ).expect("reading data");
        let root = std::env::temp_dir().join(format!("readalong-clear-audio-{}-{}", std::process::id(), Utc::now().timestamp_nanos_opt().unwrap()));
        for book_id in [1, 2] {
            let directory = root.join(format!("audio/book-{book_id}/chapter-0/part-0/voice"));
            fs::create_dir_all(&directory).expect("audio directory");
            let audio = directory.join("part.wav");
            fs::write(&audio, b"audio").expect("audio file");
            fs::write(directory.join("alignment.json"), b"{}").expect("alignment");
            for voice in ["bf_emma", "other_voice"] {
                connection.execute(
                    "INSERT INTO audio_parts (book_id, chapter_index, part_index, voice, audio_path, created_at, updated_at) VALUES (?, 0, 0, ?, ?, '', '')",
                    params![book_id, voice, audio.to_string_lossy()],
                ).expect("part");
                connection.execute(
                    "INSERT INTO audio_paragraphs (book_id, chapter_index, part_index, block_index, voice, text_hash, audio_path, created_at, updated_at) VALUES (?, 0, 0, 0, ?, '', ?, '', '')",
                    params![book_id, voice, audio.to_string_lossy()],
                ).expect("paragraph");
                connection.execute(
                    "INSERT INTO audio_alignments (book_id, chapter_index, part_index, voice, audio_path, created_at, updated_at) VALUES (?, 0, 0, ?, ?, '', '')",
                    params![book_id, voice, audio.to_string_lossy()],
                ).expect("alignment record");
            }
        }

        clear_book_audio(&mut connection, &root, 1).expect("clear audio");
        assert!(!root.join("audio/book-1").exists());
        assert!(root.join("audio/book-2/chapter-0/part-0/voice/part.wav").exists());
        for table in ["audio_parts", "audio_paragraphs", "audio_alignments"] {
            let count: i64 = connection.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE book_id = 1"), [], |row| row.get(0)).unwrap();
            assert_eq!(count, 0, "{table}");
            let count: i64 = connection.query_row(&format!("SELECT COUNT(*) FROM {table} WHERE book_id = 2"), [], |row| row.get(0)).unwrap();
            assert_eq!(count, 2, "{table}");
        }
        let progress: f64 = connection.query_row("SELECT progress_percent FROM reading_progress WHERE book_id = 1", [], |row| row.get(0)).unwrap();
        assert_eq!(progress, 75.0);
        let bookmarks: i64 = connection.query_row("SELECT COUNT(*) FROM bookmarks WHERE book_id = 1", [], |row| row.get(0)).unwrap();
        assert_eq!(bookmarks, 1);
        assert!(get_reader(&connection, 1).unwrap().is_some());
        clear_book_audio(&mut connection, &root, 1).expect("already cleared audio");
        assert!(clear_book_audio(&mut connection, &root, 999).is_err());
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_clear_symlinked_book_audio() {
        let mut connection = search_test_connection();
        let root = std::env::temp_dir().join(format!("readalong-clear-symlink-{}-{}", std::process::id(), Utc::now().timestamp_nanos_opt().unwrap()));
        fs::create_dir_all(root.join("audio/book-2")).unwrap();
        fs::write(root.join("audio/book-2/part.wav"), b"preserve").unwrap();
        std::os::unix::fs::symlink(root.join("audio/book-2"), root.join("audio/book-1")).unwrap();
        connection.execute_batch("INSERT INTO audio_parts (book_id, chapter_index, part_index, voice, audio_path, created_at, updated_at) VALUES (1, 0, 0, 'voice', 'unused', '', '')").unwrap();
        assert!(clear_book_audio(&mut connection, &root, 1).is_err());
        assert!(root.join("audio/book-2/part.wav").exists());
        let count: i64 = connection.query_row("SELECT COUNT(*) FROM audio_parts WHERE book_id = 1", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn slugifies_titles_for_storage() {
        assert_eq!(
            slugify("My Youth Romantic Comedy, Vol. 1"),
            "my-youth-romantic-comedy-vol-1"
        );
        assert_eq!(slugify("!!!"), "book");
    }

    #[test]
    fn recognizes_numbered_chapter_title_formats() {
        for title in [
            "1 A regular chapter",
            "1: A colon-prefixed chapter",
            "Chapter001",
            "Chapter 1: Meeting an Angel",
            "CHAPTER 14: Christmas for Two",
        ] {
            assert!(is_progress_chapter_title(title), "{title}");
        }
        for title in [
            "Copyright",
            "Cast of Characters",
            "Afterword",
            "Chapter",
            "Chapter Notes",
        ] {
            assert!(!is_progress_chapter_title(title), "{title}");
        }
    }

    #[test]
    fn groups_split_chapter_files_and_ornamental_dividers_into_parts() {
        let raw_chapters = vec![
            RawChapterSummary {
                title: "4 Komachi Hikigaya is shrewdly scheming.".to_string(),
                source_href: "Text/chapter004.xhtml".to_string(),
                start_block_index: 10,
                end_block_index: 19,
            },
            RawChapterSummary {
                title: "Chapter004 B".to_string(),
                source_href: "Text/chapter004_b.xhtml".to_string(),
                start_block_index: 20,
                end_block_index: 29,
            },
            RawChapterSummary {
                title: "Chapter004 D".to_string(),
                source_href: "Text/chapter004_d.xhtml".to_string(),
                start_block_index: 30,
                end_block_index: 39,
            },
        ];
        let markers = vec![
            BlockMarker {
                block_index: 15,
                kind: "image".to_string(),
                asset_path: Some("../Images/Art_orn.jpg".to_string()),
                consumes_block: true,
            },
            BlockMarker {
                block_index: 19,
                kind: "image".to_string(),
                asset_path: Some("../Images/Art_orn.jpg".to_string()),
                consumes_block: true,
            },
            BlockMarker {
                block_index: 24,
                kind: "image".to_string(),
                asset_path: Some("../Images/Art_orn.jpg".to_string()),
                consumes_block: true,
            },
            BlockMarker {
                block_index: 29,
                kind: "image".to_string(),
                asset_path: Some("../Images/Art_orn.jpg".to_string()),
                consumes_block: true,
            },
        ];

        let chapters = build_reader_chapters(&raw_chapters, &markers).expect("chapters");

        assert_eq!(chapters.len(), 1);
        assert_eq!(
            chapters[0].title,
            "4 Komachi Hikigaya is shrewdly scheming."
        );
        assert_eq!(chapters[0].start_block_index, 10);
        assert_eq!(chapters[0].end_block_index, 39);
        assert_eq!(
            chapters[0]
                .parts
                .iter()
                .map(|part| (
                    part.title.as_str(),
                    part.start_block_index,
                    part.end_block_index
                ))
                .collect::<Vec<_>>(),
            vec![
                ("Part 1", 10, 14),
                ("Part 2", 16, 18),
                ("Part 3", 20, 23),
                ("Part 4", 25, 28),
                ("Part 5", 30, 39),
            ]
        );
    }

    #[test]
    fn groups_untitled_spine_files_under_the_preceding_named_chapter() {
        let raw_chapters = vec![
            RawChapterSummary {
                title: "2: We meet Meguri Shiromeguri once more.".to_string(),
                source_href: "Text/chapter002.xhtml".to_string(),
                start_block_index: 10,
                end_block_index: 19,
            },
            RawChapterSummary {
                title: "Chapter003".to_string(),
                source_href: "Text/chapter003.xhtml".to_string(),
                start_block_index: 20,
                end_block_index: 20,
            },
            RawChapterSummary {
                title: "Chapter004".to_string(),
                source_href: "Text/chapter004.xhtml".to_string(),
                start_block_index: 21,
                end_block_index: 29,
            },
            RawChapterSummary {
                title: "3: Just as he figured, Minami Sagami hasn’t changed.".to_string(),
                source_href: "Text/chapter005.xhtml".to_string(),
                start_block_index: 30,
                end_block_index: 39,
            },
        ];

        let chapters = build_reader_chapters(&raw_chapters, &[]).expect("chapters");

        assert_eq!(chapters.len(), 2);
        assert_eq!(
            chapters[0].title,
            "2: We meet Meguri Shiromeguri once more."
        );
        assert_eq!(chapters[0].start_block_index, 10);
        assert_eq!(chapters[0].end_block_index, 29);
        assert_eq!(
            chapters[1].title,
            "3: Just as he figured, Minami Sagami hasn’t changed."
        );
        assert_eq!(chapters[1].start_block_index, 30);
        assert_eq!(chapters[1].end_block_index, 39);
    }

    #[test]
    fn keeps_fallback_titled_chapters_separate_without_a_named_anchor() {
        let raw_chapters = vec![
            RawChapterSummary {
                title: "Chapter001".to_string(),
                source_href: "Text/chapter001.xhtml".to_string(),
                start_block_index: 0,
                end_block_index: 9,
            },
            RawChapterSummary {
                title: "Chapter002".to_string(),
                source_href: "Text/chapter002.xhtml".to_string(),
                start_block_index: 10,
                end_block_index: 19,
            },
        ];

        let chapters = build_reader_chapters(&raw_chapters, &[]).expect("chapters");

        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].title, "Chapter001");
        assert_eq!(chapters[1].title, "Chapter002");
    }

    #[test]
    fn removes_repeated_chapter_heading_blocks_from_display_blocks() {
        let body =
            "It was Sunday. The clear skies provided a brief respite from the rainy season. "
                .repeat(20);
        let blocks = readable_chapter_blocks(
            "4 Komachi Hikigaya is shrewdly scheming.",
            vec![
                ChapterBlock {
                    block_index: 1,
                    kind: "paragraph".to_string(),
                    text: format!("4 Komachi Hikigaya is shrewdly scheming. {body}"),
                    asset_path: None,
                    alt: String::new(),
                    tokens: Vec::new(),
                },
                ChapterBlock {
                    block_index: 2,
                    kind: "paragraph".to_string(),
                    text: "4".to_string(),
                    asset_path: None,
                    alt: String::new(),
                    tokens: Vec::new(),
                },
                ChapterBlock {
                    block_index: 3,
                    kind: "paragraph".to_string(),
                    text: "Komachi Hikigaya is shrewdly scheming.".to_string(),
                    asset_path: None,
                    alt: String::new(),
                    tokens: Vec::new(),
                },
                ChapterBlock {
                    block_index: 4,
                    kind: "paragraph".to_string(),
                    text: body.clone(),
                    asset_path: None,
                    alt: String::new(),
                    tokens: Vec::new(),
                },
            ],
        );

        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].block_index, 4);
        assert_eq!(blocks[0].text, body);
    }

    #[test]
    fn preserves_unique_prose_starting_with_a_heading_and_later_title_matches() {
        let connection = frequency_test_connection();
        let long = format!(
            "0: Headingonly was the first line. {}",
            "A story. ".repeat(100)
        );
        connection
            .execute(
                "UPDATE chapter_blocks SET text = ? WHERE book_id = 1 AND block_index = 1",
                [&long],
            )
            .unwrap();
        connection.execute(
            "UPDATE chapter_blocks SET text = '0: Headingonly' WHERE book_id = 1 AND block_index = 3",
            [],
        ).unwrap();
        let chapter = get_chapter(&connection, 1, 1).unwrap().unwrap();
        let paragraphs = part_audio_paragraphs(&connection, 1, 1, 0).unwrap();
        assert_eq!((chapter.blocks.len(), paragraphs.len()), (3, 3));
        assert_eq!(chapter.blocks[0].text, long);
        assert_eq!(paragraphs[0].text, long);
        assert_eq!(paragraphs[2].text, "0: Headingonly");
        assert_eq!(search_book(&connection, 1, "first line").unwrap().len(), 1);
    }

    #[test]
    fn only_ornament_filenames_split_parts_and_hide_images() {
        for path in ["Art_orn.jpg", "ART_ORN2.PNG", "Images/ornament-01.svg"] {
            assert!(is_divider_path(path), "{path}");
        }
        for path in [
            "Images/morning.jpg",
            "Images/unicorn.png",
            "orn/plate.jpg",
            "corner.gif",
        ] {
            assert!(!is_divider_path(path), "{path}");
        }
        let connection = search_test_connection();
        connection
            .execute(
                "UPDATE chapter_blocks SET asset_path = 'orn/morning.jpg' WHERE kind = 'image'",
                [],
            )
            .unwrap();
        let chapter = get_chapter(&connection, 1, 0).unwrap().unwrap();
        assert_eq!(
            chapter.blocks[2].asset_path.as_deref(),
            Some("orn/morning.jpg")
        );
        let chapters = chapter_summaries(&connection, 1).unwrap();
        assert_eq!(chapters[0].parts[0].end_block_index, 2);
        connection
            .execute(
                "UPDATE chapter_blocks SET asset_path = 'Art_orn.jpg' WHERE kind = 'image'",
                [],
            )
            .unwrap();
        let chapter = get_chapter(&connection, 1, 0).unwrap().unwrap();
        assert_eq!(chapter.blocks.len(), 2);
        let chapters = chapter_summaries(&connection, 1).unwrap();
        assert_eq!(chapters[0].parts[0].end_block_index, 1);
    }

    #[test]
    fn failed_frequency_rebuild_preserves_the_previous_cache() {
        let connection = frequency_test_connection();
        ensure_book_word_frequency_cache(&connection, 1).unwrap();
        let count = || {
            connection
                .query_row(
                    "SELECT count(*) FROM book_word_frequencies WHERE book_id = 1",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
        };
        let previous = count();
        assert!(previous > 0);
        connection
            .execute_batch(
                "UPDATE book_word_frequency_cache SET algorithm_version = 8;
             CREATE TRIGGER reject_cache BEFORE INSERT ON book_word_frequencies
             BEGIN SELECT RAISE(ABORT, 'failed insert'); END;",
            )
            .unwrap();
        assert!(ensure_book_word_frequency_cache(&connection, 1).is_err());
        assert_eq!(count(), previous);
        assert!(connection.is_autocommit());
    }

    fn write_sample_epub(path: &Path, chapter: &[u8]) {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(fs::File::create_new(path).unwrap());
        for (name, data) in [
            ("META-INF/container.xml", br#"<container><rootfile full-path="book.opf"/></container>"#.as_slice()),
            ("book.opf", br#"<package><manifest><item id="one" href="chapter1.xhtml"/></manifest><spine><itemref idref="one"/></spine></package>"#),
            ("chapter1.xhtml", chapter),
            ("Art_orn.jpg", b"sample image"),
        ] {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn imports_once_and_preserves_old_paragraph_positions_when_recovering_dividers() {
        let root = std::env::temp_dir().join(format!(
            "readalong-import-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let mut connection = connect(&root.join("reader.sqlite3")).unwrap();
        let source = root.join("Story.epub");
        write_sample_epub(
            &source,
            br#"<div>First<img src="Art_orn.jpg">tail</div><p>Second</p>"#,
        );
        assert!(matches!(
            import_book(&mut connection, &root, &source).unwrap(),
            ImportOutcome::Imported
        ));
        assert!(matches!(
            import_book(&mut connection, &root, &source).unwrap(),
            ImportOutcome::Skipped
        ));
        let book = get_reader(&connection, 1).unwrap().unwrap();
        assert_eq!(book.title, "Story");
        assert_eq!(book.chapters[0].parts.len(), 2);
        assert_eq!(readable_audio_parts(&connection, 1).unwrap().len(), 2);
        assert_eq!(
            part_audio_paragraphs(&connection, 1, 0, 1).unwrap()[0].text,
            "tail"
        );
        let stored: String = connection
            .query_row("SELECT stored_path FROM books WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(fs::read(&stored).unwrap(), fs::read(&source).unwrap());
        assert_eq!(fs::read_dir(root.join("books")).unwrap().count(), 1);

        // Simulate the original paragraph-only storage of the same EPUB.
        connection.execute_batch(
            "DELETE FROM book_divider_cache;
             DELETE FROM chapter_blocks WHERE block_index IN (1, 2);
             UPDATE chapter_blocks SET text = 'First tail' WHERE block_index = 0;
             UPDATE chapter_blocks SET block_index = 1 WHERE block_index = 3;
             UPDATE book_chapters SET end_block_index = 1;
             INSERT INTO reading_progress (book_id, last_read_at, last_block_index) VALUES (1, '', 1);",
        ).unwrap();
        let open_reader = || {
            Connection::open_with_flags(
                root.join("reader.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap()
        };
        let readonly = open_reader();
        assert_eq!(readable_audio_parts(&readonly, 1).unwrap().len(), 2);
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM book_divider_cache", [], |row| row
                    .get::<_, i64>(0),)
                .unwrap(),
            0
        );
        drop(readonly);
        connection
            .execute("DROP TABLE book_divider_cache", [])
            .unwrap();
        let unupgraded = open_reader();
        assert_eq!(list_books(&unupgraded).unwrap().len(), 1);
        assert_eq!(readable_audio_parts(&unupgraded, 1).unwrap().len(), 2);
        drop(connection);
        let connection = connect(&root.join("reader.sqlite3")).unwrap();
        assert_eq!(readable_audio_parts(&connection, 1).unwrap().len(), 2);
        fs::remove_file(stored).unwrap();
        assert_eq!(readable_audio_parts(&unupgraded, 1).unwrap().len(), 2);
        drop(unupgraded);
        let reader = get_reader(&connection, 1).unwrap().unwrap();
        assert_eq!(reader.chapters[0].parts[1].start_block_index, 1);
        assert_eq!(reader.progress.last_block_index, 1);
        assert_eq!(
            part_audio_paragraphs(&connection, 1, 0, 1).unwrap()[0].text,
            "Second"
        );
        drop(connection);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_oversized_chapter_before_writing_book_data() {
        let root = std::env::temp_dir().join(format!(
            "readalong-rejected-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let mut connection = connect(&root.join("reader.sqlite3")).unwrap();
        let source = root.join("Oversized.epub");
        write_sample_epub(&source, &vec![b'a'; 8 * 1024 * 1024 + 1]);
        let error = import_book(&mut connection, &root, &source).err().unwrap();
        assert!(error.to_string().contains("extraction limit"), "{error}");
        assert!(list_books(&connection).unwrap().is_empty());
        assert_eq!(fs::read_dir(root.join("books")).unwrap().count(), 0);
        assert!(source.exists());
        drop(connection);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn annotates_frequency_for_spaced_chapter_number_titles() {
        let connection = frequency_test_connection();
        connection
            .execute(
                "UPDATE book_chapters SET title = 'Chapter 1: Meeting an Angel' WHERE book_id = 1 AND chapter_index = 1",
                [],
            )
            .expect("chapter title");
        connection
            .execute(
                "INSERT INTO book_word_frequency_cache (book_id, generated_at, algorithm_version) VALUES (1, ?, 7)",
                params![now_iso()],
            )
            .expect("old empty cache");

        let frequencies = book_word_frequency_map(&connection, 1).expect("frequencies");
        let block = ChapterBlock {
            block_index: 2,
            kind: "paragraph".to_string(),
            text: "wugalpha".to_string(),
            asset_path: None,
            alt: String::new(),
            tokens: Vec::new(),
        };
        let block = with_reader_tokens(block, &frequencies);
        assert_eq!(block.tokens[0].frequency_count, Some(4));
        assert_eq!(block.tokens[0].frequency_level, Some(CefrLevel::A2));
    }

    #[test]
    fn caches_frequency_counts_for_progress_chapters_only() {
        let connection = frequency_test_connection();

        ensure_book_word_frequency_cache(&connection, 1).expect("cache");
        let frequencies = book_word_frequency_map(&connection, 1).expect("frequencies");

        assert_eq!(
            frequencies.get("the").map(|frequency| frequency.count),
            Some(1)
        );
        assert_eq!(
            frequencies.get("wugalpha").map(|frequency| frequency.count),
            Some(4)
        );
        assert_eq!(
            frequencies.get("wugbeta").map(|frequency| frequency.count),
            Some(2)
        );
        assert_eq!(
            frequencies.get("wuggamma").map(|frequency| frequency.count),
            Some(1)
        );
        assert!(!frequencies.contains_key("copyrightonly"));
        assert!(!frequencies.contains_key("headingonly"));
    }

    #[test]
    fn assigns_more_frequent_words_to_earlier_levels() {
        let connection = frequency_test_connection();
        let frequencies = book_word_frequency_map(&connection, 1).expect("frequencies");

        assert_eq!(frequencies["the"].level, CefrLevel::A1);
        assert_eq!(frequencies["wugalpha"].level, CefrLevel::A2);
        assert_eq!(frequencies["wuggamma"].level, CefrLevel::C2);
        assert!(
            frequency_level_rank(frequencies["wugalpha"].level)
                < frequency_level_rank(frequencies["wuggamma"].level)
        );
    }

    #[test]
    fn annotates_chapter_tokens_from_cached_frequency_counts() {
        let connection = frequency_test_connection();
        let chapter = get_chapter(&connection, 1, 1)
            .expect("chapter")
            .expect("chapter");
        let token = chapter.blocks[0]
            .tokens
            .iter()
            .find(|token| token.normalized_text == "wugalpha")
            .expect("wugalpha token");

        assert_eq!(token.frequency_count, Some(4));
        assert_eq!(token.frequency_level, Some(CefrLevel::A2));
    }

    #[test]
    fn reuses_existing_frequency_cache_without_recounting() {
        let connection = frequency_test_connection();
        ensure_book_word_frequency_cache(&connection, 1).expect("cache");
        connection
            .execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (1, 1, 5, 'paragraph', 'wugalpha newword', NULL, '')
                "#,
                [],
            )
            .expect("extra block");

        ensure_book_word_frequency_cache(&connection, 1).expect("cached");
        let frequencies = book_word_frequency_map(&connection, 1).expect("frequencies");

        assert_eq!(
            frequencies.get("wugalpha").map(|frequency| frequency.count),
            Some(4)
        );
        assert!(!frequencies.contains_key("newword"));
    }

    #[test]
    fn saves_wordlist_entry_from_reader_token() {
        let connection = frequency_test_connection();

        let entry = save_wordlist_entry(
            &connection,
            1,
            1,
            2,
            2,
            "wugalpha",
            "wugalpha",
            "Fallback context.",
            "",
        )
        .expect("entry");
        let entries = list_wordlist_entries(&connection).expect("entries");

        assert_eq!(entries.len(), 1);
        assert_eq!(entry.root_word, "wugalpha");
        assert_eq!(entry.book_title, "Book");
        assert_eq!(entry.chapter_index, 1);
        assert_eq!(entry.block_index, 2);
        assert_eq!(entry.token_index, 2);
        assert!(entry.context.contains("wugalpha"));
    }

    #[test]
    fn saves_wordlist_entry_when_reader_chapter_differs_from_raw_block() {
        let connection = frequency_test_connection();
        let text = "The girl in the seat beside me hadn’t spoken a word to me today, either. Maybe the reason English education in Japan doesn’t work is because they force you into pairs for compulsory conversation.";
        connection
            .execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (1, 1, 6, 'paragraph', ?, NULL, '')
                "#,
                params![text],
            )
            .expect("block");
        let token_index = cefr::tokenize_text(text)
            .iter()
            .position(|token| token.normalized_text == "compulsory")
            .expect("compulsory token");

        let entry = save_wordlist_entry(
            &connection,
            1,
            99,
            6,
            token_index,
            "compulsory",
            "compulsory",
            text,
            "",
        )
        .expect("entry");

        assert_eq!(entry.chapter_index, 99);
        assert_eq!(entry.block_index, 6);
        assert_eq!(entry.root_word, "compulsory");
        assert!(entry.context.contains("compulsory conversation"));
    }

    #[test]
    fn wordlist_reuses_existing_root_entry() {
        let connection = frequency_test_connection();

        let first = save_wordlist_entry(
            &connection,
            1,
            1,
            2,
            2,
            "wugalpha",
            "wugalpha",
            "",
            "",
        )
        .expect("first entry");
        let duplicate = save_wordlist_entry(
            &connection,
            1,
            1,
            3,
            0,
            "wugalpha",
            "wugalpha",
            "",
            "",
        )
        .expect("duplicate entry");
        let entries = list_wordlist_entries(&connection).expect("entries");

        assert_eq!(first.id, duplicate.id);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].block_index, 2);
    }

    #[test]
    fn queues_each_blue_word_occurrence_once_per_day() {
        let connection = frequency_test_connection();
        save_wordlist_entry(
            &connection,
            1,
            1,
            2,
            2,
            "wugalpha",
            "wugalpha",
            "",
            "",
        )
        .expect("word list entry");

        assert!(mark_read_block_and_enqueue_blue_prefetch(&connection, 1, 2).expect("queue"));
        assert!(!mark_read_block_and_enqueue_blue_prefetch(&connection, 1, 2).expect("dedupe"));

        let job_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM definition_prefetch_jobs", [], |row| row.get(0))
            .expect("job count");
        assert_eq!(job_count, 2);

        let first = next_definition_prefetch_job(&connection)
            .expect("next job")
            .expect("queued job");
        assert_eq!(first.word, "wugalpha");
        assert!(first.context.starts_with("wugalpha\n\n"));
        assert!(first.context.contains("the wugalpha wugalpha wugalpha"));
    }

    #[test]
    fn token_lookup_context_uses_the_same_sentence_key_as_prefetching() {
        let connection = frequency_test_connection();

        let context = dictionary_context_for_token(&connection, 1, 2, 2)
            .expect("lookup context")
            .expect("word token");
        assert_eq!(context.word, "wugalpha");
        assert_eq!(context.root_word, "wugalpha");
        assert_eq!(context.context_key, crate::dictionary::context_cache_key(&context.context));
        assert!(context.context.ends_with("the wugalpha wugalpha wugalpha wugbeta wuggamma"));
    }

    #[test]
    fn deleting_a_word_cancels_pending_and_failed_prefetches() {
        let connection = frequency_test_connection();
        save_wordlist_entry(&connection, 1, 1, 2, 2, "wugalpha", "wugalpha", "", "")
            .expect("entry");
        assert!(mark_read_block_and_enqueue_blue_prefetch(&connection, 1, 2).unwrap());
        let failed = next_definition_prefetch_job(&connection).unwrap().unwrap();
        assert!(set_definition_prefetch_job_status(&connection, &failed, "running", "").unwrap());
        assert!(set_definition_prefetch_job_status(&connection, &failed, "failed", "offline").unwrap());
        let pending = next_definition_prefetch_job(&connection).unwrap().unwrap();

        assert!(delete_wordlist_entry(&connection, "wugalpha").expect("delete"));
        assert!(list_wordlist_entries(&connection).expect("entries").is_empty());
        assert!(!set_definition_prefetch_job_status(&connection, &pending, "running", "").unwrap());
        assert!(!reset_definition_prefetch_jobs(&connection).unwrap());
        assert!(next_definition_prefetch_job(&connection).unwrap().is_none());
    }

    #[test]
    fn background_enrichment_rechecks_the_saved_word_before_sending_context() {
        let path = std::env::temp_dir().join(format!(
            "readalong-wordlist-{}-{}.sqlite3", std::process::id(), Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let connection = frequency_test_connection();
        connection.execute("VACUUM INTO ?", params![path.to_string_lossy()]).unwrap();
        let db = Connection::open(&path).unwrap();
        let entry = save_wordlist_entry(&db, 1, 1, 2, 2, "wugalpha", "wugalpha", "", "").unwrap();
        assert!(ensure_word_saved(&path, "wugalpha", Some(entry.id)).is_ok());
        assert!(ensure_word_saved(&path, "wugalpha", None).is_ok());
        delete_wordlist_entry(&db, "wugalpha").unwrap();
        assert!(ensure_word_saved(&path, "wugalpha", None).is_err());
        save_wordlist_entry(&db, 1, 1, 2, 2, "wugalpha", "wugalpha", "", "").unwrap();
        assert!(ensure_word_saved(&path, "wugalpha", Some(entry.id)).is_err());
        drop(db);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn startup_drops_prefetches_left_over_from_old_deletions() {
        let connection = frequency_test_connection();
        connection.execute("DROP TRIGGER cancel_word_prefetch", []).unwrap();
        save_wordlist_entry(&connection, 1, 1, 2, 2, "wugalpha", "wugalpha", "", "").unwrap();
        assert!(mark_read_block_and_enqueue_blue_prefetch(&connection, 1, 2).unwrap());
        delete_wordlist_entry(&connection, "wugalpha").unwrap();
        assert!(!reset_definition_prefetch_jobs(&connection).unwrap());
        assert!(next_definition_prefetch_job(&connection).unwrap().is_none());
    }

    #[test]
    fn toggles_reader_highlight_range() {
        let connection = frequency_test_connection();

        let created = toggle_highlight(&connection, 1, 1, 2, 1, 3, 0, 8, "wugalpha wugalpha")
            .expect("highlight")
            .expect("created");
        let highlights = list_book_highlights(&connection, 1).expect("highlights");

        assert_eq!(highlights.len(), 1);
        assert_eq!(created.text, "wugalpha wugalpha");
        assert_eq!(highlights[0].start_token_index, 1);
        assert_eq!(highlights[0].end_token_index, 3);
        assert_eq!(highlights[0].end_offset, 8);

        let removed = toggle_highlight(&connection, 1, 1, 2, 1, 3, 0, 8, "wugalpha wugalpha")
            .expect("toggle");

        assert!(removed.is_none());
        assert!(list_book_highlights(&connection, 1)
            .expect("highlights")
            .is_empty());
    }

    #[test]
    fn wordlist_lookup_error_keeps_saved_entry() {
        let connection = frequency_test_connection();
        let entry =
            save_wordlist_entry(&connection, 1, 1, 2, 2, "wugalpha", "wugalpha", "", "")
                .expect("entry");

        let updated =
            update_wordlist_entry_lookup(&connection, entry.id, None, "offline").expect("update");
        let entries = list_wordlist_entries(&connection).expect("entries");

        assert_eq!(updated.expect("updated").definition_lookup_error, "offline");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].definition, "");
    }

    #[test]
    fn wordlist_lookup_cache_preserves_ai_enrichment() {
        let connection = frequency_test_connection();
        let entry =
            save_wordlist_entry(&connection, 1, 1, 2, 2, "wugalpha", "wugalpha", "", "")
                .expect("entry");
        let lookup = crate::dictionary::DictionaryLookup {
            image_query: None,
            word: "wugalpha".to_string(),
            selected_word: "wugalpha".to_string(),
            word_type: "adjective".to_string(),
            cefr_level: "C2".to_string(),
            phonetics: vec!["/wug-alpha/".to_string()],
            audio_url: "https://example.com/wugalpha.mp3".to_string(),
            source_url: "https://example.com/wugalpha".to_string(),
            definitions: vec![crate::dictionary::DictionaryDefinition {
                entry_id: "wugalpha".to_string(),
                word_type: "adjective".to_string(),
                number: 2,
                definition: "required by rule".to_string(),
                examples: vec!["A compulsory task.".to_string()],
                source_url: "https://example.com/wugalpha".to_string(),
            }],
            context_definition: crate::dictionary::DictionaryChoice {
                entry_id: Some("wugalpha".to_string()),
                definition_number: Some(2),
                definition: "required by rule".to_string(),
                examples: vec!["A compulsory task.".to_string()],
                ai_explanation: "The context is about being forced into pairs.".to_string(),
                matched: true,
            },
            simple_meaning: "required".to_string(),
            in_context_meaning: "The conversation exercise is mandatory.".to_string(),
            original_meaning: "From a sense of compulsion.".to_string(),
        };

        let updated = update_wordlist_entry_lookup(&connection, entry.id, Some(&lookup), "")
            .expect("update")
            .expect("updated");

        assert_eq!(updated.simple_meaning, "required");
        assert_eq!(
            updated.in_context_meaning,
            "The conversation exercise is mandatory."
        );
        assert_eq!(updated.original_meaning, "From a sense of compulsion.");
        assert_eq!(
            updated.ai_explanation,
            "The context is about being forced into pairs."
        );
    }

    #[test]
    fn dictionary_cache_round_trips_oxford_and_context_payloads() {
        let connection = frequency_test_connection();
        save_oxford_cache(&connection, "wugalpha", "{\"definitions\":[]}").expect("oxford");
        save_context_cache(&connection, "wugalpha", "the wugalpha", "{\"word\":\"wugalpha\"}")
            .expect("context");

        assert_eq!(
            get_oxford_cache(&connection, "wugalpha").expect("read oxford"),
            Some("{\"definitions\":[]}".to_string())
        );
        assert_eq!(
            get_context_cache(&connection, "wugalpha", "the wugalpha").expect("read context"),
            Some("{\"word\":\"wugalpha\"}".to_string())
        );
    }

    #[test]
    fn virtual_dividers_split_after_their_previous_paragraph() {
        let parts = build_chapter_parts(
            10,
            20,
            &[BlockMarker {
                block_index: 14,
                kind: "image".to_string(),
                asset_path: Some("../Images/Art_orn.jpg".to_string()),
                consumes_block: false,
            }],
        );

        assert_eq!(
            parts
                .iter()
                .map(|part| (part.start_block_index, part.end_block_index))
                .collect::<Vec<_>>(),
            vec![(10, 14), (15, 20)]
        );
    }

    #[test]
    fn search_book_ignores_empty_and_short_queries() {
        let connection = search_test_connection();

        assert!(search_book(&connection, 1, "").expect("empty").is_empty());
        assert!(search_book(&connection, 1, "a").expect("short").is_empty());
    }

    #[test]
    fn search_book_finds_case_insensitive_paragraph_matches_in_order() {
        let connection = search_test_connection();

        let results = search_book(&connection, 1, "Lantern").expect("results");

        assert_eq!(
            results
                .iter()
                .map(|result| (result.chapter_index, result.block_index))
                .collect::<Vec<_>>(),
            vec![(0, 1), (1, 3)]
        );
        assert_eq!(results[0].chapter_title, "1 One");
        assert_eq!(results[0].match_count, 2);
        assert!(results[0].snippet.contains("Lantern"));
    }

    #[test]
    fn search_book_ignores_image_blocks() {
        let connection = search_test_connection();

        let results = search_book(&connection, 1, "imageonly").expect("results");

        assert!(results.is_empty());
    }

    #[test]
    fn search_book_caps_results() {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash-search-cap', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        connection
            .execute(
                r#"
                INSERT INTO book_chapters (
                    book_id, chapter_index, title, source_href, start_block_index, end_block_index
                ) VALUES (1, 0, '1 One', 'chapter001.xhtml', 0, 120)
                "#,
                [],
            )
            .expect("chapter");
        for block_index in 0..120 {
            connection
                .execute(
                    r#"
                    INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                    VALUES (1, 0, ?, 'paragraph', 'needle text', NULL, '')
                    "#,
                    params![block_index],
                )
                .expect("block");
        }

        let results = search_book(&connection, 1, "needle").expect("results");

        assert_eq!(results.len(), 100);
        assert_eq!(results[99].block_index, 99);
    }

    #[test]
    fn migrates_legacy_reading_progress_columns() {
        let connection = Connection::open_in_memory().expect("connection");
        connection
            .execute_batch(
                r#"
                CREATE TABLE reading_progress (
                    book_id INTEGER PRIMARY KEY,
                    last_read_at TEXT NOT NULL,
                    last_chapter_index INTEGER NOT NULL DEFAULT 0,
                    last_block_index INTEGER NOT NULL DEFAULT 0,
                    progress_percent REAL NOT NULL DEFAULT 0
                );
                "#,
            )
            .expect("legacy schema");

        migrate_reading_progress(&connection).expect("migration");

        let columns = table_columns(&connection, "reading_progress");
        for column in [
            "last_part_index",
            "last_scroll_ratio",
            "last_audio_time_seconds",
            "last_audio_duration_seconds",
            "last_playing_block_index",
            "last_playing_token_index",
        ] {
            assert!(columns.iter().any(|item| item == column), "{column}");
        }
    }

    #[test]
    fn saves_and_reads_rich_progress_with_clamps() {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        migrate_reading_progress(&connection).expect("migration");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        connection
            .execute(
                r#"
                INSERT INTO book_chapters (
                    book_id, chapter_index, title, source_href, start_block_index, end_block_index
                ) VALUES (1, 2, 'Chapter', 'chapter.xhtml', 40, 50)
                "#,
                [],
            )
            .expect("chapter");
        connection
            .execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (1, 2, 42, 'paragraph', 'Text', NULL, '')
                "#,
                [],
            )
            .expect("block");

        save_progress(
            &connection,
            1,
            2,
            3,
            42,
            1.25,
            Some(12.5),
            Some(10.0),
            Some(41),
            Some(7),
            125.0,
        )
        .expect("save");

        let reader = get_reader(&connection, 1).expect("reader").expect("book");
        assert_eq!(reader.progress.last_chapter_index, 0);
        assert_eq!(reader.progress.last_part_index, 0);
        assert_eq!(reader.progress.last_block_index, 42);
        assert_eq!(reader.progress.last_scroll_ratio, 1.0);
        assert_eq!(reader.progress.last_audio_time_seconds, Some(10.0));
        assert_eq!(reader.progress.last_audio_duration_seconds, Some(10.0));
        assert_eq!(reader.progress.last_playing_block_index, Some(41));
        assert_eq!(reader.progress.last_playing_token_index, Some(7));
        assert_eq!(reader.progress.progress_percent, 100.0);
    }

    #[test]
    fn saves_and_overwrites_word_bookmark() {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        connection
            .execute(
                r#"
                INSERT INTO book_chapters (
                    book_id, chapter_index, title, source_href, start_block_index, end_block_index
                ) VALUES (1, 0, '1 Chapter', 'chapter001.xhtml', 40, 50)
                "#,
                [],
            )
            .expect("chapter");
        connection
            .execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (1, 0, 42, 'paragraph', 'First bookmarked word', NULL, '')
                "#,
                [],
            )
            .expect("block");

        save_bookmark(
            &connection,
            1,
            0,
            0,
            42,
            1,
            "bookmarked",
            "bookmark",
            1.25,
            125.0,
        )
        .expect("save bookmark");
        save_bookmark(&connection, 1, 0, 0, 42, 2, "word", "word", 0.25, 35.0)
            .expect("overwrite bookmark");

        let bookmark = get_reader(&connection, 1)
            .expect("reader")
            .expect("book")
            .bookmark
            .expect("bookmark");
        assert_eq!(bookmark.chapter_index, 0);
        assert_eq!(bookmark.part_index, 0);
        assert_eq!(bookmark.block_index, 42);
        assert_eq!(bookmark.token_index, 2);
        assert_eq!(bookmark.word, "word");
        assert_eq!(bookmark.root_word, "word");
        assert_eq!(bookmark.scroll_ratio, 0.25);
        assert_eq!(bookmark.progress_percent, 35.0);
    }

    #[test]
    fn normalizes_saved_chapter_from_saved_block_on_read() {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        migrate_reading_progress(&connection).expect("migration");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        for (chapter_index, title, source_href, start_block, end_block) in [
            (1, "1 One", "chapter001.xhtml", 1, 10),
            (2, "2 Two", "chapter002.xhtml", 40, 50),
        ] {
            connection
                .execute(
                    r#"
                    INSERT INTO book_chapters (
                        book_id, chapter_index, title, source_href, start_block_index, end_block_index
                    ) VALUES (1, ?, ?, ?, ?, ?)
                    "#,
                    params![chapter_index, title, source_href, start_block, end_block],
                )
                .expect("chapter");
        }
        connection
            .execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (1, 2, 42, 'paragraph', 'Text', NULL, '')
                "#,
                [],
            )
            .expect("block");
        connection
            .execute(
                r#"
                INSERT INTO reading_progress (
                    book_id, last_read_at, last_chapter_index, last_part_index, last_block_index,
                    last_scroll_ratio, progress_percent
                ) VALUES (1, ?, 1, 0, 42, 0.5, 25)
                "#,
                params![timestamp],
            )
            .expect("progress");

        let reader = get_reader(&connection, 1).expect("reader").expect("book");
        assert_eq!(reader.progress.last_chapter_index, 1);
        assert_eq!(reader.progress.last_part_index, 0);
        assert_eq!(reader.progress.last_block_index, 42);
    }

    #[test]
    fn preserves_audio_progress_when_same_part_save_omits_audio() {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        migrate_reading_progress(&connection).expect("migration");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        connection
            .execute(
                r#"
                INSERT INTO book_chapters (
                    book_id, chapter_index, title, source_href, start_block_index, end_block_index
                ) VALUES (1, 0, '1 One', 'chapter001.xhtml', 40, 50)
                "#,
                [],
            )
            .expect("chapter");
        connection
            .execute(
                r#"
                INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                VALUES (1, 0, 42, 'paragraph', 'Text', NULL, '')
                "#,
                [],
            )
            .expect("block");

        save_progress(
            &connection,
            1,
            0,
            0,
            42,
            0.1,
            Some(12.0),
            Some(100.0),
            Some(42),
            Some(3),
            10.0,
        )
        .expect("audio save");
        save_progress(&connection, 1, 0, 0, 42, 0.2, None, None, None, None, 10.0)
            .expect("scroll save");

        let reader = get_reader(&connection, 1).expect("reader").expect("book");
        assert_eq!(reader.progress.last_scroll_ratio, 0.2);
        assert_eq!(reader.progress.last_audio_time_seconds, Some(12.0));
        assert_eq!(reader.progress.last_audio_duration_seconds, Some(100.0));
        assert_eq!(reader.progress.last_playing_block_index, Some(42));
        assert_eq!(reader.progress.last_playing_token_index, Some(3));
    }

    #[test]
    fn progress_percent_counts_only_numbered_chapter_characters() {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        migrate_reading_progress(&connection).expect("migration");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");

        for (chapter_index, title, source_href, block_index) in [
            (0, "Copyright", "copyright.xhtml", 0),
            (1, "1 One", "chapter001.xhtml", 1),
            (2, "2 Two", "chapter002.xhtml", 2),
            (3, "BT Bonus track!", "bonus.xhtml", 3),
        ] {
            connection
                .execute(
                    r#"
                    INSERT INTO book_chapters (
                        book_id, chapter_index, title, source_href, start_block_index, end_block_index
                    ) VALUES (1, ?, ?, ?, ?, ?)
                    "#,
                    params![chapter_index, title, source_href, block_index, block_index],
                )
                .expect("chapter");
            connection
                .execute(
                    r#"
                    INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                    VALUES (1, ?, ?, 'paragraph', ?, NULL, '')
                    "#,
                    params![chapter_index, block_index, "x".repeat(100)],
                )
                .expect("block");
        }

        save_progress(&connection, 1, 2, 0, 2, 0.0, None, None, None, None, 99.0).expect("save");

        let reader = get_reader(&connection, 1).expect("reader").expect("book");
        assert_eq!(reader.total_progress_units, 200);
        assert_eq!(reader.progress.progress_percent, 50.0);

        let books = list_books(&connection).expect("books");
        assert_eq!(books[0].progress_percent, 50.0);
    }

    #[test]
    fn rapid_playback_saves_reuse_chapters_and_keep_the_latest_position() {
        let connection = frequency_test_connection();
        let chapters = chapter_summaries(&connection, 1).expect("chapters");
        // A cached save must not query or rebuild the chapter structure again.
        connection.execute("DROP TABLE book_chapters", []).expect("remove chapter source");
        for time in 0..100 {
            save_progress_with_chapters(
                &connection, &chapters, 1, 99, 99, 2, 0.2,
                Some(time as f64), Some(120.0), Some(2), Some(3), 99.0,
            ).expect("cached playback save");
        }
        let saved = connection.query_row(
            "SELECT last_chapter_index, last_part_index, last_audio_time_seconds, last_playing_token_index FROM reading_progress WHERE book_id = 1",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, f64>(2)?, row.get::<_, i64>(3)?)),
        ).expect("saved progress");
        assert_eq!(saved, (1, 0, 99.0, 3));
    }

    fn frequency_test_connection() -> Connection {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash-frequency', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        for (chapter_index, title, source_href, start_block_index, end_block_index) in [
            (0, "Copyright", "copyright.xhtml", 0, 0),
            (1, "0: Headingonly", "chapter000.xhtml", 1, 3),
            (2, "Translation Notes", "notes.xhtml", 4, 4),
        ] {
            connection
                .execute(
                    r#"
                    INSERT INTO book_chapters (
                        book_id, chapter_index, title, source_href, start_block_index, end_block_index
                    ) VALUES (1, ?, ?, ?, ?, ?)
                    "#,
                    params![chapter_index, title, source_href, start_block_index, end_block_index],
                )
                .expect("chapter");
        }
        for (chapter_index, block_index, text) in [
            (0, 0, "copyrightonly copyrightonly"),
            (1, 1, "0: Headingonly"),
            (1, 2, "the wugalpha wugalpha wugalpha wugbeta wuggamma"),
            (1, 3, "wugalpha wugbeta"),
            (2, 4, "notesonly notesonly notesonly"),
        ] {
            connection
                .execute(
                    r#"
                    INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                    VALUES (1, ?, ?, 'paragraph', ?, NULL, '')
                    "#,
                    params![chapter_index, block_index, text],
                )
                .expect("block");
        }
        connection
    }

    fn search_test_connection() -> Connection {
        let connection = Connection::open_in_memory().expect("connection");
        connection.execute_batch(SCHEMA).expect("schema");
        let timestamp = now_iso();
        connection
            .execute(
                r#"
                INSERT INTO books (
                    id, slug, title, author, content_hash, original_filename, stored_path,
                    cover_asset_path, created_at, updated_at
                ) VALUES (1, 'book', 'Book', '', 'hash-search', 'book.epub', '/tmp/book.epub', NULL, ?, ?)
                "#,
                params![timestamp, timestamp],
            )
            .expect("book");
        for (chapter_index, title, source_href, start_block_index, end_block_index) in [
            (0, "1 One", "chapter001.xhtml", 0, 2),
            (1, "2 Two", "chapter002.xhtml", 3, 4),
        ] {
            connection
                .execute(
                    r#"
                    INSERT INTO book_chapters (
                        book_id, chapter_index, title, source_href, start_block_index, end_block_index
                    ) VALUES (1, ?, ?, ?, ?, ?)
                    "#,
                    params![chapter_index, title, source_href, start_block_index, end_block_index],
                )
                .expect("chapter");
        }
        for (chapter_index, block_index, kind, text, asset_path, alt) in [
            (0, 0, "paragraph", "A quiet opening paragraph", None, ""),
            (
                0,
                1,
                "paragraph",
                "Lantern light and another lantern on the wall",
                None,
                "",
            ),
            (0, 2, "image", "", Some("imageonly.png"), "imageonly"),
            (
                1,
                3,
                "paragraph",
                "The final LANTERN waited upstairs",
                None,
                "",
            ),
            (1, 4, "paragraph", "No matching term here", None, ""),
        ] {
            connection
                .execute(
                    r#"
                    INSERT INTO chapter_blocks (book_id, chapter_index, block_index, kind, text, asset_path, alt)
                    VALUES (1, ?, ?, ?, ?, ?, ?)
                    "#,
                    params![chapter_index, block_index, kind, text, asset_path, alt],
                )
                .expect("block");
        }
        connection
    }

    fn frequency_level_rank(level: CefrLevel) -> u8 {
        match level {
            CefrLevel::A1 => 1,
            CefrLevel::A2 => 2,
            CefrLevel::B1 => 3,
            CefrLevel::B2 => 4,
            CefrLevel::C1 => 5,
            CefrLevel::C2 => 6,
        }
    }

    fn table_columns(connection: &Connection, table: &str) -> Vec<String> {
        let mut statement = connection
            .prepare(&format!("PRAGMA table_info({table})"))
            .expect("table info");
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .expect("columns")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("column names")
    }
}
