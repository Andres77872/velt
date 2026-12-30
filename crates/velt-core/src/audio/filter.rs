use crate::locale::Language;

/// Strip Fish Audio reserved `<|...|>` tokens (e.g. `<|speaker:0|>`, `<|phoneme_start|>`)
/// without collapsing surrounding whitespace.
pub fn strip_reserved_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<|") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("|>") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Strip structural speaker tags like `<|speaker:0|>` from Fish Audio ASR output.
pub fn clean_asr_text(raw: &str) -> String {
    strip_reserved_tags(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Classify the entire call transcript. A short answer can be a word, a number
/// or even one character. Never strip a hesitation from a meaningful sentence.
pub fn has_call_content(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .any(|word| {
            let word = word.to_ascii_lowercase();
            let noise = word.bytes().all(|b| matches!(b, b'm' | b'h'))
                || word.bytes().all(|b| b == b's')
                || word.bytes().all(|b| b == b'p')
                || matches!(word.as_str(), "uh" | "um" | "umm" | "eh" | "em");
            !noise
        })
}

/// Remove Velt citation tags like `[S1]`, `[S12]` so Fish Audio `s3-pro` / `drama-3`
/// never mistake them for square-bracket voice direction cues.
pub fn strip_citations(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'['
            && i + 3 < bytes.len()
            && bytes[i + 1] == b'S'
            && bytes[i + 2].is_ascii_digit()
        {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b']' {
                if out.ends_with(' ')
                    && bytes.get(j + 1).is_some_and(|next| {
                        matches!(next, b'.' | b',' | b';' | b':' | b'!' | b'?' | b' ')
                    })
                {
                    out.pop();
                }
                i = j + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Lightweight cleanup for Read-Aloud on existing Markdown chat replies.
/// Leaves normal numbers, dates, paths, and prosody to Fish Audio `s3-pro`'s built-in normalizer.
pub fn prepare_read_aloud(markdown: &str, language: Language, keep_direction_tags: bool) -> String {
    let code_note = language.text("voice.spoken_code_note");
    let mut out = String::with_capacity(markdown.len().min(crate::audio::MAX_TTS_INPUT_BYTES));
    let mut in_fence = false;
    let mut fence_lines = 0usize;
    let mut fence_buf = String::new();

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            if !in_fence {
                in_fence = true;
                fence_lines = 0;
                fence_buf.clear();
            } else {
                in_fence = false;
                if fence_lines <= 1 && fence_buf.trim().len() <= 60 && !fence_buf.trim().is_empty()
                {
                    push_sentence(&mut out, fence_buf.trim());
                } else {
                    push_sentence(&mut out, code_note);
                }
            }
            continue;
        }
        if in_fence {
            fence_lines += 1;
            if fence_lines == 1 {
                fence_buf.push_str(trimmed);
            }
            continue;
        }
        if trimmed.is_empty() || is_horizontal_rule(trimmed) || is_table_separator(trimmed) {
            continue;
        }
        let mut clean = strip_reserved_tags(trimmed);
        clean = strip_citations(&clean);
        clean = strip_markdown_line(&clean);
        if !keep_direction_tags {
            clean = strip_square_brackets(&clean);
        }
        let clean = clean.trim();
        if !clean.is_empty() {
            push_sentence(&mut out, clean);
        }
        if out.len() >= crate::audio::MAX_TTS_INPUT_BYTES {
            break;
        }
    }
    if in_fence {
        push_sentence(&mut out, code_note);
    }
    crate::util::prefix(out.trim(), crate::audio::MAX_TTS_INPUT_BYTES).to_owned()
}

/// Minimal streaming filter for Live Voice Call `Event::Delta` → Fish Live WS `TextEvent` + `FlushEvent`.
pub struct StreamSpeechFilter {
    pending: String,
    in_fence: bool,
    flushed_any: bool,
    code_note: &'static str,
    keep_direction_tags: bool,
}

impl StreamSpeechFilter {
    pub fn new(language: Language, keep_direction_tags: bool) -> Self {
        Self {
            pending: String::new(),
            in_fence: false,
            flushed_any: false,
            code_note: language.text("voice.spoken_code_note"),
            keep_direction_tags,
        }
    }

    pub fn push_delta(&mut self, delta: &str) -> Vec<(String, bool)> {
        self.pending.push_str(delta);
        self.drain(false)
    }

    pub fn finish(&mut self) -> Vec<(String, bool)> {
        self.drain(true)
    }

    fn drain(&mut self, eof: bool) -> Vec<(String, bool)> {
        let mut chunks = Vec::new();
        loop {
            if self.in_fence {
                if let Some(pos) = self.pending.find("```") {
                    self.pending.drain(..pos + 3);
                    self.in_fence = false;
                    self.flushed_any = true;
                    chunks.push((format!("{} ", self.code_note), true));
                    continue;
                }
                if eof {
                    self.pending.clear();
                    self.in_fence = false;
                    self.flushed_any = true;
                    chunks.push((format!("{} ", self.code_note), true));
                }
                break;
            }
            if let Some(pos) = self.pending.find("```") {
                let before: String = self.pending.drain(..pos).collect();
                self.pending.drain(..3);
                self.in_fence = true;
                if let Some(clean) = self.clean_chunk(&before) {
                    self.flushed_any = true;
                    chunks.push((clean, true));
                }
                continue;
            }
            if !eof {
                // Wait if trailing backticks might start a fence, trailing `[S` might be a
                // citation, or an unclosed `<|...|>` reserved Fish tag is mid-stream.
                if self.pending.ends_with('`')
                    || has_partial_citation(&self.pending)
                    || has_partial_reserved_tag(&self.pending)
                {
                    break;
                }
                if let Some((split_at, should_flush)) =
                    find_flush_boundary(&self.pending, !self.flushed_any)
                {
                    let piece: String = self.pending.drain(..split_at).collect();
                    if let Some(clean) = self.clean_chunk(&piece) {
                        self.flushed_any |= should_flush;
                        chunks.push((clean, should_flush));
                    }
                    continue;
                }
                break;
            } else {
                let tail = std::mem::take(&mut self.pending);
                if let Some(clean) = self.clean_chunk(&tail) {
                    self.flushed_any = true;
                    chunks.push((clean, true));
                }
                break;
            }
        }
        chunks
    }

    fn clean_chunk(&self, raw: &str) -> Option<String> {
        let mut s = strip_reserved_tags(raw);
        s = strip_citations(&s);
        s = s
            .lines()
            .filter(|line| {
                let t = line.trim();
                !is_horizontal_rule(t) && !is_table_separator(t)
            })
            .map(strip_markdown_line)
            .collect::<Vec<_>>()
            .join(" ");
        if !self.keep_direction_tags {
            s = strip_square_brackets(&s);
        }
        let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            None
        } else {
            Some(format!("{collapsed} "))
        }
    }
}

fn push_sentence(out: &mut String, part: &str) {
    if !out.is_empty() {
        if !out.ends_with(['.', '!', '?', ':', ';']) {
            out.push('.');
        }
        out.push(' ');
    }
    out.push_str(part);
}

fn is_horizontal_rule(line: &str) -> bool {
    line.len() >= 3 && line.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
}

fn is_table_separator(line: &str) -> bool {
    line.contains('|')
        && line
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn strip_markdown_line(line: &str) -> String {
    let trimmed = line.trim_start_matches(['#', '>', ' ']);
    let trimmed = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .unwrap_or(trimmed);
    strip_inline_markdown(trimmed)
}

fn strip_inline_markdown(text: &str) -> String {
    // Convert Markdown links `[label](https://...)` -> `label`
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some(close_bracket) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let close_idx = i + 1 + close_bracket;
            if close_idx + 1 < chars.len()
                && chars[close_idx + 1] == '('
                && let Some(close_paren) = chars[close_idx + 2..].iter().position(|&c| c == ')')
            {
                let url: String = chars[close_idx + 2..close_idx + 2 + close_paren]
                    .iter()
                    .collect();
                if url.starts_with("http://") || url.starts_with("https://") {
                    for &c in &chars[i + 1..close_idx] {
                        out.push(c);
                    }
                    i = close_idx + 2 + close_paren + 1;
                    continue;
                }
            }
        }
        let c = chars[i];
        if matches!(c, '*' | '`' | '~') {
            i += 1;
            continue;
        }
        if c == '_' {
            let prev_alnum = i > 0 && chars[i - 1].is_alphanumeric();
            let next_alnum = i + 1 < chars.len() && chars[i + 1].is_alphanumeric();
            if !(prev_alnum && next_alnum) {
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn strip_square_brackets(text: &str) -> String {
    // Replace `[word]` with `word` so ordinary brackets don't trigger Fish Audio direction tags.
    text.replace(['[', ']'], "")
}

fn has_partial_citation(text: &str) -> bool {
    let tail = text.rsplit('[').next().unwrap_or("");
    text.contains('[')
        && !tail.contains(']')
        && tail.len() <= 5
        && (tail.is_empty()
            || (tail.starts_with('S') && tail[1..].bytes().all(|b| b.is_ascii_digit())))
}

fn has_partial_reserved_tag(text: &str) -> bool {
    if text.ends_with('<') {
        return true;
    }
    let Some(start) = text.rfind("<|") else {
        return false;
    };
    let tail = &text[start + 2..];
    !tail.contains("|>") && tail.len() <= 32
}

// Let a short opening sentence ("De acuerdo.") start playback. Once speech
// has started, group longer phrases to keep the voice's cadence.
const FIRST_SENTENCE_CHARS: usize = 6;
const NEXT_SENTENCE_CHARS: usize = 48;
const FIRST_CLAUSE_CHARS: usize = 40;

/// Returns `(byte_offset, should_flush)`.
/// Sentence/line endings emit `should_flush = true` to minimize TTFA on Fish Live WS TTS.
/// Long-clause fallbacks (`>= 120` chars without sentence punctuation) prefer natural comma/dash
/// pauses and emit `should_flush = false` so Fish buffers text without breaking prosody mid-phrase.
fn find_flush_boundary(text: &str, first: bool) -> Option<(usize, bool)> {
    let min_chars = if first {
        FIRST_SENTENCE_CHARS
    } else {
        NEXT_SENTENCE_CHARS
    };
    if text.chars().count() < min_chars {
        return None;
    }
    let bytes = text.as_bytes();
    let mut seen = 0usize;
    let mut last_clause_pause: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        seen += 1;
        if seen < min_chars {
            continue;
        }
        let end = idx + ch.len_utf8();
        if ch == '\n' {
            return Some((end, true));
        }
        if matches!(ch, '.' | '!' | '?' | ';' | ':')
            && bytes.get(end).is_some_and(|b| b.is_ascii_whitespace())
        {
            return Some((end + 1, true));
        }
        if seen >= FIRST_CLAUSE_CHARS
            && matches!(ch, ',' | '—' | '–')
            && bytes.get(end).is_some_and(|b| b.is_ascii_whitespace())
        {
            // Give Fish the opening clause as soon as its pause is known.
            // Keep looking for the first sentence break before forcing audio.
            if first {
                return Some((end + 1, false));
            }
            last_clause_pause = Some(end + 1);
        }
    }
    // Fallback if a long clause has no sentence punctuation yet: stream without forcing `flush`
    if seen >= 120 {
        if let Some(pause) = last_clause_pause {
            return Some((pause, false));
        }
        if let Some(space) = text.rfind(' ')
            && space > 40
        {
            return Some((space + 1, false));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_fish_asr_speaker_tags() {
        assert_eq!(
            clean_asr_text("<|speaker:0|>What time is it?  <|speaker:1|>Three."),
            "What time is it? Three."
        );
    }

    #[test]
    fn call_content_ignores_isolated_sounds_but_keeps_short_answers() {
        // Reported microphone fragments, alone and followed by actual speech.
        for text in ["mm", "ss", "p", "Mmm…", "SS.", "P!", "mm, ss... p", "…"] {
            assert!(!has_call_content(text), "{text}");
        }
        for text in [
            "Sí.",
            "No",
            "OK",
            "2",
            "A",
            "好",
            "mm, sí",
            "La P",
            "Gracias, eso es todo.",
        ] {
            assert!(has_call_content(text), "{text}");
        }
    }

    #[test]
    fn strips_velt_citations_cleanly_before_punctuation() {
        assert_eq!(
            strip_citations("Rust 1.95 shipped [S1]."),
            "Rust 1.95 shipped."
        );
        assert_eq!(
            strip_citations("See [S1] and [S12], confirmed."),
            "See and, confirmed."
        );
    }

    #[test]
    fn read_aloud_replaces_multiline_code_blocks_and_links() {
        let md = "### Fix\nInstall [PipeWire](https://pipewire.org) [S1].\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\nDone.";
        let spoken = prepare_read_aloud(md, Language::English, false);
        assert!(spoken.contains("Fix."));
        assert!(spoken.contains("Install PipeWire."));
        assert!(!spoken.contains("[S1]"));
        assert!(!spoken.contains("https://"));
        assert!(!spoken.contains("println"));
        assert!(spoken.contains("Code block in chat."));
    }

    #[test]
    fn call_opens_on_the_first_short_sentence_and_keeps_the_rest() {
        // Opening and next words observed in the Spanish GPUI call in VEL-6.
        let mut filter = StreamSpeechFilter::new(Language::Spanish, false);
        assert!(filter.push_delta("De acuerdo.").is_empty());
        assert_eq!(
            filter.push_delta(" El cielo es azul"),
            [("De acuerdo. ".to_owned(), true)]
        );
        assert_eq!(filter.finish(), [("El cielo es azul ".to_owned(), true)]);
    }

    #[test]
    fn first_clause_can_be_sent_without_delaying_the_next_sentence_boundary() {
        // VEL-6 GPUI, first live answer to the question about the four seasons.
        let mut filter = StreamSpeechFilter::new(Language::Spanish, false);
        let clause = "La primavera es la temporada de flores y renacimiento, ";
        assert_eq!(filter.push_delta(clause), [(clause.to_owned(), false)]);
        assert_eq!(
            filter.push_delta("donde el clima se calienta. El verano"),
            [("donde el clima se calienta. ".to_owned(), true)]
        );
        assert_eq!(filter.finish(), [("El verano ".to_owned(), true)]);
    }

    #[test]
    fn stream_filter_flushes_on_sentence_breaks_and_skips_fences() {
        let mut f = StreamSpeechFilter::new(Language::Spanish, false);
        assert!(f.push_delta("Hola ").is_empty());
        let first =
            f.push_delta("¿cómo estás hoy? Aquí tienes:\n```rs\nlet x = 1;\n```\nListo [S1].");
        let combined: String = first
            .into_iter()
            .chain(f.finish())
            .map(|(s, _)| s)
            .collect();
        assert!(combined.contains("Hola ¿cómo estás hoy?"));
        assert!(combined.contains("Bloque de código en el chat."));
        assert!(combined.contains("Listo."));
        assert!(!combined.contains("let x = 1"));
        assert!(!combined.contains("[S1]"));
    }

    #[test]
    fn strips_reserved_fish_speaker_tags_in_read_aloud_and_streaming() {
        let spoken = prepare_read_aloud(
            "<|speaker:0|>Hello there.<|speaker:1|> How are you?",
            Language::English,
            false,
        );
        assert_eq!(spoken, "Hello there. How are you?");

        let mut f = StreamSpeechFilter::new(Language::English, false);
        let mut out = String::new();
        for delta in [
            "Hello there, <|spea",
            "ker:1|>how are you today? ",
            "All good.",
        ] {
            for (piece, _) in f.push_delta(delta) {
                out.push_str(&piece);
            }
        }
        for (piece, _) in f.finish() {
            out.push_str(&piece);
        }
        assert!(!out.contains("<|"));
        assert!(!out.contains("speaker"));
        assert!(out.contains("Hello there,"));
        assert!(out.contains("how are you today?"));
        assert!(out.contains("All good."));
    }

    #[test]
    fn stream_filter_avoids_mid_clause_flush_on_long_sentence_and_handles_unclosed_fence() {
        let es = "La fotosíntesis es el proceso por el cual las plantas convierten la luz solar en energía química, usando dióxido de carbono y agua. Durante este proceso, producen oxígeno como un subproducto.";
        let mut f = StreamSpeechFilter::new(Language::Spanish, true);
        let mut emitted = Vec::new();
        for word in es.split_inclusive(' ') {
            emitted.extend(f.push_delta(word));
        }
        emitted.extend(f.finish());
        assert!(emitted.len() >= 2);
        // Long clause fallback splits at the comma pause with flush=false (no mid-phrase prosody cut)
        assert!(emitted[0].0.ends_with("energía química, "));
        assert!(!emitted[0].1);
        // Sentence ending emits flush=true
        assert!(emitted[1].0.contains("dióxido de carbono y agua."));
        assert!(emitted[1].1);

        // Unclosed fence on EOF emits spoken code note just like prepare_read_aloud
        let mut unclosed = StreamSpeechFilter::new(Language::English, false);
        let mut pieces = unclosed.push_delta("Here is code:\n```rust\nlet read_aloud = 1;");
        pieces.extend(unclosed.finish());
        let text: String = pieces.into_iter().map(|(s, _)| s).collect();
        assert!(text.contains("Code block in chat."));
        assert!(!text.contains("let read_aloud"));

        // Inline underscores inside identifiers survive while emphasis markers strip cleanly
        assert_eq!(
            prepare_read_aloud(
                "Use **fast** _mode_ on `read_aloud`.",
                Language::English,
                false
            ),
            "Use fast mode on read_aloud."
        );
    }
}
