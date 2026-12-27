use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{anyhow, ensure, Context, Result};
use roxmltree::Document;
use scraper::{ElementRef, Html, Selector};
use zip::ZipArchive;

pub const MAX_EPUB_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MARKUP_BYTES: u64 = 8 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TOTAL_MARKUP_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EXPANDED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_BLOCKS: usize = 250_000;

pub struct Archive {
    zip: ZipArchive<File>,
    remaining: u64,
    remaining_markup: u64,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        ensure!(
            file.metadata()?.len() <= MAX_EPUB_BYTES,
            "The EPUB exceeds 512 MiB."
        );
        let zip = ZipArchive::new(file)?;
        ensure!(
            zip.len() <= 20_000,
            "The EPUB contains more than 20,000 files."
        );
        ensure!(
            zip.decompressed_size()
                .is_none_or(|size| size <= u128::from(MAX_EXPANDED_BYTES)),
            "The expanded EPUB exceeds 512 MiB."
        );
        Ok(Self {
            zip,
            remaining: MAX_EXPANDED_BYTES,
            remaining_markup: MAX_TOTAL_MARKUP_BYTES,
        })
    }

    fn read_entry(&mut self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let entry = self.zip.by_name(path)?;
        let limit = limit.min(self.remaining);
        ensure!(
            entry.size() <= limit,
            "The EPUB entry {path} exceeds the extraction limit."
        );
        let mut bytes = Vec::new();
        entry.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= limit,
            "The EPUB entry {path} exceeds the extraction limit."
        );
        self.remaining -= bytes.len() as u64;
        Ok(bytes)
    }

    fn read_text(&mut self, path: &str) -> Result<String> {
        let bytes = self.read_entry(path, MAX_MARKUP_BYTES.min(self.remaining_markup))?;
        self.remaining_markup -= bytes.len() as u64;
        Ok(String::from_utf8(bytes)?)
    }

    pub fn read_image(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        let Some(entry) = find_zip_entry(&self.zip, path) else {
            return Ok(None);
        };
        self.read_entry(&entry, MAX_IMAGE_BYTES).map(Some)
    }
}

pub struct ExtractedBook {
    pub title: String,
    pub author: String,
    pub cover: Option<ExtractedCover>,
    pub chapters: Vec<ExtractedChapter>,
}

pub struct ExtractedCover {
    pub path: String,
    pub bytes: Vec<u8>,
}

pub struct ExtractedChapter {
    pub title: String,
    pub source_href: String,
    pub blocks: Vec<ExtractedBlock>,
}

pub struct ExtractedBlock {
    pub kind: ExtractedBlockKind,
    pub text: String,
    pub asset_path: Option<String>,
    pub alt: String,
}

#[derive(Clone, Copy)]
pub enum ExtractedBlockKind {
    Paragraph,
    Image,
}

#[derive(Clone)]
struct ManifestItem {
    id: String,
    href: String,
    media_type: String,
    properties: String,
}

pub fn read_epub(zip: &mut Archive, path: &Path) -> Result<ExtractedBook> {
    let container = zip.read_text("META-INF/container.xml")?;
    let container_doc = Document::parse(&container)?;
    let opf_path = container_doc
        .descendants()
        .find(|node| node.tag_name().name() == "rootfile")
        .and_then(|node| node.attribute("full-path"))
        .ok_or_else(|| anyhow!("EPUB container is missing the OPF rootfile."))?
        .to_string();
    let opf = zip.read_text(&opf_path)?;
    let opf_doc = Document::parse(&opf)?;
    let opf_base = zip_dirname(&opf_path);

    let title = metadata_text(&opf_doc, "title")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("Book")
                .to_string()
        });
    let author = metadata_text(&opf_doc, "creator").unwrap_or_default();
    let manifest = read_manifest(&opf_doc);
    let manifest_by_id: HashMap<String, ManifestItem> = manifest
        .iter()
        .cloned()
        .map(|item| (item.id.clone(), item))
        .collect();
    let toc_labels = read_toc_labels(zip, &opf_base, &manifest)?;
    let cover = find_cover(zip, &opf_base, &opf_doc, &manifest, &manifest_by_id)?;

    let mut chapters = Vec::new();
    let mut total_blocks = 0;
    for itemref in opf_doc
        .descendants()
        .filter(|node| node.tag_name().name() == "itemref")
    {
        let Some(idref) = itemref.attribute("idref") else {
            continue;
        };
        let Some(item) = manifest_by_id.get(idref) else {
            continue;
        };
        if !looks_like_html(&item.href, &item.media_type) {
            continue;
        }
        let source_href = normalize_zip_path(&item.href);
        let zip_path = join_zip_path(&opf_base, &item.href);
        ensure!(
            chapters.len() < 10_000,
            "The EPUB contains more than 10,000 chapters."
        );
        let content = zip
            .read_text(&zip_path)
            .with_context(|| format!("Unable to read chapter {}", item.href))?;
        let blocks = parse_chapter_blocks(&content, &zip_dirname(&zip_path))?;
        total_blocks += blocks.len();
        ensure!(
            total_blocks <= MAX_BLOCKS,
            "The EPUB contains more than 250,000 blocks."
        );
        if blocks.is_empty() {
            continue;
        }
        let title = toc_labels
            .get(&source_href)
            .cloned()
            .unwrap_or_else(|| fallback_chapter_title(&source_href, chapters.len()));
        chapters.push(ExtractedChapter {
            title,
            source_href,
            blocks,
        });
    }

    Ok(ExtractedBook {
        title: normalize_text(&title).unwrap_or_else(|| "Book".to_string()),
        author: normalize_text(&author).unwrap_or_default(),
        cover,
        chapters,
    })
}

