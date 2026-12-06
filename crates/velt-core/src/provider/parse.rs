use super::types::{Call, Citation, Reply};
use crate::{Error, Result, config::Dialect, http::safe_url, util::prefix};
use serde_json::{Value, json};

pub(super) fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub(super) fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub(super) fn append(value: &mut Value, key: &str, delta: &str) {
    let field = &mut value[key];
    if let Value::String(text) = field {
        text.push_str(delta);
    } else {
        *field = Value::String(delta.to_owned());
    }
}

fn call(id: &str, name: &str, args: Value) -> Result<Call> {
    if id.is_empty() || name.is_empty() || !args.is_object() {
        return Err(Error::message("error.tool_invalid"));
    }
    Ok(Call {
        id: id.to_owned(),
        name: name.to_owned(),
        args,
    })
}

pub(super) fn parse_args(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|_| Error::message("error.tool_arguments"))
}

fn citation(reply: &mut Reply, item: &Value, end: Option<usize>) {
    let Some(url) = item["url"].as_str().and_then(safe_url) else {
        return;
    };
    if reply.citations.len() >= 24
        || reply
            .citations
            .iter()
            .any(|source| source.url == url && source.end == end)
    {
        return;
    }
    reply.citations.push(Citation {
        id: format!("S{}", reply.citations.len() + 1),
        title: prefix(item["title"].as_str().unwrap_or(&url), 300).to_owned(),
        url,
        end,
        snippet: None,
    });
}

pub(super) fn finish_json(dialect: Dialect, json: &Value) -> Result<Reply> {
    let mut reply = Reply::empty();
    match dialect {
        Dialect::Responses => {
            if json["status"]
                .as_str()
                .is_some_and(|status| status != "completed")
            {
                return Err(Error::message("error.response_incomplete"));
            }
            reply.items = json["output"]
                .as_array()
                .cloned()
                .ok_or_else(|| Error::message("error.response_format"))?;
            for item in reply.items.clone() {
                match field(&item, "type") {
                    "function_call" => reply.calls.push(call(
                        field(&item, "call_id"),
                        field(&item, "name"),
                        parse_args(field(&item, "arguments"))?,
                    )?),
                    "web_search_call" => {
                        if field(&item, "status") == "completed" {
                            reply.searched = true;
                        } else {
                            reply.search_failed = true;
                        }
                    }
                    "message" => {
                        for part in values(&item["content"]) {
                            let offset = reply.text.chars().count();
                            reply.text.push_str(if field(part, "type") == "refusal" {
                                field(part, "refusal")
                            } else {
                                field(part, "text")
                            });
                            for annotation in values(&part["annotations"]) {
                                let end = annotation["end_index"]
                                    .as_u64()
                                    .map(|index| offset + index as usize);
                                citation(&mut reply, annotation, end);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Dialect::Messages => {
            let blocks = json["content"]
                .as_array()
                .cloned()
                .ok_or_else(|| Error::message("error.messages_format"))?;
            reply.paused = field(json, "stop_reason") == "pause_turn";
            if field(json, "stop_reason") == "max_tokens" {
                return Err(Error::message("error.output_limit"));
            }
            for block in &blocks {
                match field(block, "type") {
                    "text" => {
                        reply.text.push_str(field(block, "text"));
                        let end = Some(reply.text.chars().count());
                        for item in values(&block["citations"]) {
                            citation(&mut reply, item, end);
                        }
                    }
                    "tool_use" => reply.calls.push(call(
                        field(block, "id"),
                        field(block, "name"),
                        block["input"].clone(),
                    )?),
                    "web_search_tool_result" => {
                        if let Some(hits) = block["content"].as_array() {
                            reply.searched |= !hits.is_empty();
                        } else {
                            reply.search_failed = true;
                        }
                    }
                    _ => {}
                }
            }
            reply
                .items
                .push(json!({"role":"assistant","content":blocks}));
        }
        Dialect::ChatCompletions => {
            let choice = &json["choices"][0];
            if field(choice, "finish_reason") == "error" {
                return Err(Error::message("error.provider_stream"));
            }
            if matches!(field(choice, "finish_reason"), "length" | "content_filter") {
                return Err(Error::message("error.model_stopped"));
            }
            let message = &choice["message"];
            if !message.is_object() {
                return Err(Error::message("error.chat_format"));
            }
            reply.text = field(message, "content").to_owned();
            if reply.text.is_empty() {
                reply.text = field(message, "refusal").to_owned();
            }
            let mut assistant = json!({"role":"assistant","content":message["content"]});
            if let Some(details) = message["reasoning_details"]
                .as_array()
                .filter(|items| !items.is_empty())
            {
                assistant["reasoning_details"] = json!(details);
            } else {
                let reasoning = field(message, "reasoning_content");
                let reasoning = if reasoning.is_empty() {
                    field(message, "reasoning")
                } else {
                    reasoning
                };
                if !reasoning.is_empty() {
                    assistant["reasoning_content"] = json!(reasoning);
                }
            }
            if let Some(tools) = message["tool_calls"]
                .as_array()
                .filter(|list| !list.is_empty())
            {
                assistant["tool_calls"] = json!(tools);
                for tool in tools {
                    let function = &tool["function"];
                    reply.calls.push(call(
                        field(tool, "id"),
                        field(function, "name"),
                        parse_args(field(function, "arguments"))?,
                    )?);
                }
            }
            reply.items.push(assistant);
        }
    }
    Ok(reply)
}
