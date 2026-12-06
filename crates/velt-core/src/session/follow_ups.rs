use super::{
    Assistant,
    types::{Event, FOLLOW_UP_TIME, secret_str},
};
use crate::{
    config::{Profile, Secret},
    provider,
};
use std::sync::Arc;

const MAX_FOLLOW_UPS: usize = 3;
const MAX_FOLLOW_UP_CHARS: usize = 120;
const QUOTES: &[char] = &[
    '"', '\'', '`', '*', '_', '“', '”', '‘', '’', '«', '»', '„', '「', '」',
];

impl Assistant {
    /// Asks the turn's connection for follow-up questions and stores them on the turn. Runs
    /// after the turn completed; any failure or timeout leaves the list empty, and nothing is
    /// stored once the turn is gone (for example after New chat).
    pub(super) async fn suggest_follow_ups(
        self: Arc<Self>,
        id: String,
        profile: Profile,
        key: Option<Secret>,
        question: String,
        answer: String,
    ) {
        let complete = {
            let state = self.state.lock().unwrap();
            state
                .turns
                .iter()
                .any(|turn| turn.id == id && turn.state == "complete")
        };
        if !complete {
            return;
        }
        let reply = tokio::time::timeout(
            FOLLOW_UP_TIME,
            provider::follow_ups(&self.client, &profile, secret_str(&key), &question, &answer),
        )
        .await;
        let Ok(Ok(reply)) = reply else {
            return;
        };
        let suggestions = parse_follow_ups(&reply.text, &question);
        if suggestions.is_empty() {
            return;
        }
        let snapshot = {
            let mut state = self.state.lock().unwrap();
            let Some(turn) = state
                .turns
                .iter_mut()
                .find(|turn| turn.id == id && turn.state == "complete")
            else {
                return;
            };
            turn.follow_ups = suggestions;
            state.sequence += 1;
            state.snapshot()
        };
        (self.notify)(Event::Snapshot { snapshot });
    }
}

/// Turns a model reply into at most three one-line plain-text questions: markers, quotes and
/// extra whitespace removed; headings, links, overlong lines, repeats and the original
/// question dropped.
pub(super) fn parse_follow_ups(text: &str, question: &str) -> Vec<String> {
    let question = collapse(question).to_lowercase();
    let mut items: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = collapse(strip_marker(line.trim()).trim_matches(QUOTES));
        if line.is_empty()
            || line.ends_with(':')
            || line.contains("://")
            || line.chars().count() > MAX_FOLLOW_UP_CHARS
        {
            continue;
        }
        let lower = line.to_lowercase();
        if lower == question || items.iter().any(|item| item.to_lowercase() == lower) {
            continue;
        }
        items.push(line);
        if items.len() == MAX_FOLLOW_UPS {
            break;
        }
    }
    items
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Removes one leading list marker: a bullet (`-`, `*`, `+`, `•`, …) or a short number such as
/// `1.`, `2)`, `(3)` or `4:`.
fn strip_marker(line: &str) -> &str {
    let mut rest = line;
    if let Some(after) = rest.strip_prefix(['•', '·', '‣', '◦']) {
        rest = after.trim_start();
    } else if let Some(after) = rest.strip_prefix(['-', '*', '+', '–', '—', '>'])
        && (after.is_empty() || after.starts_with(char::is_whitespace))
    {
        rest = after.trim_start();
    }
    let unwrapped = rest.strip_prefix('(').unwrap_or(rest);
    let digits = unwrapped.len()
        - unwrapped
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .len();
    if (1..=2).contains(&digits)
        && let Some(after) = unwrapped[digits..].strip_prefix(['.', ')', ':', '-'])
        && (after.is_empty() || after.starts_with(char::is_whitespace))
    {
        rest = after.trim_start();
    }
    rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_ups_strip_markers_and_keep_three_distinct_questions() {
        let reply = "Here are three follow-up questions:\n\n1. How do I  install it?\n2) \"What changed in 2024?\"\n- **Is it free?**\n• How do I install it?\n(5) One more?";
        assert_eq!(
            parse_follow_ups(reply, "What is Rust?"),
            [
                "How do I install it?",
                "What changed in 2024?",
                "Is it free?"
            ]
        );
    }

    #[test]
    fn follow_ups_drop_the_question_links_and_overlong_lines() {
        let long = format!("Why {}?", "very ".repeat(30));
        let reply = format!(
            "  what is rust?  \n{long}\nSee https://example.com?\n\n3D printing uses Rust?\n1.5 million users?\n¿Qué es Cargo?"
        );
        assert_eq!(
            parse_follow_ups(&reply, "What is   Rust?"),
            [
                "3D printing uses Rust?",
                "1.5 million users?",
                "¿Qué es Cargo?"
            ]
        );
        assert!(parse_follow_ups("", "Question").is_empty());
        assert!(parse_follow_ups("\n - \n\"\"\n", "Question").is_empty());
    }
}
