use super::{
    parse::{field, values},
    types::{RULES, Tool, ToolChoice},
};
use crate::{
    config::{Dialect, Profile, Provider},
    util::prefix,
};
use serde_json::{Value, json};

const FOLLOW_UP_RULES: &str = "Suggest what the user might ask next. Reply with exactly three short follow-up questions, one per line, as plain text with no numbering, bullets, quotes, Markdown or other text. Write them in the same language as the user's question.";
const FOLLOW_UP_QUESTION_BYTES: usize = 4 * 1024;
const FOLLOW_UP_ANSWER_BYTES: usize = 6 * 1024;

/// Text from which a message is marked for Anthropic's cache. It is about 4,096 tokens, the highest of the
/// minimums its models ask for: they don't keep a shorter request, marked or not.
const CACHED_TEXT_BYTES: usize = 16 * 1024;
/// Anthropic takes four marks in a request and, after a search of its own, adds one to the results. Three
/// always reach the last text of the previous request, because a question adds two at most: its own and
/// the web evidence of the one before.
const CACHE_MARKS: usize = 3;

pub fn instructions(voice_mode: bool, expressive_cues: bool) -> String {
    if !voice_mode {
        return RULES.to_owned();
    }
    let mut text = String::with_capacity(
        RULES.len()
            + crate::audio::VOICE_CALL_PROMPT.len()
            + crate::audio::EXPRESSIVE_CUES_PROMPT.len(),
    );
    text.push_str(RULES);
    text.push_str(crate::audio::VOICE_CALL_PROMPT);
    if expressive_cues {
        text.push_str(crate::audio::EXPRESSIVE_CUES_PROMPT);
    }
    text
}

pub fn body(profile: &Profile, messages: &[Value], tools: &[Tool], choice: ToolChoice) -> Value {
    body_with_voice(profile, messages, tools, choice, false, false)
}

pub fn body_with_voice(
    profile: &Profile,
    messages: &[Value],
    tools: &[Tool],
    choice: ToolChoice,
    voice_mode: bool,
    expressive_cues: bool,
) -> Value {
    body_with_options(
        profile,
        messages,
        tools,
        choice,
        voice_mode,
        expressive_cues,
        None,
    )
}

pub fn body_with_options(
    profile: &Profile,
    messages: &[Value],
    tools: &[Tool],
    choice: ToolChoice,
    voice_mode: bool,
    expressive_cues: bool,
    system_override: Option<&str>,
) -> Value {
    let default_rules;
    let rules = match system_override {
        Some(custom) => custom,
        None => {
            default_rules = instructions(voice_mode, expressive_cues);
            &default_rules
        }
    };
    let mut body = build(profile, messages, tools, choice, rules);
    // Only a request with the same instructions and tool choice finds what this one leaves in the cache. A
    // command brings its own instructions, and tools are off for the answer that follows a search.
    if profile.dialect == Dialect::Messages
        && system_override.is_none()
        && matches!(choice, ToolChoice::Auto)
    {
        mark_long_texts(&mut body["messages"]);
    }
    body
}

/// Asks Anthropic to keep the request up to each long text for five minutes, counted again every time it is
/// used. The first time costs a quarter more; the questions that follow read it for a tenth or less. The
/// marks go on the texts and not at the end of the request, because only what is sent again exactly as it
/// was is found.
fn mark_long_texts(messages: &mut Value) {
    let long_texts = messages
        .as_array_mut()
        .into_iter()
        .flatten()
        .rev()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message.get_mut("content")?.as_array_mut())
        .flat_map(|parts| parts.iter_mut().rev())
        .filter(|part| {
            part["type"] == "text"
                && part["text"]
                    .as_str()
                    .is_some_and(|text| text.len() >= CACHED_TEXT_BYTES)
        });
    for part in long_texts.take(CACHE_MARKS) {
        part["cache_control"] = json!({"type":"ephemeral"});
    }
}

/// One short, tool-free request for three follow-up questions about a finished answer.
pub(crate) fn follow_up_body(profile: &Profile, question: &str, answer: &str) -> Value {
    let text = format!(
        "Question:\n{}\n\nAnswer:\n{}\n\nWrite exactly three short follow-up questions the user might ask next, one per line, with no numbering, in the same language as the question.",
        prefix(question, FOLLOW_UP_QUESTION_BYTES),
        prefix(answer, FOLLOW_UP_ANSWER_BYTES),
    );
    let mut body = build(
        profile,
        &[user_text(profile.dialect, &text)],
        &[],
        ToolChoice::None,
        FOLLOW_UP_RULES,
    );
    // Tighten the output caps the dialects already send. Reasoning tokens count toward
    // `max_output_tokens`, so that cap keeps more room.
    if body.get("max_tokens").is_some() {
        body["max_tokens"] = json!(512);
    }
    if body.get("max_output_tokens").is_some() {
        body["max_output_tokens"] = json!(2048);
    }
    body
}

