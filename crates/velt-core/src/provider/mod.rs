mod catalog;
mod parse;
mod request;
mod stream;
#[cfg(test)]
mod tests;
mod types;

pub use crate::http::{client, safe_url};
pub(crate) use catalog::list_models;
pub(crate) use request::without_bound_reasoning;
pub use request::{
    assistant_text, body, body_with_options, body_with_voice, instructions, tool_result,
};
pub use types::{
    Call, CatalogModel, Citation, Evidence, Input, ModelSupport, Reply, Signal, Tool, ToolChoice,
};
pub(crate) use types::{MAX_FAREWELL_CHARS, evidence_json};

use crate::{
    Error, Result,
    config::{Auth, Dialect, Profile, Provider},
    http::{read_json, secret_header, send},
};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use parse::finish_json;
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use stream::StreamReply;
use types::MAX_REPLY_BYTES;

pub async fn infer(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
    messages: &[Value],
    tools: &[Tool],
    choice: ToolChoice,
    signal: impl FnMut(Signal),
) -> Result<Reply> {
    infer_with_voice(
        client, profile, key, messages, tools, choice, false, false, signal,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn infer_with_voice(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
    messages: &[Value],
    tools: &[Tool],
    choice: ToolChoice,
    voice_mode: bool,
    expressive_cues: bool,
    signal: impl FnMut(Signal),
) -> Result<Reply> {
    infer_with_options(
        client,
        profile,
        key,
        messages,
        tools,
        choice,
        voice_mode,
        expressive_cues,
        None,
        signal,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn infer_with_options(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
    messages: &[Value],
    tools: &[Tool],
    choice: ToolChoice,
    voice_mode: bool,
    expressive_cues: bool,
    system_override: Option<&str>,
    signal: impl FnMut(Signal),
) -> Result<Reply> {
    let body = body_with_options(
        profile,
        messages,
        tools,
        choice,
        voice_mode,
        expressive_cues,
        system_override,
    );
    infer_body(client, profile, key, &body, signal).await
}

/// Asks the connection for follow-up questions about a finished answer, without streaming
/// or tools. The reply text holds one suggestion per line.
pub(crate) async fn follow_ups(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
    question: &str,
    answer: &str,
) -> Result<Reply> {
    let mut profile = profile.clone();
    profile.stream = false;
    let body = request::follow_up_body(&profile, question, answer);
    infer_body(client, &profile, key, &body, |_| {}).await
}

async fn infer_body(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
    body: &Value,
    signal: impl FnMut(Signal),
) -> Result<Reply> {
    let response = open_inference(client, profile, key, body).await?;
    read_inference(profile, response, signal).await
}

/// A provisional voice turn may send its request, but only a confirmed turn
/// may consume the response, emit deltas or handle tool calls.
pub(crate) async fn open_inference(
    client: &Client,
    profile: &Profile,
    key: Option<&str>,
    body: &Value,
) -> Result<reqwest::Response> {
    let request = client.post(profile.endpoint()?).json(body);
    send(provider_headers(request, profile, key)?).await
}

pub(crate) async fn read_inference(
    profile: &Profile,
    response: reqwest::Response,
    mut signal: impl FnMut(Signal),
) -> Result<Reply> {
    if !profile.stream {
        let output = read_json(response, MAX_REPLY_BYTES).await?;
        return finish_json(profile.dialect, &output);
    }
    let mut bytes_read = 0;
    let safe_stream = response.bytes_stream().map(move |chunk| {
        let bytes = chunk.map_err(|_| std::io::Error::other("Stream interrupted"))?;
        bytes_read += bytes.len();
        if bytes_read > MAX_REPLY_BYTES {
            return Err(std::io::Error::other("Stream exceeded the reply limit"));
        }
        Ok(bytes)
    });
    let mut stream = Box::pin(safe_stream.eventsource());
    let mut accumulator = StreamReply::new(profile.dialect);
    while let Some(event) = stream.next().await {
        let event = event.map_err(|_| Error::message("error.stream_interrupted"))?;
        if accumulator.event(&event.data, &mut signal)? {
            break;
        }
    }
    accumulator.finish()
}

fn provider_headers(
    mut request: RequestBuilder,
    profile: &Profile,
    key: Option<&str>,
) -> Result<RequestBuilder> {
    if let Some(key) = key {
        request = match profile.auth {
            Auth::Bearer => secret_header(request, "authorization", &format!("Bearer {key}"))?,
            Auth::Header => secret_header(request, &profile.key_header, key)?,
            Auth::None => request,
        };
    }
    if profile.provider == Provider::OpenRouter {
        request = request
            .header("http-referer", "https://github.com/Andres77872/velt")
            .header("x-title", "Velt");
    }
    if profile.dialect == Dialect::Messages {
        request = request.header("anthropic-version", "2026-10-21");
        if !profile.workspace_id.is_empty() {
            request = request.header("anthropic-workspace-id", &profile.workspace_id);
        }
    }
    Ok(request)
}
