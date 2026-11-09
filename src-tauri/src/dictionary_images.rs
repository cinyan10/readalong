use std::time::Duration;

use anyhow::{anyhow, Result};
use reqwest::{Client, Url};
use scraper::Html;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize)]
pub struct DictionaryImage {
    thumbnail_url: String,
    title: String,
    source_url: String,
    creator: String,
    license: String,
    license_url: Option<String>,
}

pub async fn search(query: &str) -> Result<Vec<DictionaryImage>> {
    let query = query.trim();
    if query.is_empty() || query.len() > 160 || query.chars().any(char::is_control) {
        return Err(anyhow!("Invalid image search query."));
    }
    let mut url = Url::parse("https://commons.wikimedia.org/w/api.php")?;
    url.query_pairs_mut().extend_pairs([
        ("action", "query"),
        ("format", "json"),
        ("formatversion", "2"),
        ("generator", "search"),
        ("gsrnamespace", "6"),
        ("gsrsearch", query),
        ("gsrlimit", "12"),
        ("prop", "imageinfo"),
        ("iiprop", "url|mime|mediatype|extmetadata"),
        ("iiurlwidth", "640"),
        ("iiextmetadatafilter", "Artist|LicenseShortName|LicenseUrl"),
    ]);
    let response = Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent("Readalong/0.1 (desktop dictionary image lookup)")
        .build()?
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    parse_images(&response)
}

fn trusted_url(value: &str, host: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then(|| url.to_string())
}

pub fn open_source(url: &str) -> Result<()> {
    let url = [
        "commons.wikimedia.org",
        "creativecommons.org",
        "www.gnu.org",
    ]
    .iter()
    .find_map(|host| trusted_url(url, host))
    .ok_or_else(|| anyhow!("Invalid image attribution URL."))?;
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    if !command.arg(url).status()?.success() {
        return Err(anyhow!("Unable to open image attribution."));
    }
    Ok(())
}

