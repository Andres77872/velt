use crate::{
    Error, Result,
    config::SearchProvider,
    http::{read_json, safe_url, secret_header, send},
    provider::{Citation, Evidence},
    util::prefix,
};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::time::Duration;
use zeroize::Zeroizing;

const BRAVE_URL: &str = "https://api.search.brave.com/res/v1/llm/context";
const SERPER_URL: &str = "https://google.serper.dev/search";
const EXA_URL: &str = "https://api.exa.ai/search";
const TAVILY_URL: &str = "https://api.tavily.com/search";
const MAX_RESULTS: usize = 5;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_EXCERPT_BYTES: usize = 3000;
const MAX_SNIPPET_CHARS: usize = 240;
const MIN_SENTENCE_CHARS: usize = 120;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(12);

pub(crate) fn validate_query(query: &str) -> Result<String> {
    let words: Vec<_> = query.split_whitespace().collect();
    let query = words.join(" ");
    if query.is_empty() || query.chars().count() > 600 || words.len() > 75 {
        return Err(Error::message("error.search_query_size"));
    }
    Ok(query)
}

pub(crate) async fn retrieve(
    client: &Client,
    provider: SearchProvider,
    key: &str,
    query: &str,
) -> Result<Vec<Evidence>> {
    let query = validate_query(query)?;
    let request = build_request(client, provider, key, &query)?.timeout(SEARCH_TIMEOUT);
    let response = read_json(send(request).await?, MAX_RESPONSE_BYTES).await?;
    let evidence = parse_evidence(provider, &response);
    if evidence.is_empty() {
        return Err(Error::message("error.search_empty").with("provider", provider.name()));
    }
    Ok(evidence)
}

fn build_request(
    client: &Client,
    provider: SearchProvider,
    key: &str,
    query: &str,
) -> Result<RequestBuilder> {
    match provider {
        SearchProvider::Brave => secret_header(
            client.post(BRAVE_URL).header("api-version", "2026-07-31").json(&json!({
                "q": query, "maximum_number_of_urls": MAX_RESULTS, "maximum_number_of_tokens": 1800
            })),
            "x-subscription-token",
            key,
        ),
        SearchProvider::Serper => secret_header(
            client.post(SERPER_URL).json(&json!({ "q": query, "num": MAX_RESULTS })),
            "x-api-key",
            key,
        ),
        SearchProvider::Exa => secret_header(
            client.post(EXA_URL).json(&json!({
                "query": query, "type": "lite", "numResults": MAX_RESULTS,
                "contents": { "highlights": { "maxCharacters": 1600 } }
            })),
            "x-api-key",
            key,
        ),
        SearchProvider::Tavily => {
            let authorization = Zeroizing::new(format!("Bearer {key}"));
            secret_header(
                client.post(TAVILY_URL).json(&json!({
                    "query": query, "search_depth": "basic", "max_results": MAX_RESULTS,
                    "auto_parameters": false, "include_answer": false, "include_raw_content": false
                })),
                "authorization",
                &authorization,
            )
        }
    }
}

fn parse_evidence(provider: SearchProvider, response: &Value) -> Vec<Evidence> {
    let rows = match provider {
        SearchProvider::Brave => &response["grounding"]["generic"],
        SearchProvider::Serper => &response["organic"],
        SearchProvider::Exa | SearchProvider::Tavily => &response["results"],
    };
    let link_field = if provider == SearchProvider::Serper {
        "link"
    } else {
        "url"
    };
    let mut evidence: Vec<Evidence> = Vec::new();
    for row in rows.as_array().into_iter().flatten() {
        let Some(url) = row[link_field].as_str().and_then(safe_url) else {
            continue;
        };
        if evidence.iter().any(|item| item.source.url == url) {
            continue;
        }
        let excerpt = match provider {
            SearchProvider::Brave => join_excerpts(&row["snippets"]),
            SearchProvider::Serper => row["snippet"].as_str().unwrap_or_default().to_owned(),
            SearchProvider::Exa => join_excerpts(&row["highlights"]),
            SearchProvider::Tavily => row["content"].as_str().unwrap_or_default().to_owned(),
        };
        let excerpt = prefix(excerpt.trim(), MAX_EXCERPT_BYTES);
        if excerpt.is_empty() {
            continue;
        }
        let title = row["title"]
            .as_str()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(&url);
        evidence.push(Evidence {
            source: Citation {
                id: format!("S{}", evidence.len() + 1),
                title: prefix(title, 300).to_owned(),
                url,
                end: None,
                snippet: snippet(excerpt),
            },
            excerpt: excerpt.to_owned(),
        });
        if evidence.len() == MAX_RESULTS {
            break;
        }
    }
    evidence
}

/// A short preview of a search excerpt for the UI: whitespace collapsed, at most
/// `MAX_SNIPPET_CHARS` characters (the ellipsis included), cut at a sentence end when one falls
/// late enough, otherwise at a word boundary.
pub(crate) fn snippet(excerpt: &str) -> Option<String> {
    let text = excerpt.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    // Byte offset of the first character that no longer fits once the ellipsis is added.
    let limit = match text.char_indices().nth(MAX_SNIPPET_CHARS - 1) {
        Some((limit, _)) if text.chars().count() > MAX_SNIPPET_CHARS => limit,
        _ => return Some(text),
    };
    let sentence = text[..limit]
        .rmatch_indices(['.', '!', '?'])
        .map(|(index, _)| index + 1)
        .find(|&end| {
            text[end..].starts_with(' ') && text[..end].chars().count() >= MIN_SENTENCE_CHARS
        });
    let cut = sentence.unwrap_or_else(|| {
        if text[limit..].starts_with(' ') {
            limit
        } else {
            text[..limit]
                .rfind(' ')
                .filter(|&end| end > 0)
                .unwrap_or(limit)
        }
    });
    let head = text[..cut].trim_end_matches([' ', ',', ';', ':']);
    Some(format!("{head}…"))
}

