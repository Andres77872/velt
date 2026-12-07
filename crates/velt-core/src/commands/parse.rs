use super::{CommandView, is_valid_slug_token};
use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedInput {
    Literal(String),
    Command {
        command: Box<CommandView>,
        argument: String,
    },
}

/// Authoritative `#command` parser executed in Rust at `Assistant::prepare()` time.
///
/// Rules (ADR-CMD-07):
/// - `\#<alnum>...` escapes a literal leading `#` (never touches Markdown `##` headings).
/// - Commands trigger strictly at byte 0 (`^#([a-z0-9_-]+)`), never after leading whitespace.
/// - `# Heading` (space), `## Subtitle`, `#[derive(Debug)]`, `#include`, `#123`, disabled
///   commands, and unknown slugs pass through untouched as `ParsedInput::Literal`.
/// - Exact slug matches take precedence over unique alias matches across enabled commands.
pub fn parse_invocation(raw: &str, commands: &[CommandView]) -> Result<ParsedInput> {
    if let Some(after_escape) = raw.strip_prefix(r"\#")
        && after_escape
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
    {
        return Ok(ParsedInput::Literal(raw[1..].to_owned()));
    }

    let Some(after_hash) = raw.strip_prefix('#') else {
        return Ok(ParsedInput::Literal(raw.to_owned()));
    };

    let split_at = after_hash
        .find(char::is_whitespace)
        .unwrap_or(after_hash.len());
    let token = &after_hash[..split_at];
    if token.is_empty() || !is_valid_slug_token(token) {
        return Ok(ParsedInput::Literal(raw.to_owned()));
    }

    let token_lower = token.to_ascii_lowercase();
    let matched = commands
        .iter()
        .find(|cmd| cmd.enabled && cmd.slug == token_lower)
        .or_else(|| {
            let mut matches = commands
                .iter()
                .filter(|cmd| cmd.enabled && cmd.aliases.iter().any(|alias| alias == &token_lower));
            let first = matches.next()?;
            if matches.next().is_some() {
                None
            } else {
                Some(first)
            }
        });

    let Some(command) = matched else {
        return Ok(ParsedInput::Literal(raw.to_owned()));
    };

    let tail = &after_hash[split_at..];
    let argument = strip_separator(tail).trim_end().to_owned();
    if command.requires_input && argument.trim().is_empty() {
        return Err(Error::message("error.command_input_required")
            .with("command", format!("#{}", command.slug)));
    }

    Ok(ParsedInput::Command {
        command: Box::new(command.clone()),
        argument,
    })
}

/// Strips horizontal spaces/tabs immediately after `#slug`, or a single `\r?\n` when the user
/// starts a multi-line payload on the next line, while preserving intentional indentation/blank lines.
fn strip_separator(tail: &str) -> &str {
    let without_hws = tail.trim_start_matches([' ', '\t']);
    if let Some(rest) = without_hws.strip_prefix("\r\n") {
        rest
    } else if let Some(rest) = without_hws.strip_prefix('\n') {
        rest
    } else {
        without_hws
    }
}