fn plain_text(value: &str) -> String {
    Html::parse_fragment(value)
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_images(payload: &str) -> Result<Vec<DictionaryImage>> {
    let data: Value = serde_json::from_str(payload)?;
    if data.get("error").is_some() {
        return Err(anyhow!("Image search is unavailable."));
    }
    let Some(query) = data.get("query") else {
        if data.get("batchcomplete").is_some() {
            return Ok(Vec::new());
        }
        return Err(anyhow!("Invalid image search response."));
    };
    let mut pages = query
        .get("pages")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("Invalid image search results."))?
        .iter()
        .collect::<Vec<_>>();
    pages.sort_by_key(|page| page["index"].as_u64().unwrap_or(u64::MAX));
    let mut images = Vec::new();
    for page in pages {
        let Some(info) = page["imageinfo"].get(0) else {
            continue;
        };
        if info["mediatype"].as_str() != Some("BITMAP")
            || !matches!(
                info["mime"].as_str(),
                Some("image/jpeg" | "image/png" | "image/webp")
            )
        {
            continue;
        }
        let Some(thumbnail_url) = info["thumburl"].as_str().and_then(|url| {
            trusted_url(url, "upload.wikimedia.org")
                .or_else(|| trusted_url(url, "thumb.wikimedia.org"))
        }) else {
            continue;
        };
        let Some(source_url) = info["descriptionurl"]
            .as_str()
            .and_then(|url| trusted_url(url, "commons.wikimedia.org"))
        else {
            continue;
        };
        let metadata = &info["extmetadata"];
        let creator = plain_text(metadata["Artist"]["value"].as_str().unwrap_or_default());
        let license = plain_text(
            metadata["LicenseShortName"]["value"]
                .as_str()
                .unwrap_or_default(),
        );
        if creator.is_empty() || license.is_empty() {
            continue;
        }
        let license_url = metadata["LicenseUrl"]["value"].as_str().and_then(|value| {
            [
                "creativecommons.org",
                "commons.wikimedia.org",
                "www.gnu.org",
            ]
            .iter()
            .find_map(|host| trusted_url(value, host))
        });
        if images
            .iter()
            .any(|image: &DictionaryImage| image.source_url == source_url)
        {
            continue;
        }
        images.push(DictionaryImage {
            thumbnail_url,
            title: plain_text(page["title"].as_str().unwrap_or("Image"))
                .trim_start_matches("File:")
                .to_owned(),
            source_url,
            creator,
            license,
            license_url,
        });
        if images.len() == 3 {
            break;
        }
    }
    Ok(images)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page() -> Value {
        json!({"index": 1, "title": "File:Apple.jpg", "imageinfo": [{
            "mediatype": "BITMAP", "mime": "image/jpeg",
            "thumburl": "https://upload.wikimedia.org/apple.jpg",
            "descriptionurl": "https://commons.wikimedia.org/wiki/File:Apple.jpg",
            "extmetadata": {
                "Artist": {"value": "<a href='https://example.com'>Jane</a>"},
                "LicenseShortName": {"value": "CC BY-SA 4.0"},
                "LicenseUrl": {"value": "https://creativecommons.org/licenses/by-sa/4.0/"}
            }
        }]})
    }

    fn parse_page(page: Value) -> Vec<DictionaryImage> {
        parse_images(&json!({"query": {"pages": [page]}}).to_string()).unwrap()
    }

    #[test]
    fn parses_images_and_plain_text_attribution() {
        let images = parse_page(page());
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].creator, "Jane");
        assert_eq!(images[0].title, "Apple.jpg");
        assert!(images[0].license_url.is_some());
        let mut fixture = page();
        fixture["imageinfo"][0]["thumburl"] =
            json!("https://thumb.wikimedia.org/wikipedia/commons/thumb/apple.jpg");
        assert_eq!(parse_page(fixture).len(), 1);
    }

    #[test]
    fn rejects_unsafe_urls_missing_attribution_and_unsupported_media() {
        assert!(open_source("javascript:alert(1)").is_err());
        assert!(open_source("https://evil.test/").is_err());
        for (field, value) in [
            ("thumburl", "javascript:alert(1)"),
            (
                "thumburl",
                "https://upload.wikimedia.org.evil.test/apple.jpg",
            ),
            ("descriptionurl", "https://evil.test/image"),
            ("mime", "image/gif"),
            ("mediatype", "VIDEO"),
        ] {
            let mut fixture = page();
            fixture["imageinfo"][0][field] = json!(value);
            assert!(parse_page(fixture).is_empty(), "{field}: {value}");
        }
        let mut fixture = page();
        fixture["imageinfo"][0]["extmetadata"] = json!({});
        assert!(parse_page(fixture).is_empty());
        let mut fixture = page();
        fixture["imageinfo"][0]["extmetadata"]["LicenseUrl"]["value"] =
            json!("javascript:alert(1)");
        assert!(parse_page(fixture)[0].license_url.is_none());
    }

    #[test]
    fn handles_empty_errors_and_malformed_results() {
        assert!(parse_images(r#"{"batchcomplete":true}"#)
            .unwrap()
            .is_empty());
        assert!(parse_images(r#"{"query":{"pages":[]}}"#)
            .unwrap()
            .is_empty());
        for payload in [
            "bad json",
            "{}",
            r#"{"query":{}}"#,
            r#"{"error":{"code":"timeout"}}"#,
        ] {
            assert!(parse_images(payload).is_err());
        }
    }

    #[test]
    fn preserves_relevance_limits_and_deduplicates() {
        let pages = (1..=5)
            .rev()
            .map(|index| {
                let mut fixture = page();
                fixture["index"] = json!(index);
                fixture["imageinfo"][0]["descriptionurl"] = json!(format!(
                    "https://commons.wikimedia.org/wiki/File:{index}.jpg"
                ));
                fixture
            })
            .collect::<Vec<_>>();
        let images = parse_images(&json!({"query":{"pages":pages}}).to_string()).unwrap();
        assert_eq!(images.len(), 3);
        assert!(images[0].source_url.ends_with("1.jpg"));
        assert_eq!(
            parse_images(&json!({"query":{"pages":[page(), page()]}}).to_string())
                .unwrap()
                .len(),
            1
        );
    }
}
