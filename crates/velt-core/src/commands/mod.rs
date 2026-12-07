pub mod builtins;
pub mod parse;
pub mod render;
pub mod store;
#[cfg(test)]
mod tests;
pub mod usage;

pub use parse::{ParsedInput, parse_invocation};
pub use render::{RenderedCommand, render_command};
pub use store::{Commands, ImportCommandsSummary, SaveCommandInput};
pub use usage::{CommandUsage, CommandUsageStore};

use crate::{Error, Result};
use serde::{Deserialize, Serialize};

pub const MAX_COMMANDS_BYTES: usize = 512 * 1024;
pub const MAX_CUSTOM_COMMANDS: usize = 128;
pub const MAX_PROMPT_BYTES: usize = 8 * 1024;
pub const MAX_DESCRIPTION_CHARS: usize = 240;
pub const MAX_ARG_HINT_CHARS: usize = 48;
pub const MAX_SLUG_LEN: usize = 32;
pub const MAX_ALIASES: usize = 8;

pub const ALLOWED_ICONS: &[&str] = &[
    "languages",
    "lightbulb",
    "sparkles",
    "maximize-2",
    "check",
    "minimize-2",
    "book-open",
    "terminal",
    "file-text",
    "globe",
    "info",
    "keyboard",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandWebSearch {
    #[default]
    Off,
    Inherit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextMode {
    #[default]
    Isolated,
    Thread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandOrigin {
    Builtin,
    Custom,
}

/// Merged DTO sent to the WebView (for `#` autocomplete and Settings -> Commands).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommandView {
    pub id: String,
    pub origin: CommandOrigin,
    pub modified: bool,
    pub slug: String,
    pub description: String,
    pub argument_hint: String,
    pub icon: String,
    pub aliases: Vec<String>,
    pub prompt: String,
    pub requires_input: bool,
    pub web_search: CommandWebSearch,
    pub context_mode: ContextMode,
    pub profile_id: Option<String>,
    pub enabled: bool,
    pub use_count: u32,
    pub last_used_ms: Option<u64>,
}

/// Fast ASCII token validator for `#<token>`: 1..=32 bytes, starting with `[a-z0-9]`,
/// followed by `[a-z0-9_-]` (case-insensitive before normalization).
pub fn is_valid_slug_token(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SLUG_LEN {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

pub fn normalize_slug(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if !is_valid_slug_token(&trimmed) {
        return Err(Error::message("error.command_slug"));
    }
    Ok(trimmed)
}

pub fn normalize_aliases(slug: &str, aliases: Vec<String>) -> Result<Vec<String>> {
    let mut normalized = Vec::new();
    for raw in aliases {
        let trimmed = raw.trim().trim_start_matches('#');
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if !is_valid_slug_token(&lower) {
            return Err(Error::message("error.command_alias"));
        }
        if lower == slug || normalized.contains(&lower) {
            continue;
        }
        if normalized.len() >= MAX_ALIASES {
            return Err(Error::message("error.command_aliases_limit"));
        }
        normalized.push(lower);
    }
    Ok(normalized)
}

pub fn normalize_icon(raw: Option<&str>, default: &str) -> String {
    raw.map(str::trim)
        .filter(|value| ALLOWED_ICONS.contains(value))
        .unwrap_or(default)
        .to_owned()
}
