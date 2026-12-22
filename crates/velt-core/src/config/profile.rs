use crate::{Error, Result, util::sha256_hex};
use reqwest::header::HeaderName;
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    OpenAi,
    Anthropic,
    OpenRouter,
    Compatible,
}

impl Provider {
    pub fn supports_hosted_search(self) -> bool {
        matches!(self, Self::OpenAi | Self::Anthropic)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchProvider {
    #[default]
    Brave,
    Serper,
    Exa,
    Tavily,
}

impl SearchProvider {
    pub const ALL: [Self; 4] = [Self::Brave, Self::Serper, Self::Exa, Self::Tavily];

    pub fn name(self) -> &'static str {
        match self {
            Self::Brave => "Brave Search",
            Self::Serper => "Serper.dev",
            Self::Exa => "Exa",
            Self::Tavily => "Tavily",
        }
    }

    pub(super) fn credential_slot(self) -> &'static str {
        match self {
            Self::Brave => "brave-search",
            Self::Serper => "serper-search",
            Self::Exa => "exa-search",
            Self::Tavily => "tavily-search",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    Responses,
    Messages,
    ChatCompletions,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    #[default]
    Bearer,
    Header,
    None,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capabilities {
    pub vision: bool,
    pub functions: bool,
    pub hosted_search: bool,
    pub vision_search: bool,
    pub vision_functions: bool,
}

/// Unknown fields are ignored: connections saved by earlier versions have `read_attachment`, the switch of
/// a tool that read long files in parts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tools {
    pub web_search: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_provider: Option<SearchProvider>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            web_search: true,
            search_provider: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub provider: Provider,
    pub dialect: Dialect,
    pub model: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub key_header: String,
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default = "enabled")]
    pub stream: bool,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub tools: Tools,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) credential: Option<String>,
}

const fn enabled() -> bool {
    true
}

impl Profile {
    pub fn endpoint(&self) -> Result<Url> {
        let operation: &[&str] = match self.dialect {
            Dialect::Responses => &["responses"],
            Dialect::Messages => &["messages"],
            Dialect::ChatCompletions => &["chat", "completions"],
        };
        self.operation_url(operation)
    }

    pub fn models_endpoint(&self) -> Result<Url> {
        self.operation_url(&["models"])
    }

    fn operation_url(&self, operation: &[&str]) -> Result<Url> {
        let mut url = self.base()?;
        url.path_segments_mut()
            .map_err(|_| Error::message("error.http_base"))?
            .pop_if_empty()
            .extend(operation);
        Ok(url)
    }

    fn base(&self) -> Result<Url> {
        let base = match self.provider {
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::Anthropic => "https://api.anthropic.com/v1",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
            Provider::Compatible => self.base_url.trim(),
        };
        let url = Url::parse(base).map_err(|_| Error::message("error.api_base"))?;
        if url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::message("error.api_base_parts"));
        }
        let loopback = match url.host() {
            Some(url::Host::Domain(domain)) => domain == "localhost",
            Some(url::Host::Ipv4(addr)) => addr.is_loopback(),
            Some(url::Host::Ipv6(addr)) => addr.is_loopback(),
            None => false,
        };
        if !(url.scheme() == "https"
            || (url.scheme() == "http" && (loopback || self.auth == Auth::None)))
        {
            return Err(Error::message("error.api_base_https"));
        }
        Ok(url)
    }

    pub fn normalize(&mut self) -> Result<()> {
        self.name = self.name.trim().to_owned();
        self.model = self.model.trim().to_owned();
        if self.name.is_empty()
            || self.name.len() > 96
            || self.model.is_empty()
            || self.model.len() > 256
        {
            return Err(Error::message("error.connection_required_fields"));
        }
        self.normalize_route()
    }

    pub(super) fn normalize_route(&mut self) -> Result<()> {
        match self.provider {
            Provider::OpenAi => self.dialect = Dialect::Responses,
            Provider::Anthropic => self.dialect = Dialect::Messages,
            Provider::OpenRouter => self.dialect = Dialect::ChatCompletions,
            Provider::Compatible if self.dialect == Dialect::Messages => {
                return Err(Error::message("error.dialect"));
            }
            Provider::Compatible => {}
        }
        if self.provider != Provider::Compatible {
            self.auth = Auth::Bearer;
            self.stream = true;
        }
        if !self.provider.supports_hosted_search() {
            self.capabilities.hosted_search = false;
            self.capabilities.vision_search = false;
        }
        if self.provider != Provider::Anthropic {
            self.workspace_id.clear();
        }
        self.workspace_id = self.workspace_id.trim().to_owned();
        if self.workspace_id.len() > 128 || self.workspace_id.contains(char::is_whitespace) {
            return Err(Error::message("error.workspace"));
        }
        if self.auth == Auth::Header {
            let header = self.key_header.trim().to_ascii_lowercase();
            let reserved_prefix = ["content-", "proxy-", "sec-", "x-forwarded-"]
                .iter()
                .any(|prefix| header.starts_with(prefix));
            if reserved_prefix
                || header.len() > 64
                || HeaderName::from_bytes(header.as_bytes()).is_err()
                || matches!(
                    header.as_str(),
                    "accept"
                        | "accept-encoding"
                        | "authorization"
                        | "connection"
                        | "cookie"
                        | "expect"
                        | "host"
                        | "keep-alive"
                        | "origin"
                        | "referer"
                        | "te"
                        | "trailer"
                        | "transfer-encoding"
                        | "upgrade"
                        | "user-agent"
                        | "x-http-method-override"
                )
            {
                return Err(Error::message("error.key_header"));
            }
            self.key_header = header;
        } else {
            self.key_header.clear();
        }
        self.base_url = self.base()?.as_str().trim_end_matches('/').to_owned();
        Ok(())
    }

    pub(super) fn binding(&self) -> (&str, Provider, Auth, &str, &str) {
        (
            &self.base_url,
            self.provider,
            self.auth,
            &self.key_header,
            &self.workspace_id,
        )
    }

    pub(super) fn credential_binding(&self) -> String {
        let material =
            serde_json::to_vec(&(&self.id, self.binding())).expect("profile binding serializes");
        sha256_hex(&material)
    }

    pub fn same_route(&self, other: &Self) -> bool {
        self.id == other.id
            && self.binding() == other.binding()
            && self.dialect == other.dialect
            && self.model == other.model
            && self.stream == other.stream
    }
}