fn join_excerpts(value: &Value) -> String {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|excerpt| !excerpt.is_empty())
        .take(4)
        .map(|excerpt| prefix(excerpt, 1400))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::evidence_json;

    #[test]
    fn adapters_send_only_a_bounded_query_to_their_own_endpoint() {
        let client = crate::http::client().unwrap();
        for (provider, endpoint, header, value, query_field, limit_field) in [
            (
                SearchProvider::Brave,
                BRAVE_URL,
                "x-subscription-token",
                "fixture-key",
                "q",
                "maximum_number_of_urls",
            ),
            (
                SearchProvider::Serper,
                SERPER_URL,
                "x-api-key",
                "fixture-key",
                "q",
                "num",
            ),
            (
                SearchProvider::Exa,
                EXA_URL,
                "x-api-key",
                "fixture-key",
                "query",
                "numResults",
            ),
            (
                SearchProvider::Tavily,
                TAVILY_URL,
                "authorization",
                "Bearer fixture-key",
                "query",
                "max_results",
            ),
        ] {
            let request = build_request(&client, provider, "fixture-key", "release notes")
                .unwrap()
                .build()
                .unwrap();
            assert_eq!(request.url().as_str(), endpoint);
            assert_eq!(request.method(), reqwest::Method::POST);
            assert_eq!(request.headers()[header], value);
            assert!(request.headers()[header].is_sensitive());
            let body: Value =
                serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
            assert_eq!(body[query_field], "release notes");
            assert_eq!(body[limit_field], 5);
            assert!(!body.to_string().contains("fixture-key"));
            if provider == SearchProvider::Exa {
                assert_eq!(body["type"], "lite");
                assert_eq!(body["contents"]["highlights"]["maxCharacters"], 1600);
            }
            if provider == SearchProvider::Tavily {
                assert_eq!(body["search_depth"], "basic");
                assert_eq!(body["include_answer"], false);
                assert_eq!(body["include_raw_content"], false);
                assert_eq!(body["auto_parameters"], false);
            }
        }
    }

    #[test]
    fn snippets_collapse_whitespace_and_cut_at_sentence_or_word_boundaries() {
        assert_eq!(snippet(" \n\t "), None);
        assert_eq!(
            snippet("  Short\n\nexcerpt\twith   gaps. ").as_deref(),
            Some("Short excerpt with gaps.")
        );
        let exact = "a".repeat(MAX_SNIPPET_CHARS);
        assert_eq!(snippet(&exact).as_deref(), Some(exact.as_str()));

        // A sentence end past the minimum wins over the last word boundary.
        let first = format!("{}.", "word ".repeat(30).trim_end());
        let long = format!("{first} {}", "more text ".repeat(40));
        let cut = snippet(&long).unwrap();
        assert_eq!(cut, format!("{first}…"));

        // A sentence end before the minimum is ignored in favor of a word boundary.
        let early = format!("Tiny. {}", "ñandú ".repeat(80));
        let cut = snippet(&early).unwrap();
        assert!(cut.chars().count() <= MAX_SNIPPET_CHARS);
        assert!(cut.ends_with("ñandú…"), "{cut}");
        assert!(cut.chars().count() > MIN_SENTENCE_CHARS);

        // A single unbroken word is cut hard on a character boundary.
        let word = "é".repeat(400);
        let cut = snippet(&word).unwrap();
        assert_eq!(cut.chars().count(), MAX_SNIPPET_CHARS);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn adapters_normalize_sources_and_drop_unsafe_empty_or_duplicate_results() {
        let url = "https://example.com/releases";
        for (provider, payload) in [
            (
                SearchProvider::Brave,
                json!({"grounding":{"generic":[{"url":url,"title":" Release notes ","snippets":["First paragraph","Second paragraph"]}]}}),
            ),
            (
                SearchProvider::Serper,
                json!({"organic":[{"link":"file:///private", "snippet":"Invalid source"},{"link":url,"title":"Release notes","snippet":"First paragraph"},{"link":url,"snippet":"Duplicate"},{"link":"https://example.com/empty","snippet":""}]}),
            ),
            (
                SearchProvider::Exa,
                json!({"results":[{"url":url,"title":"Release notes","highlights":["First paragraph","Second paragraph"]}]}),
            ),
            (
                SearchProvider::Tavily,
                json!({"answer":"Unlinked summary","results":[{"url":"javascript:noop()","content":"Invalid source"},{"url":url,"title":"Release notes","content":"First paragraph"}]}),
            ),
        ] {
            let evidence = parse_evidence(provider, &payload);
            assert_eq!(evidence.len(), 1);
            assert_eq!(evidence[0].source.id, "S1");
            assert_eq!(evidence[0].source.url, url);
            assert_eq!(evidence[0].source.title, "Release notes");
            assert!(evidence[0].excerpt.starts_with("First paragraph"));
            assert!(
                evidence[0]
                    .source
                    .snippet
                    .as_deref()
                    .is_some_and(|text| text.starts_with("First paragraph") && !text.contains('\n'))
            );
            let wire: Value = serde_json::from_str(&evidence_json(&evidence)).unwrap();
            assert_eq!(wire[0]["id"], "S1");
            assert_eq!(wire[0]["url"], url);
        }
    }
}