fn build(
    profile: &Profile,
    messages: &[Value],
    tools: &[Tool],
    choice: ToolChoice,
    rules: &str,
) -> Value {
    let mut body = json!({"model":profile.model,"stream":profile.stream});
    match profile.dialect {
        Dialect::Responses => {
            body["input"] = json!(messages);
            if profile.provider == Provider::OpenAi {
                body["instructions"] = json!(rules);
                body["store"] = json!(false);
                body["include"] = json!(["reasoning.encrypted_content"]);
                body["max_output_tokens"] = json!(4096);
            } else {
                let mut input = vec![json!({"role":"system","content":rules})];
                input.extend_from_slice(messages);
                body["input"] = json!(input);
            }
        }
        Dialect::Messages => {
            body["messages"] = json!(messages);
            body["max_tokens"] = json!(4096);
            body["system"] = json!(rules);
        }
        Dialect::ChatCompletions => {
            let mut input = vec![json!({"role":"system","content":rules})];
            input.extend_from_slice(messages);
            body["messages"] = json!(input);
        }
    }
    let mut definitions = Vec::new();
    for &tool in tools {
        if tool == Tool::HostedSearch {
            match profile.dialect {
                Dialect::Responses => {
                    definitions.push(json!({"type":"web_search"}));
                    body["max_tool_calls"] = json!(1);
                }
                Dialect::Messages => {
                    definitions.push(
                        json!({"type":"web_search_20250305","name":"web_search","max_uses":1}),
                    );
                }
                Dialect::ChatCompletions => {}
            }
            continue;
        }
        let Some((name, description, parameters)) = tool.function() else {
            continue;
        };
        definitions.push(match profile.dialect {
            Dialect::Responses => {
                json!({"type":"function","name":name,"description":description,"parameters":parameters})
            }
            Dialect::Messages => {
                json!({"name":name,"description":description,"input_schema":parameters})
            }
            Dialect::ChatCompletions => {
                json!({"type":"function","function":{"name":name,"description":description,"parameters":parameters}})
            }
        });
    }
    if !definitions.is_empty() {
        body["tools"] = Value::Array(definitions);
        body["tool_choice"] = match (profile.dialect, choice) {
            (Dialect::Messages, ToolChoice::Auto) => {
                json!({"type":"auto","disable_parallel_tool_use":true})
            }
            (Dialect::Messages, ToolChoice::None) => json!({"type":"none"}),
            (_, ToolChoice::Auto) => json!("auto"),
            (_, ToolChoice::None) => json!("none"),
        };
        if matches!(profile.provider, Provider::OpenAi | Provider::OpenRouter)
            && matches!(choice, ToolChoice::Auto)
        {
            body["parallel_tool_calls"] = json!(false);
        }
    }
    body
}

fn user_text(dialect: Dialect, text: &str) -> Value {
    let content = match dialect {
        Dialect::Messages => json!([{"type":"text","text":text}]),
        Dialect::Responses => json!([{"type":"input_text","text":text}]),
        Dialect::ChatCompletions => json!(text),
    };
    json!({"role":"user","content":content})
}

pub fn assistant_text(dialect: Dialect, text: &str) -> Value {
    let content = match dialect {
        Dialect::Messages => json!([{"type":"text","text":text}]),
        Dialect::ChatCompletions | Dialect::Responses => json!(text),
    };
    json!({"role":"assistant","content":content})
}

/// An answer for a request that says something else before it than the one it was written for: other
/// instructions, other tools or another first question. Claude ties its reasoning to all of that, and its
/// newer models refuse the whole request when any of it changed. Through OpenRouter that depends on who
/// serves the model: the reasoning may be dropped instead. So that reasoning is left out. The answer itself
/// stays, and so does the reasoning of others.
pub(crate) fn without_bound_reasoning(profile: &Profile, answer: &[Value]) -> Vec<Value> {
    let mut answer = answer.to_vec();
    match profile.dialect {
        Dialect::Messages => {
            for blocks in answer
                .iter_mut()
                .filter_map(|message| message.get_mut("content")?.as_array_mut())
            {
                blocks.retain(|block| {
                    !matches!(field(block, "type"), "thinking" | "redacted_thinking")
                });
            }
            // Anthropic takes no empty message.
            answer.retain(|message| message["content"] != json!([]));
        }
        Dialect::ChatCompletions => {
            for message in &mut answer {
                // The connection names the model, unless OpenRouter chooses it: then the format may tell.
                let claude = profile.model.contains("claude")
                    || values(&message["reasoning_details"])
                        .any(|detail| field(detail, "format").starts_with("anthropic"));
                if claude && let Some(message) = message.as_object_mut() {
                    message.remove("reasoning_details");
                }
            }
        }
        Dialect::Responses => {}
    }
    answer
}

pub fn tool_result(dialect: Dialect, id: &str, text: &str) -> Value {
    match dialect {
        Dialect::Responses => json!({"type":"function_call_output","call_id":id,"output":text}),
        Dialect::Messages => {
            json!({"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":text}]})
        }
        Dialect::ChatCompletions => json!({"role":"tool","tool_call_id":id,"content":text}),
    }
}
