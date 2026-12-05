use super::{
    parse::{append, field, finish_json, parse_args, values},
    types::{Reply, Signal},
};
use crate::{Error, Result, config::Dialect};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct StreamReply {
    dialect: Dialect,
    blocks: BTreeMap<u64, Value>,
    arguments: BTreeMap<u64, String>,
    completion: Option<Value>,
    text: String,
    refusal: String,
    reasoning: String,
    reasoning_details: Vec<Value>,
    stop_reason: String,
    terminal: bool,
}

impl StreamReply {
    pub(super) fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            blocks: BTreeMap::new(),
            arguments: BTreeMap::new(),
            completion: None,
            text: String::new(),
            refusal: String::new(),
            reasoning: String::new(),
            reasoning_details: Vec::new(),
            stop_reason: String::new(),
            terminal: false,
        }
    }

    pub(super) fn event(&mut self, data: &str, signal: &mut impl FnMut(Signal)) -> Result<bool> {
        if data.trim().is_empty() {
            return Ok(false);
        }
        if data == "[DONE]" && self.dialect == Dialect::ChatCompletions {
            self.terminal = !self.stop_reason.is_empty();
            return Ok(true);
        }
        let event: Value =
            serde_json::from_str(data).map_err(|_| Error::message("error.stream_event"))?;
        if event.get("error").is_some_and(|error| !error.is_null())
            || field(&event, "type") == "error"
        {
            return Err(Error::message("error.provider_stream"));
        }
        match self.dialect {
            Dialect::Responses => match field(&event, "type") {
                "response.output_text.delta" | "response.refusal.delta" => {
                    signal(Signal::Text(field(&event, "delta").to_owned()))
                }
                "response.web_search_call.in_progress" | "response.web_search_call.searching" => {
                    signal(Signal::Searching)
                }
                "response.completed" => {
                    self.completion = Some(event["response"].clone());
                    self.terminal = true;
                }
                "response.failed" | "response.incomplete" => {
                    return Err(Error::message("error.model_stopped"));
                }
                _ => {}
            },
            Dialect::Messages => {
                let index = event["index"].as_u64().unwrap_or(0);
                match field(&event, "type") {
                    "content_block_start" => {
                        let block = event["content_block"].clone();
                        if field(&block, "type") == "server_tool_use" {
                            signal(Signal::Searching);
                        }
                        if !field(&block, "text").is_empty() {
                            signal(Signal::Text(field(&block, "text").to_owned()));
                        }
                        self.blocks.insert(index, block);
                    }
                    "content_block_delta" => {
                        let delta = &event["delta"];
                        let block = self
                            .blocks
                            .get_mut(&index)
                            .ok_or_else(|| Error::message("error.stream_content"))?;
                        match field(delta, "type") {
                            "text_delta" => {
                                let text = field(delta, "text");
                                append(block, "text", text);
                                signal(Signal::Text(text.to_owned()));
                            }
                            "input_json_delta" => self
                                .arguments
                                .entry(index)
                                .or_default()
                                .push_str(field(delta, "partial_json")),
                            "thinking_delta" => append(block, "thinking", field(delta, "thinking")),
                            "signature_delta" => {
                                append(block, "signature", field(delta, "signature"))
                            }
                            "citations_delta" => {
                                if !block["citations"].is_array() {
                                    block["citations"] = json!([]);
                                }
                                block["citations"]
                                    .as_array_mut()
                                    .unwrap()
                                    .push(delta["citation"].clone());
                            }
                            _ => {}
                        }
                    }
                    "content_block_stop" => {
                        if let Some(args) = self.arguments.remove(&index)
                            && let Some(block) = self.blocks.get_mut(&index)
                        {
                            block["input"] = parse_args(&args)?;
                        }
                    }
                    "message_delta" => {
                        self.stop_reason = field(&event["delta"], "stop_reason").to_owned()
                    }
                    "message_stop" => self.terminal = !self.stop_reason.is_empty(),
                    _ => {}
                }
            }
            Dialect::ChatCompletions => {
                let choice = &event["choices"][0];
                let delta = &choice["delta"];
                let text = field(delta, "content");
                if !text.is_empty() {
                    self.text.push_str(text);
                    signal(Signal::Text(text.to_owned()));
                }
                self.refusal.push_str(field(delta, "refusal"));
                let reasoning = field(delta, "reasoning_content");
                self.reasoning.push_str(if reasoning.is_empty() {
                    field(delta, "reasoning")
                } else {
                    reasoning
                });
                self.reasoning_details
                    .extend(values(&delta["reasoning_details"]).cloned());
                for item in values(&delta["tool_calls"]) {
                    let index = item["index"].as_u64().unwrap_or(0);
                    let block = self
                        .blocks
                        .entry(index)
                        .or_insert_with(|| json!({"type":"function","function":{}}));
                    if let Some(id) = item["id"].as_str() {
                        block["id"] = json!(id);
                    }
                    for field_name in ["name", "arguments"] {
                        append(
                            &mut block["function"],
                            field_name,
                            field(&item["function"], field_name),
                        );
                    }
                }
                if let Some(reason) = choice["finish_reason"].as_str() {
                    self.stop_reason = reason.to_owned();
                }
            }
        }
        Ok(self.terminal)
    }

    pub(super) fn finish(self) -> Result<Reply> {
        if !self.terminal
            && (self.dialect != Dialect::ChatCompletions || self.stop_reason.is_empty())
        {
            return Err(Error::message("error.stream_incomplete"));
        }
        match self.dialect {
            Dialect::Responses => finish_json(self.dialect, &self.completion.unwrap_or_default()),
            Dialect::Messages => finish_json(
                self.dialect,
                &json!({
                    "content": self.blocks.into_values().collect::<Vec<_>>(),
                    "stop_reason": self.stop_reason
                }),
            ),
            Dialect::ChatCompletions => finish_json(
                self.dialect,
                &json!({"choices":[{
                "message": {"role":"assistant","content":(!self.text.is_empty()).then_some(self.text),"refusal":self.refusal,
                    "reasoning_content":self.reasoning,"reasoning_details":self.reasoning_details,
                    "tool_calls":self.blocks.into_values().collect::<Vec<_>>()},
                    "finish_reason":self.stop_reason
                }]}),
            ),
        }
    }
}
