use crate::{
    Error, Result,
    attachments::Content,
    provider::{Call, Input, Tool},
    util::prefix,
};
use serde::Deserialize;

pub(super) fn validate_call<'a>(tools: &[Tool], calls: &'a [Call]) -> Result<(Tool, &'a Call)> {
    let [call] = calls else {
        return Err(Error::message("error.one_tool_call"));
    };
    let tool = tools
        .iter()
        .copied()
        .find(|tool| tool.function_name() == Some(call.name.as_str()))
        .ok_or_else(|| Error::message("error.tool_permission"))?;
    Ok((tool, call))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchArgs {
    pub(super) query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    attachment_id: String,
    start_line: usize,
    end_line: usize,
}

/// Returns the attachment's name and the requested lines.
pub(super) fn read_attachment(input: &Input, call: &Call) -> Result<(String, String)> {
    let args: ReadArgs = serde_json::from_value(call.args.clone())
        .map_err(|_| Error::message("error.line_range"))?;
    if args.start_line == 0
        || args.end_line < args.start_line
        || args.end_line - args.start_line >= 200
    {
        return Err(Error::message("error.line_limit"));
    }
    let (name, text) = input
        .attachments
        .iter()
        .find_map(|file| {
            if file.id == args.attachment_id
                && let Content::Text(text) = &file.content
            {
                Some((&file.name, text))
            } else {
                None
            }
        })
        .ok_or_else(|| Error::message("error.text_unavailable"))?;
    let text = text
        .lines()
        .skip(args.start_line - 1)
        .take(args.end_line - args.start_line + 1)
        .collect::<Vec<_>>()
        .join("\n");
    Ok((name.clone(), prefix(&text, 16 * 1024).to_owned()))
}