fn find_zip_entry(zip: &ZipArchive<File>, source_href: &str) -> Option<String> {
    let normalized = normalize_zip_path(source_href);
    if zip.index_for_name(&normalized).is_some() {
        return Some(normalized);
    }
    let suffix = format!("/{normalized}");
    zip.file_names()
        .find(|path| path.ends_with(&suffix))
        .map(ToString::to_string)
}

fn metadata_text(doc: &Document<'_>, name: &str) -> Option<String> {
    doc.descendants()
        .find(|node| node.tag_name().name() == name)
        .and_then(|node| node.text())
        .and_then(normalize_text)
}

fn read_manifest(doc: &Document<'_>) -> Vec<ManifestItem> {
    doc.descendants()
        .filter(|node| node.tag_name().name() == "item")
        .map(|node| ManifestItem {
            id: node.attribute("id").unwrap_or_default().to_string(),
            href: node.attribute("href").unwrap_or_default().to_string(),
            media_type: node.attribute("media-type").unwrap_or_default().to_string(),
            properties: node.attribute("properties").unwrap_or_default().to_string(),
        })
        .filter(|item| !item.id.is_empty() && !item.href.is_empty())
        .collect()
}

fn read_toc_labels(
    zip: &mut Archive,
    opf_base: &str,
    manifest: &[ManifestItem],
) -> Result<HashMap<String, String>> {
    let Some(ncx) = manifest
        .iter()
        .find(|item| item.media_type == "application/x-dtbncx+xml")
    else {
        return Ok(HashMap::new());
    };
    let toc_path = join_zip_path(opf_base, &ncx.href);
    let toc_base = zip_dirname(&toc_path);
    if zip.zip.index_for_name(&toc_path).is_none() {
        return Ok(HashMap::new());
    }
    let content = zip.read_text(&toc_path)?;
    let Ok(doc) = Document::parse(&content) else {
        return Ok(HashMap::new());
    };
    let mut labels = HashMap::new();
    for nav_point in doc
        .descendants()
        .filter(|node| node.tag_name().name() == "navPoint")
    {
        let label = nav_point
            .descendants()
            .find(|node| node.tag_name().name() == "text")
            .and_then(|node| node.text())
            .and_then(normalize_text);
        let src = nav_point
            .descendants()
            .find(|node| node.tag_name().name() == "content")
            .and_then(|node| node.attribute("src"));
        if let (Some(label), Some(src)) = (label, src) {
            let no_fragment = src.split('#').next().unwrap_or(src);
            let absolute = join_zip_path(&toc_base, no_fragment);
            let source_href = strip_base(&absolute, opf_base);
            labels.insert(source_href, label);
        }
    }
    Ok(labels)
}

