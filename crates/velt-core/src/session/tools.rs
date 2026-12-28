use crate::{
    Error, Result,
    provider::{Call, Tool},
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
pub(super) struct EndCallArgs {
    pub(super) message: String,
}
