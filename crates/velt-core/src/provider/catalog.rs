//! The models a connection offers and what its provider says each one supports.

use super::{
    parse::{field, values},
    provider_headers,
    types::{CatalogModel, MAX_REPLY_BYTES, ModelSupport},
};
use crate::{
    Result,
    config::{Profile, Provider},
    http::{read_json, send},
    util::prefix,
};
use reqwest::{Client, header};
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_MODELS: usize = 2048;

pub(crate) async fn list_models(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
) -> Result<Vec<CatalogModel>> {
    let mut request = client
        .get(profile.models_endpoint()?)
        .header(header::ACCEPT, "application/json");
    if profile.provider == Provider::Anthropic {
        request = request.query(&[("limit", 1000)]);
    }
    let request = provider_headers(request, profile, key)?;
    let json = read_json(send(request).await?, MAX_REPLY_BYTES).await?;
    let mut models = BTreeMap::new();
    for item in values(&json["data"]) {
        let id = field(item, "id").trim();
        if id.is_empty() || id.len() > 256 || id.contains(char::is_control) {
            continue;
        }
        let name = [field(item, "name"), field(item, "display_name")]
            .into_iter()
            .map(str::trim)
            .find(|name| !name.is_empty())
            .unwrap_or(id);
        models.entry(id).or_insert_with(|| CatalogModel {
            id: id.to_owned(),
            name: prefix(name, 256).to_owned(),
            supports: support(profile.provider, id, item),
        });
        if models.len() == MAX_MODELS {
            break;
        }
    }
    Ok(models.into_values().collect())
}

fn support(provider: Provider, id: &str, item: &Value) -> ModelSupport {
    match provider {
        Provider::OpenAi => openai_support(id),
        Provider::Anthropic => {
            let capabilities = &item["capabilities"];
            ModelSupport {
                vision: capabilities["image_input"]["supported"].as_bool(),
                // Not listed on its own: every Claude model described here calls functions.
                functions: capabilities.is_object().then_some(true),
                hosted_search: capabilities["server_tools"]["web_search"]["supported"].as_bool(),
            }
        }
        // Compatible servers rarely publish these two lists; some gateways copy OpenRouter's.
        Provider::OpenRouter | Provider::Compatible => ModelSupport {
            vision: names(&item["architecture"]["input_modalities"], "image"),
            functions: names(&item["supported_parameters"], "tools"),
            hosted_search: None,
        },
    }
}

/// Whether a published list names `value`, or `None` when there is no list.
fn names(list: &Value, value: &str) -> Option<bool> {
    Some(list.as_array()?.iter().any(|item| item == value))
}

/// OpenAI's catalog has nothing but identifiers. The model pages of these families state image input,
/// function calling and web search (read on 2026-12-21). Every other identifier stays unknown, such as
/// `gpt-4.1-nano`, which cannot search, or the audio, image and search variants.
fn openai_support(id: &str) -> ModelSupport {
    let known = match id.strip_prefix("gpt-") {
        None => id == "chat-latest",
        Some(name) => {
            let mut parts = name.split('-');
            let family = parts.next().unwrap_or_default();
            let variants: &[&str] = match family {
                "4o" | "4.1" => &["mini"],
                "5" | "6" => VARIANTS,
                _ if family.starts_with("5.") || family.starts_with("6.") => VARIANTS,
                _ => return ModelSupport::default(),
            };
            // A dated snapshot, such as `-2026-08-07`, supports what its family does.
            parts.all(|part| variants.contains(&part) || part.parse::<u32>().is_ok())
        }
    };
    let stated = known.then_some(true);
    ModelSupport {
        vision: stated,
        functions: stated,
        hosted_search: stated,
    }
}

const VARIANTS: &[&str] = &[
    "astra", "codex", "luna", "max", "mini", "nano", "pro", "sol", "terra",
];