fn find_cover(
    zip: &mut Archive,
    opf_base: &str,
    doc: &Document<'_>,
    manifest: &[ManifestItem],
    manifest_by_id: &HashMap<String, ManifestItem>,
) -> Result<Option<ExtractedCover>> {
    let metadata_cover_id = doc
        .descendants()
        .find(|node| {
            node.tag_name().name() == "meta"
                && node
                    .attribute("name")
                    .is_some_and(|value| value.eq_ignore_ascii_case("cover"))
        })
        .and_then(|node| node.attribute("content"));
    let candidates = [
        metadata_cover_id.and_then(|id| manifest_by_id.get(id)),
        manifest.iter().find(|item| {
            item.properties
                .split_whitespace()
                .any(|value| value == "cover-image")
        }),
        manifest.iter().find(|item| {
            item.href.to_lowercase().contains("cover") && item.media_type.starts_with("image/")
        }),
        manifest
            .iter()
            .find(|item| item.media_type.starts_with("image/")),
    ];

    for candidate in candidates.into_iter().flatten() {
        let path = join_zip_path(opf_base, &candidate.href);
        if let Some(bytes) = zip.read_image(&path)? {
            return Ok(Some(ExtractedCover { path, bytes }));
        }
    }
    Ok(None)
}

fn parse_chapter_blocks(content: &str, chapter_base: &str) -> Result<Vec<ExtractedBlock>> {
    let document = Html::parse_document(content);
    let mut blocks = Vec::new();
    let mut text = String::new();
    collect_blocks(
        document.root_element(),
        chapter_base,
        &mut blocks,
        &mut text,
        0,
    )?;
    flush_paragraph(&mut blocks, &mut text);
    Ok(blocks)
}

fn collect_blocks(
    element: ElementRef<'_>,
    base: &str,
    blocks: &mut Vec<ExtractedBlock>,
    text: &mut String,
    depth: usize,
) -> Result<()> {
    ensure!(
        depth < 128,
        "The EPUB chapter has too many nested elements."
    );
    for node in element.children() {
        if let Some(value) = node.value().as_text() {
            text.push_str(value);
            continue;
        }
        let Some(child) = ElementRef::wrap(node) else {
            continue;
        };
        match child.value().name() {
            "head" | "script" | "style" | "template" => {}
            "br" => text.push(' '),
            "img" => {
                if let Some(src) = child.attr("src").filter(|src| !src.trim().is_empty()) {
                    flush_paragraph(blocks, text);
                    blocks.push(ExtractedBlock {
                        kind: ExtractedBlockKind::Image,
                        text: String::new(),
                        asset_path: Some(join_zip_path(base, src)),
                        alt: child.attr("alt").unwrap_or_default().trim().to_string(),
                    });
                }
            }
            "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section"
            | "article" | "blockquote" | "figcaption" | "td" | "th" => {
                flush_paragraph(blocks, text);
                collect_blocks(child, base, blocks, text, depth + 1)?;
                flush_paragraph(blocks, text);
            }
            _ => collect_blocks(child, base, blocks, text, depth + 1)?,
        }
    }
    Ok(())
}

fn flush_paragraph(blocks: &mut Vec<ExtractedBlock>, text: &mut String) {
    if let Some(text) = normalize_text(text) {
        blocks.push(ExtractedBlock {
            kind: ExtractedBlockKind::Paragraph,
            text,
            asset_path: None,
            alt: String::new(),
        });
    }
    text.clear();
}

// The first desktop importer stored paragraphs only. Match its selector when
// locating dividers so fixes to the current parser cannot move old positions.
pub fn old_divider_offsets(zip: &mut Archive, source: &str) -> Result<Vec<(i64, String)>> {
    let path = find_zip_entry(&zip.zip, source)
        .ok_or_else(|| anyhow!("Unable to find chapter {source} in EPUB."))?;
    let document = Html::parse_document(&zip.read_text(&path)?);
    let selector = Selector::parse("p, div, li, h1, h2, h3, h4, img").unwrap();
    let mut count = 0;
    let mut images = Vec::new();
    for element in document.select(&selector) {
        if element.value().name() == "img" {
            if let Some(src) = element.attr("src") {
                images.push((count - 1, src.to_string()));
            }
        } else if !(element.value().name() == "div"
            && element.child_elements().any(|child| {
                matches!(child.value().name(), "p" | "li" | "h1" | "h2" | "h3" | "h4")
            }))
            && element.text().any(|text| !text.trim().is_empty())
        {
            count += 1;
        }
    }
    Ok(images)
}

fn looks_like_html(href: &str, media_type: &str) -> bool {
    media_type.contains("html") || href.ends_with(".xhtml") || href.ends_with(".html")
}

