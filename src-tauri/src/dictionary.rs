use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use reqwest::{Client, StatusCode};
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use serde_json::json;

const OXFORD_BASE_URL: &str = "https://www.oxfordlearnersdictionaries.com/definition/english";
const OXFORD_ORIGIN: &str = "https://www.oxfordlearnersdictionaries.com";
const USER_AGENT: &str = "Mozilla/5.0";
const MAX_CANDIDATE_PAGES: usize = 8;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DictionaryDefinition {
    pub entry_id: String,
    pub word_type: String,
    pub number: usize,
    pub definition: String,
    pub examples: Vec<String>,
    pub source_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DictionaryChoice {
    pub entry_id: Option<String>,
    pub definition_number: Option<usize>,
    pub definition: String,
    pub examples: Vec<String>,
    pub ai_explanation: String,
    pub matched: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DictionaryLookup {
    pub image_query: Option<String>,
    pub word: String,
    pub selected_word: String,
    pub word_type: String,
    pub cefr_level: String,
    pub phonetics: Vec<String>,
    pub audio_url: String,
    pub source_url: String,
    pub definitions: Vec<DictionaryDefinition>,
    pub context_definition: DictionaryChoice,
    pub simple_meaning: String,
    pub in_context_meaning: String,
    pub original_meaning: String,
}

impl DictionaryLookup {
    pub fn has_context_meaning(&self) -> bool {
        !self.in_context_meaning.trim().is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OxfordEntry {
    entry_id: String,
    word: String,
    word_type: String,
    cefr_level: String,
    phonetics: Vec<String>,
    audio_url: String,
    definitions: Vec<DictionaryDefinition>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OxfordCachePayload {
    entries: Vec<OxfordEntry>,
    definitions: Vec<DictionaryDefinition>,
}

#[derive(Debug)]
struct FetchedPage {
    html: String,
    source_url: String,
}

#[derive(Debug)]
enum FetchError {
    NotFound,
    Other(anyhow::Error),
}

#[cfg(test)]
pub async fn lookup_word(
    word: String,
    context: String,
    cefr_level: String,
    root_word: String,
) -> Result<DictionaryLookup> {
    lookup_word_with_cached_data(word, context, cefr_level, root_word, None, None, None, || Ok(()))
        .await
        .map(|(lookup, _)| lookup)
}

pub async fn lookup_word_with_cached_data(
    word: String,
    context: String,
    cefr_level: String,
    root_word: String,
    cached_oxford: Option<String>,
    cached_context: Option<String>,
    on_definitions: Option<Box<dyn Fn(DictionaryLookup) + Send + Sync>>,
    check_active: impl Fn() -> Result<()>,
) -> Result<(DictionaryLookup, String)> {
    let selected_word =
        normalize_word(&word).ok_or_else(|| anyhow!("Select one English word to look up."))?;

    if let Some(payload) = cached_context {
        if let Some(mut lookup) = cached_image_aware_lookup(&payload) {
            lookup.selected_word = selected_word;
            return Ok((lookup, cached_oxford.unwrap_or_default()));
        }
    }

    let mut lookup_words = lookup_candidates(&selected_word, &root_word);
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .http1_only()
        .build()
        .context("Unable to create dictionary HTTP client")?;

    let mut last_error = None;
    let (mut entries, mut definitions) = if let Some(payload) = cached_oxford.as_deref() {
        match serde_json::from_str::<OxfordCachePayload>(payload) {
            Ok(payload) if !payload.entries.is_empty() && !payload.definitions.is_empty() => {
                (payload.entries, payload.definitions)
            }
            _ => (Vec::new(), Vec::new()),
        }
    } else {
        (Vec::new(), Vec::new())
    };
    let mut candidate_index = 0;
    while definitions.is_empty() && candidate_index < lookup_words.len() {
        let candidate = lookup_words[candidate_index].clone();
        candidate_index += 1;
        match fetch_first_page(&client, &candidate).await {
            Ok(page) => {
                let mut urls = candidate_urls(&page.html, &page.source_url, &candidate);
                if urls.is_empty() {
                    urls.push(page.source_url.clone());
                }

                let mut candidate_entries = Vec::new();
                for (index, url) in urls.into_iter().take(MAX_CANDIDATE_PAGES).enumerate() {
                    let page = if index == 0 && url == page.source_url {
                        FetchedPage {
                            html: page.html.clone(),
                            source_url: page.source_url.clone(),
                        }
                    } else {
                        match fetch_page(&client, &url).await {
                            Ok(page) => page,
                            Err(FetchError::NotFound) => continue,
                            Err(FetchError::Other(error)) => return Err(error),
                        }
                    };
                    candidate_entries.push(parse_oxford_entry(
                        &page.html,
                        &page.source_url,
                        &candidate,
                    ));
                }

                let candidate_definitions = candidate_entries
                    .iter()
                    .flat_map(|entry| entry.definitions.clone())
                    .collect::<Vec<_>>();
                if candidate_definitions.is_empty() {
                    last_error = Some(anyhow!("No Oxford definitions found for {candidate}."));
                    // Oxford's inflection pages explicitly link irregular forms to
                    // their headword (for example, "past participle of sting").
                    // Use that authoritative relation when suffix heuristics cannot.
                    for lemma in inflection_candidates(&page.html, &selected_word) {
                        if !lookup_words.iter().any(|word| word == &lemma) {
                            lookup_words.push(lemma);
                        }
                    }
                    continue;
                }

                entries = candidate_entries;
                definitions = candidate_definitions;
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    if definitions.is_empty() {
        return Err(
            last_error.unwrap_or_else(|| anyhow!("Oxford lookup failed for {selected_word}."))
        );
    }

    // A background job may have been cancelled while Oxford was responding.
    check_active()?;
    let explain_immediately = on_definitions.is_none();
    let mut choice = choose_definition(&client, &selected_word, &context, &definitions, explain_immediately).await;
    if choice.matched == Some(false) {
        let additional_entries = fetch_additional_entries(&client, &entries).await;
        if !additional_entries.is_empty() {
            definitions.extend(
                additional_entries
                    .iter()
                    .flat_map(|entry| entry.definitions.clone()),
            );
            entries.extend(additional_entries);
            check_active()?;
            choice = choose_definition(&client, &selected_word, &context, &definitions, explain_immediately).await;
        }
    }
    if let Some(on_definitions) = &on_definitions {
        let selected_definitions = selected_definitions(&choice, &definitions);
        if choice.matched == Some(true) {
            on_definitions(build_lookup(
                &selected_word, &cefr_level, &entries, &definitions, choice.clone(),
            ));
        }
        if choice.matched.is_some() {
            check_active()?;
            let explanation = choose_definition(&client, &selected_word, &context, &selected_definitions, true).await;
            if explanation.matched.is_some() {
                choice = explanation;
            }
        }
    }
    let lookup = build_lookup(&selected_word, &cefr_level, &entries, &definitions, choice);
    let cache_payload = serde_json::to_string(&OxfordCachePayload {
        entries,
        definitions,
    })?;
    Ok((lookup, cache_payload))
}

fn build_lookup(
    selected_word: &str,
    cefr_level: &str,
    entries: &[OxfordEntry],
    definitions: &[DictionaryDefinition],
    choice: AiDefinitionChoice,
) -> DictionaryLookup {
    let confirmed = choice
        .entry_id
        .as_ref()
        .filter(|_| choice.matched == Some(true))
        .and_then(|entry_id| {
            choice.definition_number.and_then(|number| {
                definitions.iter().find(|definition| {
                    definition.entry_id == *entry_id && definition.number == number
                })
            })
        });
    // Keep pronunciation and headword metadata even when no sense was selected.
    let selected_definition = confirmed.unwrap_or(&definitions[0]);
    let selected_entry = entries
        .iter()
        .find(|entry| entry.entry_id == selected_definition.entry_id)
        .or_else(|| entries.first())
        .expect("entries exist when definitions exist");

    let simple_meaning = choice
        .simple_meaning
        .clone()
        .or_else(|| confirmed.map(|sense| sense.definition.clone()))
        .unwrap_or_default();
    let in_context_meaning = choice.in_context_meaning.clone().unwrap_or_default();
    let original_meaning = choice.original_meaning.clone().unwrap_or_default();
    let image_query = choice.image_query_for(selected_definition);
    let dictionary_choice = choice.into_dictionary_choice(confirmed);

    DictionaryLookup {
        image_query,
        word: selected_entry.word.clone(),
        selected_word: selected_word.to_owned(),
        word_type: confirmed.map(|sense| sense.word_type.clone()).unwrap_or_default(),
        cefr_level: if selected_entry.cefr_level.is_empty() {
            cefr_level.to_owned()
        } else {
            selected_entry.cefr_level.clone()
        },
        phonetics: selected_entry.phonetics.clone(),
        audio_url: selected_entry.audio_url.clone(),
        source_url: selected_definition.source_url.clone(),
        definitions: definitions.to_vec(),
        context_definition: dictionary_choice,
        simple_meaning,
        in_context_meaning,
        original_meaning,
    }
}

pub(crate) fn cached_image_aware_lookup(payload: &str) -> Option<DictionaryLookup> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    value.get("image_query")?;
    serde_json::from_value::<DictionaryLookup>(value)
        .ok()
        .filter(DictionaryLookup::has_context_meaning)
}

pub fn normalize_cache_lemma(word: &str, root_word: &str) -> String {
    normalize_word(root_word)
        .or_else(|| normalize_word(word))
        .unwrap_or_default()
}

pub fn cache_lemma_candidates(word: &str, root_word: &str) -> Vec<String> {
    normalize_word(word)
        .map(|selected| lookup_candidates(&selected, root_word))
        .unwrap_or_default()
}

pub fn context_cache_key(context: &str) -> String {
    context
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

async fn fetch_first_page(client: &Client, word: &str) -> Result<FetchedPage> {
    let direct_url = format!(
        "{OXFORD_BASE_URL}/{}?q={}",
        encode_component(word),
        encode_component(word)
    );
    match fetch_page(client, &direct_url).await {
        Ok(page) => Ok(page),
        Err(FetchError::NotFound) | Err(FetchError::Other(_)) => {
            let search_url = format!(
                "{OXFORD_ORIGIN}/search/english/direct/?q={}",
                encode_component(word)
            );
            match fetch_page(client, &search_url).await {
                Ok(page) => Ok(page),
                Err(FetchError::NotFound) => Err(anyhow!("Oxford lookup failed.")),
                Err(FetchError::Other(error)) => Err(error),
            }
        }
    }
}

async fn fetch_page(client: &Client, url: &str) -> std::result::Result<FetchedPage, FetchError> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .send()
        .await
        .map_err(|error| FetchError::Other(anyhow!("Oxford lookup failed: {error}")))?;
    if response.status() == StatusCode::NOT_FOUND {
        return Err(FetchError::NotFound);
    }
    if !response.status().is_success() {
        return Err(FetchError::Other(anyhow!(
            "Oxford lookup failed with status {}.",
            response.status()
        )));
    }
    let source_url = response.url().to_string();
    let html = response
        .text()
        .await
        .map_err(|error| FetchError::Other(anyhow!("Unable to read Oxford response: {error}")))?;
    Ok(FetchedPage { html, source_url })
}

fn parse_oxford_entry(html: &str, source_url: &str, fallback_word: &str) -> OxfordEntry {
    let document = Html::parse_document(html);
    let word = first_text(&document, "h1").unwrap_or_else(|| fallback_word.to_string());
    let word_type = first_text(&document, ".pos").unwrap_or_default();
    let cefr_level = extract_cefr_level(&document);
    let phonetics = all_unique_text(&document, ".phon");
    let audio_urls = audio_urls(&document);
    let audio_url = preferred_audio_url(&audio_urls, fallback_word);
    let entry_id = entry_id_from_url(source_url).unwrap_or_else(|| fallback_word.to_string());
    let definitions = parse_definitions(&document, &entry_id, &word_type, source_url);

    OxfordEntry {
        entry_id,
        word,
        word_type,
        cefr_level,
        phonetics,
        audio_url,
        definitions,
    }
}

fn parse_definitions(
    document: &Html,
    entry_id: &str,
    word_type: &str,
    source_url: &str,
) -> Vec<DictionaryDefinition> {
    let sense_selector = Selector::parse(".sense").expect("valid selector");
    let definition_selector = Selector::parse(".def").expect("valid selector");
    let example_selector = Selector::parse(".x").expect("valid selector");
    let mut definitions = Vec::new();
    let mut seen = HashSet::new();

    for sense in document.select(&sense_selector) {
        let Some(definition_node) = sense.select(&definition_selector).next() else {
            continue;
        };
        let definition = clean_text(&definition_node.text().collect::<Vec<_>>().join(" "));
        if definition.is_empty() || !seen.insert(definition.clone()) {
            continue;
        }
        let examples = sense
            .select(&example_selector)
            .map(|node| clean_text(&node.text().collect::<Vec<_>>().join(" ")))
            .filter(|text| !text.is_empty())
            .take(4)
            .collect::<Vec<_>>();
        definitions.push(DictionaryDefinition {
            entry_id: entry_id.to_string(),
            word_type: word_type.to_string(),
            number: definitions.len() + 1,
            definition,
            examples,
            source_url: source_url.to_string(),
        });
    }

    if definitions.is_empty() {
        for definition_node in document.select(&definition_selector) {
            let definition = clean_text(&definition_node.text().collect::<Vec<_>>().join(" "));
            if definition.is_empty() || !seen.insert(definition.clone()) {
                continue;
            }
            definitions.push(DictionaryDefinition {
                entry_id: entry_id.to_string(),
                word_type: word_type.to_string(),
                number: definitions.len() + 1,
                definition,
                examples: Vec::new(),
                source_url: source_url.to_string(),
            });
        }
    }

    definitions
}

#[derive(Clone, Debug, Default, Deserialize)]
struct AiDefinitionChoice {
    image_query: Option<String>,
    entry_id: Option<String>,
    definition_number: Option<usize>,
    simple_meaning: Option<String>,
    in_context_meaning: Option<String>,
    original_meaning: Option<String>,
    explanation: Option<String>,
    matched: Option<bool>,
}

impl AiDefinitionChoice {
    fn image_query_for(&self, definition: &DictionaryDefinition) -> Option<String> {
        if self.matched != Some(true)
            || definition.word_type != "noun"
            || self.entry_id.as_deref() != Some(definition.entry_id.as_str())
            || self.definition_number != Some(definition.number)
        {
            return None;
        }
        self.image_query.as_deref().map(str::trim)
            .filter(|query| !query.is_empty() && query.len() <= 160 && !query.chars().any(char::is_control))
            .map(str::to_owned)
    }

    fn into_dictionary_choice(self, selected: Option<&DictionaryDefinition>) -> DictionaryChoice {
        DictionaryChoice {
            entry_id: selected.map(|sense| sense.entry_id.clone()),
            definition_number: selected.map(|sense| sense.number),
            definition: selected.map(|sense| sense.definition.clone())
                .or(self.in_context_meaning).unwrap_or_default(),
            examples: selected.map(|sense| sense.examples.clone()).unwrap_or_default(),
            ai_explanation: self.explanation.unwrap_or_default(),
            matched: selected.is_some(),
        }
    }
}

async fn choose_definition(
    client: &Client,
    word: &str,
    context: &str,
    definitions: &[DictionaryDefinition],
    explain: bool,
) -> AiDefinitionChoice {
    let Some(api_key) = env_value("DEEPSEEK_API_KEY") else {
        return AiDefinitionChoice::default();
    };
    let model = env_value("DEEPSEEK_MODEL").unwrap_or_else(|| "deepseek-v4-flash".to_string());
    let candidates = definitions
        .iter()
        .map(|definition| {
            json!({
                "entry_id": definition.entry_id,
                "part_of_speech": definition.word_type,
                "definition_number": definition.number,
                "definition": definition.definition,
                "examples": definition.examples,
                "source_url": definition.source_url,
            })
        })
        .collect::<Vec<_>>();
    let payload = json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": if !explain {
                    concat!(
                        "Choose the Oxford definition that matches the selected word in context. ",
                        "Candidates may include separate noun and verb entries. ",
                        "Return only compact JSON with entry_id, definition_number, matched. ",
                        "Do not explain the choice or generate any other fields. ",
                        "Use matched false and null IDs only when no candidate covers the contextual meaning."
                    )
                } else { concat!(
                    "Explain the Oxford definition that matches the selected word in context. ",
                    "Candidates may include separate noun and verb Oxford entries for the same spelling. ",
                    "Return compact JSON only with: entry_id, definition_number, simple_meaning, ",
                    "in_context_meaning, original_meaning, explanation, matched, image_query. ",
                    "image_query must be null unless the contextual meaning is a concrete noun referring to something physically perceptible, such as an object, animal, person, substance, or place, and matched is true. ",
                    "For a concrete noun, use a short English image-search phrase identifying that specific sense (for example river bank, not financial bank). ",
                    "Use null for abstract nouns, figurative uses, non-nouns, and any uncertainty. Do not include the sentence or personal details in image_query. ",
                    "simple_meaning should be plain English. in_context_meaning should explain the word as used here. ",
                    "original_meaning should explain the word's literal meaning in clear plain English when it helps understanding; otherwise use an empty string. ",
                    "Use matched false only when no Oxford definition covers the contextual meaning."
                ) }
            },
            {
                "role": "user",
                "content": json!({
                    "word": word,
                    "context": context,
                    "candidates": candidates,
                }).to_string()
            }
        ],
        "stream": false,
    });

    let response = client
        .post("https://api.deepseek.com/chat/completions")
        .bearer_auth(api_key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload.to_string())
        .send()
        .await;
    let Ok(response) = response.and_then(reqwest::Response::error_for_status) else {
        return AiDefinitionChoice::default();
    };
    let Ok(body) = response.text().await else {
        return AiDefinitionChoice::default();
    };
    let Ok(data) = serde_json::from_str::<serde_json::Value>(&body) else {
        return AiDefinitionChoice::default();
    };
    let Some(content) = data
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(|content| content.as_str())
    else {
        return AiDefinitionChoice::default();
    };
    parse_definition_choice(content, definitions, explain)
}

fn parse_definition_choice(
    content: &str,
    definitions: &[DictionaryDefinition],
    explain: bool,
) -> AiDefinitionChoice {
    let Ok(parsed) = serde_json::from_str::<AiDefinitionChoice>(&extract_json(content)) else {
        return AiDefinitionChoice::default();
    };
    if explain && parsed.in_context_meaning.as_deref().unwrap_or_default().trim().is_empty() {
        return AiDefinitionChoice::default();
    }
    match parsed.matched {
        Some(true) if definitions.iter().any(|sense| {
            parsed.entry_id.as_deref() == Some(&sense.entry_id)
                && parsed.definition_number == Some(sense.number)
        }) => parsed,
        Some(false) if parsed.entry_id.is_none() && parsed.definition_number.is_none() => parsed,
        _ => AiDefinitionChoice::default(),
    }
}

fn selected_definitions(choice: &AiDefinitionChoice, definitions: &[DictionaryDefinition]) -> Vec<DictionaryDefinition> {
    if choice.matched == Some(true) {
        let selected = definitions.iter().filter(|definition| {
            choice.entry_id.as_deref() == Some(definition.entry_id.as_str())
                && choice.definition_number == Some(definition.number)
        }).cloned().collect::<Vec<_>>();
        if !selected.is_empty() {
            return selected;
        }
    }
    definitions.to_vec()
}

fn candidate_urls(html: &str, source_url: &str, word: &str) -> Vec<String> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("a").expect("valid selector");
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    push_candidate_url(&mut urls, &mut seen, source_url);

    for link in document.select(&selector) {
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let Some(url) = absolute_oxford_definition_url(href) else {
            continue;
        };
        let Some(entry_id) = entry_id_from_url(&url) else {
            continue;
        };
        if is_same_headword_entry(&entry_id, word) {
            push_candidate_url(&mut urls, &mut seen, &url);
        }
    }

    urls
}

async fn fetch_additional_entries(client: &Client, entries: &[OxfordEntry]) -> Vec<OxfordEntry> {
    let Some(first_entry) = entries.first() else {
        return Vec::new();
    };
    let headword = entry_base_id(&first_entry.entry_id);
    if headword.is_empty() {
        return Vec::new();
    }

    let mut seen_ids = entries
        .iter()
        .map(|entry| entry.entry_id.clone())
        .collect::<HashSet<_>>();
    let mut additional_entries = Vec::new();

    for url in numbered_entry_urls(headword, entries) {
        let page = match fetch_page(client, &url).await {
            Ok(page) => page,
            Err(FetchError::NotFound) | Err(FetchError::Other(_)) => break,
        };
        let entry = parse_oxford_entry(&page.html, &page.source_url, &first_entry.word);
        if seen_ids.contains(&entry.entry_id)
            || !is_same_headword_entry(&entry.entry_id, headword)
            || entry.definitions.is_empty()
        {
            break;
        }
        seen_ids.insert(entry.entry_id.clone());
        additional_entries.push(entry);
    }

    additional_entries
}

fn numbered_entry_urls(headword: &str, entries: &[OxfordEntry]) -> Vec<String> {
    let next_number = entries
        .iter()
        .filter_map(|entry| entry_number(&entry.entry_id, headword))
        .max()
        .unwrap_or(1)
        + 1;

    let encoded_headword = encode_component(headword);
    (next_number..=MAX_CANDIDATE_PAGES)
        .map(|number| format!("{OXFORD_BASE_URL}/{encoded_headword}_{number}?q={encoded_headword}"))
        .collect()
}

fn entry_base_id(entry_id: &str) -> &str {
    let Some((base, suffix)) = entry_id.rsplit_once('_') else {
        return entry_id;
    };
    if !base.is_empty() && suffix.chars().all(|character| character.is_ascii_digit()) {
        base
    } else {
        entry_id
    }
}

fn entry_number(entry_id: &str, headword: &str) -> Option<usize> {
    entry_id
        .strip_prefix(&format!("{headword}_"))?
        .parse::<usize>()
        .ok()
}

fn push_candidate_url(urls: &mut Vec<String>, seen: &mut HashSet<String>, url: &str) {
    let canonical = url.split('#').next().unwrap_or(url).to_string();
    if seen.insert(canonical.clone()) {
        urls.push(canonical);
    }
}

fn absolute_oxford_definition_url(href: &str) -> Option<String> {
    let stripped = href.split('#').next().unwrap_or(href);
    if stripped.starts_with("https://www.oxfordlearnersdictionaries.com/definition/english/") {
        Some(stripped.to_string())
    } else if stripped.starts_with("/definition/english/") {
        Some(format!("{OXFORD_ORIGIN}{stripped}"))
    } else {
        None
    }
}

fn entry_id_from_url(url: &str) -> Option<String> {
    let path = url.split('?').next().unwrap_or(url);
    let marker = "/definition/english/";
    let start = path.find(marker)? + marker.len();
    let id = path[start..].split('/').next()?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

fn is_same_headword_entry(entry_id: &str, word: &str) -> bool {
    if entry_id == word {
        return true;
    }
    let Some(suffix) = entry_id.strip_prefix(&format!("{word}_")) else {
        return false;
    };
    !suffix.is_empty() && suffix.chars().all(|character| character.is_ascii_digit())
}

fn first_text(document: &Html, selector: &str) -> Option<String> {
    let selector = Selector::parse(selector).ok()?;
    document
        .select(&selector)
        .map(|node| clean_text(&node.text().collect::<Vec<_>>().join(" ")))
        .find(|text| !text.is_empty())
}

fn all_unique_text(document: &Html, selector: &str) -> Vec<String> {
    let Ok(selector) = Selector::parse(selector) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    document
        .select(&selector)
        .map(|node| clean_text(&node.text().collect::<Vec<_>>().join(" ")))
        .filter(|text| !text.is_empty() && seen.insert(text.clone()))
        .collect()
}

fn extract_cefr_level(document: &Html) -> String {
    let selector = Selector::parse(".belong-to, .symbols").expect("valid selector");
    for node in document.select(&selector) {
        let text = clean_text(&node.text().collect::<Vec<_>>().join(" ")).to_uppercase();
        for level in ["A1", "A2", "B1", "B2", "C1", "C2"] {
            if text
                .split(|character: char| !character.is_ascii_alphanumeric())
                .any(|part| part == level)
            {
                return level.to_string();
            }
        }
    }
    String::new()
}

fn audio_urls(document: &Html) -> Vec<String> {
    let selector = Selector::parse("*").expect("valid selector");
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    for node in document.select(&selector) {
        for attr in ["data-src-mp3", "src"] {
            let Some(url) = node.value().attr(attr) else {
                continue;
            };
            if url.ends_with(".mp3") && seen.insert(url.to_string()) {
                urls.push(url.to_string());
            }
        }
    }
    urls
}

fn preferred_audio_url(urls: &[String], word: &str) -> String {
    let word = word.to_lowercase();
    urls.iter()
        .find(|url| url.to_lowercase().contains(&format!("/{word}__gb_")))
        .or_else(|| {
            urls.iter()
                .find(|url| url.to_lowercase().contains(&format!("/{word}__")))
        })
        .or_else(|| urls.iter().find(|url| url.to_lowercase().contains("_gb_")))
        .or_else(|| urls.first())
        .cloned()
        .unwrap_or_default()
}

fn lookup_candidates(selected_word: &str, root_word: &str) -> Vec<String> {
    let mut stems = Vec::new();
    let mut candidates = vec![selected_word.to_string()];
    if let Some(root) = normalize_word(root_word) {
        if root != selected_word {
            stems.push(root);
        }
    }
    if selected_word.len() > 4 && selected_word.ends_with("ies") {
        stems.push(format!("{}y", &selected_word[..selected_word.len() - 3]));
    }
    if selected_word.len() > 4 && selected_word.ends_with("es") {
        stems.push(selected_word[..selected_word.len() - 2].to_string());
    }
    if selected_word.len() > 3 && selected_word.ends_with('s') && !selected_word.ends_with("ss") {
        stems.push(selected_word[..selected_word.len() - 1].to_string());
    }
    if selected_word.len() > 5 && selected_word.ends_with("ied") {
        stems.push(format!("{}y", &selected_word[..selected_word.len() - 3]));
    }
    if selected_word.len() > 4 && selected_word.ends_with("ed") {
        let stem = &selected_word[..selected_word.len() - 2];
        stems.push(stem.to_string());
        stems.push(format!("{stem}e"));
    }
    if selected_word.len() > 5 && selected_word.ends_with("ing") {
        let stem = &selected_word[..selected_word.len() - 3];
        if stem.ends_with("at") {
            stems.push(format!("{stem}e"));
        }
        if stem.len() > 2 {
            let mut chars = stem.chars().rev();
            if chars.next() == chars.next() {
                stems.push(stem[..stem.len() - 1].to_string());
            }
        }
        stems.push(stem.to_string());
        if !stem.ends_with("at") {
            stems.push(format!("{stem}e"));
        }
    }
    candidates.extend(stems);
    unique(candidates)
}

fn inflection_candidates(html: &str, selected_word: &str) -> Vec<String> {
    let document = Html::parse_document(html);
    let node_selector = Selector::parse("p, span, li").expect("valid selector");
    let anchor_selector = Selector::parse("a[href]").expect("valid selector");
    let selected_word = selected_word.to_ascii_lowercase();
    let mut candidates = Vec::new();

    for node in document.select(&node_selector) {
        let text = clean_text(&node.text().collect::<Vec<_>>().join(" ")).to_ascii_lowercase();
        if !(text.contains("past tense") || text.contains("past participle"))
            || !text.contains(" of ")
        {
            continue;
        }
        for anchor in node.select(&anchor_selector) {
            let lemma = clean_text(&anchor.text().collect::<Vec<_>>().join(" "));
            let Some(lemma) = normalize_word(&lemma) else {
                continue;
            };
            if lemma == selected_word {
                continue;
            }
            let Some(href) = anchor.value().attr("href") else {
                continue;
            };
            if href.contains("/definition/english/") {
                candidates.push(lemma);
            }
        }
    }
    unique(candidates)
}

fn normalize_word(word: &str) -> Option<String> {
    let mut best = String::new();
    let mut current = String::new();
    for character in word.trim().chars() {
        if character.is_ascii_alphabetic()
            || ((!current.is_empty()) && (character == '\'' || character == '-'))
        {
            current.push(character.to_ascii_lowercase());
        } else {
            if current
                .chars()
                .any(|character| character.is_ascii_alphabetic())
                && current.len() > best.len()
            {
                best = trim_word_joiners(&current).to_string();
            }
            current.clear();
        }
    }
    if current
        .chars()
        .any(|character| character.is_ascii_alphabetic())
        && current.len() > best.len()
    {
        best = trim_word_joiners(&current).to_string();
    }
    if best.is_empty() {
        None
    } else {
        Some(best)
    }
}

fn trim_word_joiners(word: &str) -> &str {
    word.trim_matches(|character| character == '\'' || character == '-')
}

fn clean_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn encode_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        let character = byte as char;
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
            encoded.push(character);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn extract_json(text: &str) -> String {
    let Some(start) = text.find('{') else {
        return text.to_string();
    };
    let Some(end) = text.rfind('}') else {
        return text.to_string();
    };
    if end < start {
        text.to_string()
    } else {
        text[start..=end].to_string()
    }
}

fn env_value(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| dotenv_value(key))
}

fn dotenv_value(key: &str) -> Option<String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dotenv_path = manifest_dir.parent()?.join(".env");
    let contents = fs::read_to_string(dotenv_path).ok()?;
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((line_key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if line_key.trim() == key {
            return Some(trim_env_value(value));
        }
    }
    None
}

fn trim_env_value(value: &str) -> String {
    value
        .trim()
        .trim_matches(|character| character == '"' || character == '\'')
        .to_string()
}

fn unique(values: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|value| !value.is_empty() && seen.insert(value.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_definition_is_readable_before_its_explanation() {
        let entry = parse_oxford_entry(HTML, "https://example.com/answer_1", "answer");
        let definitions = entry.definitions.clone();
        let entries = vec![entry];
        let selection = AiDefinitionChoice {
            entry_id: Some(definitions[0].entry_id.clone()),
            definition_number: Some(definitions[0].number),
            matched: Some(true),
            ..Default::default()
        };
        let partial = build_lookup("answers", "A1", &entries, &definitions, selection);
        assert!(partial.context_definition.matched);
        assert!(!partial.has_context_meaning());
        assert_eq!(partial.selected_word, "answers");
        assert_eq!(partial.definitions.len(), definitions.len());
        assert!(!partial.definitions.is_empty());
        assert!(!partial.phonetics.is_empty());
        assert!(partial.in_context_meaning.is_empty());
        assert!(partial.context_definition.ai_explanation.is_empty());
        assert!(partial.image_query.is_none());

        let choice: AiDefinitionChoice = serde_json::from_value(json!({
            "entry_id": definitions[0].entry_id, "definition_number": definitions[0].number,
            "matched": true, "in_context_meaning": "Her reply to the question.",
            "explanation": "This is a reply.", "image_query": null
        })).unwrap();
        let enriched = build_lookup("answers", "A1", &entries, &definitions, choice);
        assert_eq!(enriched.in_context_meaning, "Her reply to the question.");
        assert_eq!(enriched.context_definition.ai_explanation, "This is a reply.");
        assert_eq!(enriched.definitions.len(), partial.definitions.len());
    }

    #[test]
    fn explanation_receives_only_the_selected_sense() {
        let entry = parse_oxford_entry(HTML, "https://example.com/answer_1", "answer");
        let mut definitions = entry.definitions;
        let mut second = definitions[0].clone();
        second.number = 3;
        second.definition = "a language".into();
        definitions.push(second);
        let choice: AiDefinitionChoice = serde_json::from_value(json!({
            "entry_id": definitions[0].entry_id, "definition_number": 3, "matched": true
        })).unwrap();
        let selected = selected_definitions(&choice, &definitions);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].definition, "a language");
        let failed_explanation = parse_definition_choice("{}", &selected, true);
        assert!(failed_explanation.matched.is_none());
    }

    #[test]
    fn unavailable_or_invalid_context_does_not_select_or_cache_the_first_sense() {
        let entry = parse_oxford_entry(HTML, "https://example.com/answer_1", "answer");
        let definitions = entry.definitions.clone();
        let entries = vec![entry];
        for response in ["", "not JSON", "{}", r#"{"matched":true,"entry_id":"unknown","definition_number":1,"in_context_meaning":"wrong"}"#] {
            let choice = parse_definition_choice(response, &definitions, true);
            let mut lookup = build_lookup("answers", "A1", &entries, &definitions, choice);
            assert!(!lookup.context_definition.matched);
            assert!(lookup.context_definition.definition_number.is_none());
            assert!(lookup.context_definition.definition.is_empty());
            assert!(lookup.context_definition.examples.is_empty());
            assert!(lookup.simple_meaning.is_empty());
            assert!(!lookup.definitions.is_empty());
            assert!(!lookup.has_context_meaning());

            // Previous releases persisted the first sense on a service failure.
            lookup.context_definition.matched = true;
            lookup.context_definition.definition_number = Some(definitions[0].number);
            lookup.context_definition.definition = definitions[0].definition.clone();
            lookup.simple_meaning = definitions[0].definition.clone();
            assert!(cached_image_aware_lookup(&serde_json::to_string(&lookup).unwrap()).is_none());
        }
        let unmatched = parse_definition_choice(
            r#"{"matched":false,"in_context_meaning":"An idiomatic use."}"#, &definitions, true,
        );
        let lookup = build_lookup("answers", "A1", &entries, &definitions, unmatched);
        assert!(lookup.has_context_meaning());
        assert!(!lookup.context_definition.matched);
        assert!(lookup.context_definition.examples.is_empty());
    }

    #[test]
    fn cancelled_lookup_stops_before_sending_context() {
        let entry = parse_oxford_entry(HTML, "https://example.com/answer_1", "answer");
        let cache = serde_json::to_string(&OxfordCachePayload {
            definitions: entry.definitions.clone(), entries: vec![entry],
        }).unwrap();
        let result = tauri::async_runtime::block_on(lookup_word_with_cached_data(
            "answer".into(), "She gave an answer.".into(), "A1".into(), "answer".into(),
            Some(cache), None, None, || Err(anyhow!("cancelled")),
        ));
        assert_eq!(result.unwrap_err().to_string(), "cancelled");
    }

    #[test]
    #[ignore = "hits DeepSeek and requires DEEPSEEK_API_KEY"]
    fn live_lookup_sends_definitions_before_ai() {
        assert!(env_value("DEEPSEEK_API_KEY").is_some());
        let definition = DictionaryDefinition {
            entry_id: "tongue_1".into(), word_type: "noun".into(), number: 1,
            definition: "the soft part in the mouth used for tasting, swallowing and speaking".into(),
            examples: vec![], source_url: String::new(),
        };
        let mut language = definition.clone();
        language.number = 3;
        language.definition = "a language".into();
        let entry = OxfordEntry {
            entry_id: "tongue_1".into(), word: "tongue".into(), word_type: "noun".into(),
            cefr_level: "B1".into(), phonetics: vec![], audio_url: String::new(),
            definitions: vec![definition, language],
        };
        let cache = serde_json::to_string(&OxfordCachePayload {
            definitions: entry.definitions.clone(), entries: vec![entry],
        }).unwrap();
        let received = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let callback_received = received.clone();
        let (result, _) = tauri::async_runtime::block_on(lookup_word_with_cached_data(
            "tongue".into(), "She spoke in her native tongue.".into(), "B1".into(), "tongue".into(),
            Some(cache), None, Some(Box::new(move |partial| {
                assert!(!partial.definitions.is_empty());
                assert_eq!(partial.context_definition.definition_number, Some(3));
                assert_eq!(partial.context_definition.definition, "a language");
                assert!(partial.in_context_meaning.is_empty());
                assert!(partial.image_query.is_none());
                callback_received.store(true, std::sync::atomic::Ordering::SeqCst);
            })),
            || Ok(()),
        )).unwrap();
        assert!(received.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(result.context_definition.definition_number, Some(3));
        assert!(!result.in_context_meaning.is_empty());
    }

    #[test]
    fn image_queries_require_an_explicit_matched_concrete_noun() {
        let mut definition = DictionaryDefinition {
            entry_id: "bank_1".into(), word_type: "noun".into(), number: 1,
            definition: "the side of a river".into(), examples: vec![], source_url: String::new(),
        };
        let mut choice: AiDefinitionChoice = serde_json::from_value(json!({
            "entry_id": "bank_1", "definition_number": 1, "matched": true,
            "image_query": " river bank "
        })).unwrap();
        assert_eq!(choice.image_query_for(&definition).as_deref(), Some("river bank"));
        for query in [None, Some(""), Some("\n"), Some("river\nbank")] {
            choice.image_query = query.map(str::to_owned);
            assert!(choice.image_query_for(&definition).is_none());
        }
        choice.image_query = Some("river bank".into());
        definition.word_type = "verb".into();
        assert!(choice.image_query_for(&definition).is_none());
        definition.word_type = "noun".into();
        choice.matched = Some(false);
        assert!(choice.image_query_for(&definition).is_none());
        choice.matched = None;
        assert!(choice.image_query_for(&definition).is_none());
        choice.matched = Some(true);
        choice.entry_id = Some("bank_2".into());
        assert!(choice.image_query_for(&definition).is_none());
        assert!(AiDefinitionChoice::default().image_query.is_none());

        for word in ["freedom", "figurative apple", "uncertain noun"] {
            let choice: AiDefinitionChoice = serde_json::from_value(json!({
                "entry_id": word, "definition_number": 1, "matched": true, "image_query": null
            })).unwrap();
            assert!(choice.image_query.is_none());
        }
        let old_response: AiDefinitionChoice = serde_json::from_str(r#"{"matched":true}"#).unwrap();
        assert!(old_response.image_query.is_none());
    }

    #[test]
    fn old_lookup_cache_is_readable_but_requires_image_classification() {
        let mut payload = json!({
            "word": "apple", "selected_word": "apples", "word_type": "noun", "cefr_level": "A1",
            "phonetics": [], "audio_url": "", "source_url": "", "definitions": [],
            "context_definition": {"entry_id": null, "definition_number": null,
                "definition": "fruit", "examples": [], "ai_explanation": "", "matched": true},
            "simple_meaning": "fruit", "in_context_meaning": "fruit", "original_meaning": ""
        });
        assert!(serde_json::from_value::<DictionaryLookup>(payload.clone()).is_ok());
        assert!(cached_image_aware_lookup(&payload.to_string()).is_none());
        payload["image_query"] = serde_json::Value::Null;
        assert!(cached_image_aware_lookup(&payload.to_string()).unwrap().image_query.is_none());
        payload["image_query"] = json!("apple fruit");
        assert_eq!(cached_image_aware_lookup(&payload.to_string()).unwrap().image_query.as_deref(), Some("apple fruit"));
    }

    #[test]
    #[ignore = "hits DeepSeek and requires DEEPSEEK_API_KEY"]
    fn live_image_queries_follow_context() {
        assert!(env_value("DEEPSEEK_API_KEY").is_some(), "DeepSeek key required");
        tauri::async_runtime::block_on(async {
            let client = Client::builder().timeout(Duration::from_secs(20)).build().unwrap();
            for (word, context, word_type, definition, eligible) in [
                ("apple", "She ate a fresh apple.", "noun", "a round fruit with red or green skin", true),
                ("bank", "They sat on the bank of the river.", "noun", "the side of a river", true),
                ("bank", "You can bank on her help.", "verb", "to rely on somebody or something", false),
                ("freedom", "They fought for freedom.", "noun", "the state of being free", false),
                ("apple", "She is the apple of his eye.", "noun", "a round fruit with red or green skin", false),
            ] {
                let definition = DictionaryDefinition {
                    entry_id: word.into(), word_type: word_type.into(), number: 1,
                    definition: definition.into(), examples: vec![], source_url: String::new(),
                };
                let choice = choose_definition(&client, word, context, &[definition.clone()], true).await;
                let query = choice.image_query_for(&definition);
                println!("{context} => {query:?}");
                assert_eq!(query.is_some(), eligible, "{context}");
            }
        });
    }

    const HTML: &str = r#"
      <html>
        <body>
          <h1>answer</h1>
          <span class="pos">noun</span>
          <span class="phon">/ˈɑːnsə(r)/</span>
          <span class="belong-to">A1</span>
          <div data-src-mp3="https://audio.oxforddictionaries.com/en/mp3/answer__gb_1.mp3"></div>
          <a href="/definition/english/answer_1?q=answer">answer noun</a>
          <a href="/definition/english/answer_2?q=answer">answer verb</a>
          <li class="sense">
            <span class="def">something that you say, write or do to react to a question</span>
            <span class="x">I wrote my answer.</span>
          </li>
        </body>
      </html>
    "#;

    #[test]
    fn normalizes_selected_words() {
        assert_eq!(normalize_word(" Answered! "), Some("answered".to_string()));
        assert_eq!(normalize_word("can't"), Some("can't".to_string()));
        assert_eq!(normalize_word("..."), None);
    }

    #[test]
    fn builds_lookup_candidates_for_inflected_words() {
        assert_eq!(
            lookup_candidates("resisting", ""),
            vec!["resisting", "resist", "resiste"]
        );
        assert_eq!(
            lookup_candidates("answered", ""),
            vec!["answered", "answer", "answere"]
        );
        assert_eq!(
            lookup_candidates("contemplating", ""),
            vec!["contemplating", "contemplate", "contemplat"]
        );
    }

    #[test]
    fn extracts_irregular_lemma_from_oxford_inflection_page() {
        let html = r#"
          <p class="entry inflected-form">past tense, past participle of
            <a href="/definition/english/sting_1">sting</a>
          </p>
        "#;
        assert_eq!(inflection_candidates(html, "stung"), vec!["sting"]);
    }

    #[test]
    fn trims_dotenv_values() {
        assert_eq!(trim_env_value(" value "), "value");
        assert_eq!(trim_env_value(" \"value\" "), "value");
        assert_eq!(trim_env_value(" 'value' "), "value");
    }

    #[test]
    fn collects_same_headword_candidate_urls() {
        let urls = candidate_urls(
            HTML,
            "https://www.oxfordlearnersdictionaries.com/definition/english/answer_1?q=answer",
            "answer",
        );
        assert_eq!(
            urls,
            vec![
                "https://www.oxfordlearnersdictionaries.com/definition/english/answer_1?q=answer",
                "https://www.oxfordlearnersdictionaries.com/definition/english/answer_2?q=answer",
            ]
        );
    }

    #[test]
    fn builds_urls_for_unlisted_numbered_entries() {
        let entry = parse_oxford_entry(
            HTML,
            "https://www.oxfordlearnersdictionaries.com/definition/english/answer_1?q=answer",
            "answer",
        );

        assert_eq!(entry_base_id(&entry.entry_id), "answer");
        assert_eq!(
            numbered_entry_urls("answer", &[entry])[0],
            "https://www.oxfordlearnersdictionaries.com/definition/english/answer_2?q=answer"
        );
    }

    #[test]
    fn parses_oxford_like_entry() {
        let entry = parse_oxford_entry(
            HTML,
            "https://www.oxfordlearnersdictionaries.com/definition/english/answer_1?q=answer",
            "answer",
        );
        assert_eq!(entry.entry_id, "answer_1");
        assert_eq!(entry.word, "answer");
        assert_eq!(entry.word_type, "noun");
        assert_eq!(entry.cefr_level, "A1");
        assert_eq!(entry.phonetics, vec!["/ˈɑːnsə(r)/"]);
        assert!(entry.audio_url.contains("answer__gb_1.mp3"));
        assert_eq!(entry.definitions.len(), 1);
        assert_eq!(entry.definitions[0].number, 1);
        assert_eq!(entry.definitions[0].examples, vec!["I wrote my answer."]);
    }

    #[test]
    #[ignore = "hits Oxford Learner's Dictionary"]
    fn live_lookup_resisting_uses_base_oxford_entry() {
        let lookup = tauri::async_runtime::block_on(lookup_word(
            "resisting".to_string(),
            "resisting\n\nShe was resisting the order.".to_string(),
            "".to_string(),
            "".to_string(),
        ))
        .expect("live lookup");

        assert_eq!(lookup.word, "resist");
        assert!(!lookup.definitions.is_empty());
    }

    #[test]
    #[ignore = "hits Oxford Learner's Dictionary and DeepSeek"]
    fn live_lookup_uses_deepseek_when_configured() {
        if env_value("DEEPSEEK_API_KEY").is_none() {
            eprintln!("DEEPSEEK_API_KEY is not configured; skipping live DeepSeek check.");
            return;
        }

        let lookup = tauri::async_runtime::block_on(lookup_word(
            "resisting".to_string(),
            "resisting\n\nShe was resisting the order.".to_string(),
            "".to_string(),
            "".to_string(),
        ))
        .expect("live lookup");

        assert!(
            !lookup.simple_meaning.trim().is_empty(),
            "DeepSeek should provide or preserve a simple meaning"
        );
        assert!(
            !lookup.in_context_meaning.trim().is_empty(),
            "DeepSeek should provide an in-context meaning"
        );
    }

    #[test]
    fn extracts_json_from_model_wrapping() {
        assert_eq!(
            extract_json("```json\n{\"matched\":true}\n```"),
            "{\"matched\":true}"
        );
    }

    #[test]
    fn normalizes_context_cache_keys() {
        assert_eq!(
            context_cache_key("  The   QUICK fox\n jumps  "),
            "the quick fox jumps"
        );
        assert_ne!(context_cache_key("a fox"), context_cache_key("a dog"));
    }
}
