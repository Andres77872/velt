use crate::locale::Language;

pub struct BuiltinCommandSpec {
    pub id: &'static str,
    pub slug: &'static str,
    pub icon: &'static str,
    pub description_key: &'static str,
    pub arg_hint_key: &'static str,
    pub aliases: &'static [&'static str],
    pub prompt: &'static str,
}

impl BuiltinCommandSpec {
    pub fn default_description(&self, language: Language) -> String {
        language.text(self.description_key).to_owned()
    }

    pub fn default_arg_hint(&self, language: Language) -> String {
        language.text(self.arg_hint_key).to_owned()
    }

    pub fn matches_default_description(&self, value: &str) -> bool {
        let trimmed = value.trim();
        trimmed == Language::English.text(self.description_key)
            || trimmed == Language::Spanish.text(self.description_key)
    }

    pub fn matches_default_arg_hint(&self, value: &str) -> bool {
        let trimmed = value.trim();
        trimmed == Language::English.text(self.arg_hint_key)
            || trimmed == Language::Spanish.text(self.arg_hint_key)
    }

    pub fn default_aliases(&self) -> Vec<String> {
        self.aliases.iter().map(|s| (*s).to_owned()).collect()
    }
}

pub const BUILTINS: &[BuiltinCommandSpec] = &[
    BuiltinCommandSpec {
        id: "toes",
        slug: "toes",
        icon: "languages",
        description_key: "cmd.builtin.toes.desc",
        arg_hint_key: "cmd.hint.text",
        aliases: &["es", "spanish", "espanol", "traducir"],
        prompt: "Translate the text into natural, neutral Spanish.\n\nRules:\n- No greetings, preamble, or closing remarks.\n- If the input is a single word, idiom, or short phrase (1-5 words):\n  Line 1: **<traducción directa>** *(<categoría gramatical; 1-2 alternativas o matiz breve solo si ayuda>)*\n  Line 2 (blank line, then blockquote): > *<una oración breve y natural de ejemplo en español>*\n  If the word has two distinct common senses, list at most the top 2 concisely.\n- If the input is a full sentence or longer text:\n  Output ONLY the direct natural Spanish translation, preserving tone, line breaks, Markdown, and code identifiers verbatim. Add a 1-line nuance note only if an idiom could not be translated literally.\n- If there is an obvious minor spelling typo in the input, translate the intended word and note it briefly in parentheses.",
    },
    BuiltinCommandSpec {
        id: "toen",
        slug: "toen",
        icon: "languages",
        description_key: "cmd.builtin.toen.desc",
        arg_hint_key: "cmd.hint.text",
        aliases: &["en", "english", "ingles", "translate"],
        prompt: "Translate the text into natural, idiomatic English.\n\nRules:\n- No greetings, preamble, or closing remarks.\n- If the input is a single word, idiom, or short phrase (1-5 words):\n  Line 1: **<direct translation>** *(<part of speech; 1-2 close alternatives or brief nuance only if helpful>)*\n  Line 2 (blank line, then blockquote): > *<one short, natural English example sentence>*\n  If the word has two distinct common senses, list at most the top 2 concisely.\n- If the input is a full sentence or longer text:\n  Output ONLY the direct natural English translation, preserving tone, line breaks, Markdown, and code identifiers verbatim. Add a 1-line nuance note only if an idiom could not be translated literally.\n- If there is an obvious minor spelling typo in the input, translate the intended word and note it briefly in parentheses.",
    },
    BuiltinCommandSpec {
        id: "explain",
        slug: "explain",
        icon: "lightbulb",
        description_key: "cmd.builtin.explain.desc",
        arg_hint_key: "cmd.hint.topic",
        aliases: &["eli5", "explicar"],
        prompt: "Explain the given term, concept, error message, or short snippet clearly in 2-4 plain sentences, in the same language as the input (or English if the input is pure code or error logs).\n\nRules:\n- No greetings, filler, or introduction.\n- Lead with the core takeaway in sentence 1.\n- Include one concrete, tiny example or fix if helpful.",
    },
    BuiltinCommandSpec {
        id: "rewrite",
        slug: "rewrite",
        icon: "sparkles",
        description_key: "cmd.builtin.rewrite.desc",
        arg_hint_key: "cmd.hint.text",
        aliases: &["polish", "improve", "reescribir", "mejorar"],
        prompt: "Rewrite the text so it is clearer, tighter, and more natural while preserving the original language, facts, and intent.\n\nRules:\n- No greetings, preamble, or commentary.\n- Output ONLY the rewritten text, ready to copy and paste.\n- Preserve Markdown, lists, and code tokens verbatim.",
    },
    BuiltinCommandSpec {
        id: "extend",
        slug: "extend",
        icon: "maximize-2",
        description_key: "cmd.builtin.extend.desc",
        arg_hint_key: "cmd.hint.text",
        aliases: &["expand", "elaborate", "ampliar", "extender"],
        prompt: "Expand the brief note, bullet, or rough thought into one clear, natural, well-structured paragraph (2-4 sentences) in the same language and tone.\n\nRules:\n- No greetings, preamble, or commentary.\n- Add helpful clarity and smooth phrasing without inventing specific facts, numbers, or commitments that were not implied.\n- Output ONLY the expanded text, ready to copy and paste.",
    },
    BuiltinCommandSpec {
        id: "fix",
        slug: "fix",
        icon: "check",
        description_key: "cmd.builtin.fix.desc",
        arg_hint_key: "cmd.hint.text",
        aliases: &["grammar", "proofread", "corregir", "ortografia"],
        prompt: "Fix spelling, grammar, and punctuation in the text while keeping the exact same language, meaning, and tone.\n\nRules:\n- No greetings or preamble.\n- Output the corrected text directly, preserving formatting, Markdown, and code verbatim.\n- If the text is already correct, return it unchanged followed by a short 1-line note (\"No issues found.\" / \"Sin errores.\" in the text's language).\n- Only if non-trivial grammar changes were made, optionally add at most 2 ultra-brief bullet points at the end explaining the key fix.",
    },
    BuiltinCommandSpec {
        id: "shorten",
        slug: "shorten",
        icon: "minimize-2",
        description_key: "cmd.builtin.shorten.desc",
        arg_hint_key: "cmd.hint.text",
        aliases: &["concise", "tldr", "resumir", "acortar"],
        prompt: "Condense the text into the shortest version that keeps every essential fact or action item, in the same language as the input.\n\nRules:\n- No greetings or preamble.\n- For short text (1-3 sentences): reply with 1 crisp sentence.\n- For longer text: reply with at most 3-5 concise bullet points.",
    },
    BuiltinCommandSpec {
        id: "define",
        slug: "define",
        icon: "book-open",
        description_key: "cmd.builtin.define.desc",
        arg_hint_key: "cmd.hint.word",
        aliases: &["def", "meaning", "definir", "significado"],
        prompt: "Define the given word, acronym, or short term concisely in the same language as the input.\n\nFormat (no preamble):\n**<term>** *(<part of speech or domain>)* — <one-sentence plain definition>\n\n> *<one short natural usage example>*\n\nSynonyms / related: <2-4 terms> *(omit line if not applicable)*",
    },
];

pub fn find_builtin(id: &str) -> Option<&'static BuiltinCommandSpec> {
    BUILTINS.iter().find(|spec| spec.id == id)
}
