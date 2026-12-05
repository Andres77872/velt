use super::types::{RULES, Tool, ToolChoice};
use crate::config::{Dialect, Profile, Provider};
use serde_json::{Value, json};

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
    let rules = instructions(voice_mode, expressive_cues);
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

pub fn assistant_text(dialect: Dialect, text: &str) -> Value {
    let content = match dialect {
        Dialect::Messages => json!([{"type":"text","text":text}]),
        Dialect::ChatCompletions | Dialect::Responses => json!(text),
    };
    json!({"role":"assistant","content":content})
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