fn normalize_text(value: &str) -> Option<String> {
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn fallback_chapter_title(source_href: &str, index: usize) -> String {
    let stem = source_href
        .rsplit('/')
        .next()
        .and_then(|value| value.split('.').next())
        .unwrap_or_default()
        .replace('_', " ")
        .replace('-', " ");
    normalize_text(&stem)
        .map(title_case)
        .unwrap_or_else(|| format!("Chapter {}", index + 1))
}

fn title_case(value: String) -> String {
    value
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn zip_dirname(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(dir, _)| dir.to_string())
        .unwrap_or_default()
}

fn join_zip_path(base: &str, path: &str) -> String {
    if base.is_empty() {
        normalize_zip_path(path)
    } else {
        normalize_zip_path(&format!("{base}/{path}"))
    }
}

fn strip_base(path: &str, base: &str) -> String {
    if base.is_empty() {
        normalize_zip_path(path)
    } else {
        path.strip_prefix(&format!("{base}/"))
            .map(normalize_zip_path)
            .unwrap_or_else(|| normalize_zip_path(path))
    }
}

fn normalize_zip_path(path: &str) -> String {
    let mut parts = Vec::new();
    let normalized = path.replace('\\', "/");
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            value => parts.push(value),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_zip_paths() {
        assert_eq!(
            normalize_zip_path("OPS/Text/../Images/cover.jpg"),
            "OPS/Images/cover.jpg"
        );
        assert_eq!(
            normalize_zip_path("./chapter\\one.xhtml"),
            "chapter/one.xhtml"
        );
    }

    #[test]
    fn parses_readable_paragraph_blocks_without_duplicate_wrapper_divs() {
        let blocks = parse_chapter_blocks(
            r#"
            <html><body>
              <div><p>First paragraph.</p><p>Second paragraph.</p></div>
              <div>Loose paragraph in a div.</div>
            </body></html>
            "#,
            "",
        )
        .unwrap();
        let texts = blocks
            .into_iter()
            .map(|block| block.text)
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            vec![
                "First paragraph.",
                "Second paragraph.",
                "Loose paragraph in a div."
            ]
        );
    }

    #[test]
    fn skips_deep_wrapper_divs_around_chapter_content() {
        let blocks = parse_chapter_blocks(
            r#"
            <html><body>
              <div class="galley"><section><h1>4</h1><p>First paragraph.</p><p>Second paragraph.</p></section></div>
            </body></html>
            "#,
            "",
        ).unwrap();
        let texts = blocks
            .into_iter()
            .map(|block| block.text)
            .collect::<Vec<_>>();
        assert_eq!(texts, vec!["4", "First paragraph.", "Second paragraph."]);
    }

    #[test]
    fn resolves_image_paths_against_the_chapter_directory() {
        let blocks = parse_chapter_blocks(
            r#"<html><body><img src="../Images/plate01.jpg" alt="Plate"></body></html>"#,
            "OPS/Text",
        )
        .unwrap();

        assert_eq!(blocks.len(), 1);
        assert!(matches!(blocks[0].kind, ExtractedBlockKind::Image));
        assert_eq!(
            blocks[0].asset_path.as_deref(),
            Some("OPS/Images/plate01.jpg")
        );
        assert_eq!(blocks[0].alt, "Plate");
    }

    #[test]
    fn keeps_inline_text_and_mixed_blocks_in_source_order_once() {
        let blocks = parse_chapter_blocks(
            r#"<head><title>Hidden</title></head><body>
            <div>Before<img src="x.jpg">After<p>We re<em>ad</em> <b>well</b>!<br>Again.</p></div>
            <ul><li>First<p>Second</p>Third</li></ul>
            <script>hidden</script></body>"#,
            "",
        )
        .unwrap();
        assert_eq!(
            blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(),
            [
                "Before",
                "",
                "After",
                "We read well! Again.",
                "First",
                "Second",
                "Third"
            ]
        );
        assert_eq!(blocks[1].asset_path.as_deref(), Some("x.jpg"));
    }

    #[test]
    fn enforces_cumulative_limits_even_on_repeated_entries() {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("readalong-limit-{}.epub", std::process::id()));
        let mut writer = zip::ZipWriter::new(File::create_new(&path).unwrap());
        writer
            .start_file("chapter", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"hello").unwrap();
        writer.finish().unwrap();
        let mut archive = Archive::open(&path).unwrap();
        assert!(archive.read_entry("chapter", 4).is_err());
        archive.remaining_markup = 9;
        archive.remaining = 10;
        assert_eq!(archive.read_text("chapter").unwrap(), "hello");
        assert!(archive.read_text("chapter").is_err());
        assert_eq!(archive.read_image("chapter").unwrap().unwrap(), b"hello");
        assert!(archive.read_image("chapter").is_err());
        drop(archive);
        std::fs::remove_file(path).unwrap();
    }
}
