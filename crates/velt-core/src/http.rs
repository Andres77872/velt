use crate::{Error, Result};
use futures_util::StreamExt;
use reqwest::{Client, RequestBuilder, Response, header};
use serde_json::Value;
use std::time::Duration;
use url::Url;

pub fn client() -> Result<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Error::message("error.network_start"))
}

pub fn safe_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && raw.len() < 4096)
        .then(|| url.to_string())
}

pub(crate) fn secret_header(
    builder: RequestBuilder,
    name: &str,
    value: &str,
) -> Result<RequestBuilder> {
    let mut value =
        header::HeaderValue::from_str(value).map_err(|_| Error::message("error.key_characters"))?;
    value.set_sensitive(true);
    let name = header::HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| Error::message("error.key_header_invalid"))?;
    Ok(builder.header(name, value))
}

pub(crate) async fn send_raw(request: RequestBuilder) -> Result<Response> {
    #[cfg(test)]
    let response = match mock_http::respond(&request) {
        Some(response) => Ok(response),
        None => request.send().await,
    };
    #[cfg(not(test))]
    let response = request.send().await;
    response.map_err(|error| {
        Error::message(if error.is_timeout() {
            "error.network_timeout"
        } else {
            "error.network_connect"
        })
    })
}

pub(crate) fn status_error(response: &Response) -> Error {
    let code = response.status().as_u16();
    let key = match code {
        300..=399 => "error.http_redirect",
        401 | 403 => "error.http_auth",
        402 => "error.http_credits",
        404 => "error.http_not_found",
        429 => {
            if let Some(seconds) = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u32>().ok())
            {
                return Error::message("error.http_rate_delay")
                    .with("status", code)
                    .with("seconds", seconds);
            }
            "error.http_rate"
        }
        400 | 422 => "error.http_parameters",
        500..=599 => "error.http_service",
        _ => "error.http_rejected",
    };
    Error::message(key).with("status", code)
}

pub(crate) async fn send(request: RequestBuilder) -> Result<Response> {
    let response = send_raw(request).await?;
    if response.status().is_success() {
        return Ok(response);
    }
    Err(status_error(&response))
}

pub(crate) async fn read_json(response: Response, max_bytes: usize) -> Result<Value> {
    let mut read = response.bytes_stream();
    let mut buffer = vec![];
    while let Some(chunk) = read.next().await {
        let chunk = chunk.map_err(|_| Error::message("error.response_interrupted"))?;
        if buffer.len() + chunk.len() > max_bytes {
            return Err(Error::message("error.response_too_large"));
        }
        buffer.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buffer).map_err(|_| Error::message("error.response_json"))
}

#[cfg(test)]
pub(crate) mod mock_http {
    use reqwest::{Request, RequestBuilder, Response};
    use std::{cell::RefCell, collections::VecDeque};

    struct Fixture {
        responses: VecDeque<(&'static str, u16, &'static str)>,
        requests: Vec<Request>,
    }

    thread_local! {
        static FIXTURE: RefCell<Option<Fixture>> = const { RefCell::new(None) };
    }

    pub(crate) fn install(responses: &[(&'static str, &'static str)]) {
        let with_status: Vec<_> = responses
            .iter()
            .map(|&(url, body)| (url, 200u16, body))
            .collect();
        install_with_status(&with_status);
    }

    pub(crate) fn install_with_status(responses: &[(&'static str, u16, &'static str)]) {
        FIXTURE.with_borrow_mut(|slot| {
            assert!(slot.is_none());
            *slot = Some(Fixture {
                responses: responses.iter().copied().collect(),
                requests: Vec::new(),
            });
        });
    }

    pub(super) fn respond(builder: &RequestBuilder) -> Option<Response> {
        FIXTURE.with_borrow_mut(|slot| {
            let fixture = slot.as_mut()?;
            let request = builder.try_clone().unwrap().build().unwrap();
            let (url, status, body) = fixture.responses.pop_front().expect("unexpected request");
            assert_eq!(request.url().as_str(), url);
            fixture.requests.push(request);
            let resp = http::Response::builder()
                .status(status)
                .body(body)
                .expect("valid mock response");
            Some(resp.into())
        })
    }

    pub(crate) fn pending() -> usize {
        FIXTURE.with_borrow(|slot| slot.as_ref().map_or(0, |fixture| fixture.responses.len()))
    }

    pub(crate) fn take_requests() -> Vec<Request> {
        FIXTURE.with_borrow_mut(|slot| {
            let fixture = slot.take().expect("fixture installed");
            assert!(fixture.responses.is_empty(), "expected requests missing");
            fixture.requests
        })
    }
}
