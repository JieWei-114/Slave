//! What stands between an agent that is kept off the network and the AI service that answers for
//! it: it listens on this machine, and sends what it is given to that one address with the user's
//! key. The agent sees neither the key nor any other address.

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};

use super::connect::without_key;

/// The header by which the relay knows its own agent: whoever else is on this Mac must not spend
/// the user's money.
pub const PASS: &str = "x-slave-pass";

pub struct Relay {
    pub port: u16,
    pub pass: String,
    serving: tokio::task::JoinHandle<()>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

#[derive(Clone)]
struct To {
    client: reqwest::Client,
    url: String,
    /// Looked at each time: the user may write another.
    key: PathBuf,
    pass: String,
}

/// The address of a service as the user wrote it: https, or a server on this Mac.
pub fn address(text: &str) -> Result<String, String> {
    let wrong = "its address begins with https:// (or http://localhost), such as \
                 https://openrouter.ai/api/v1, and holds no key";
    let url = reqwest::Url::parse(text.trim()).map_err(|_| wrong)?;
    let here = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    let bare = url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !bare || !(url.scheme() == "https" || (url.scheme() == "http" && here)) {
        return Err(wrong.into());
    }
    let url = url.as_str().trim_end_matches('/');
    Ok(url.strip_suffix("/chat/completions").unwrap_or(url).to_owned())
}

/// The key in this file, if it was given for this address.
pub fn key_for(address: &str, file: &Path) -> Option<String> {
    let kept = std::fs::read_to_string(file).ok()?;
    let (its, key) = kept.split_once('\n')?;
    (its == address).then(|| key.to_owned())
}

impl Relay {
    pub async fn open(address: &str, key: PathBuf) -> Result<Self, String> {
        // sent on to nowhere else: the key is for this address
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            // between two pieces of an answer: some think for long before the first
            .read_timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| e.to_string())?;
        let pass = uuid::Uuid::new_v4().to_string();
        let to = To { client, url: format!("{address}/chat/completions"), key, pass: pass.clone() };
        let router = Router::new()
            .route("/health", get(|| async { "ok" }))
            .route("/v1/chat/completions", post(send))
            .layer(DefaultBodyLimit::max(32 << 20))
            .with_state(to);
        let failed = |e: std::io::Error| e.to_string();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let serving = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self { port, pass, serving })
    }
}

fn without_count(body: &[u8]) -> Option<Bytes> {
    let mut asked: serde_json::Value = serde_json::from_slice(body).ok()?;
    asked.as_object_mut()?.remove("stream_options")?;
    Some(asked.to_string().into())
}

async fn send(State(to): State<To>, headers: HeaderMap, body: Bytes) -> Response {
    if headers.get(PASS).and_then(|v| v.to_str().ok()) != Some(&*to.pass) {
        return (StatusCode::UNAUTHORIZED, "not for you").into_response();
    }
    let address = to.url.trim_end_matches("/chat/completions");
    let key = key_for(address, &to.key);
    let signed = key.map(|key| ("authorization".to_owned(), format!("Bearer {key}")));
    let signed: Vec<_> = signed.into_iter().collect();
    let ask = |body: Bytes| {
        let ask = to.client.post(&to.url).header(header::CONTENT_TYPE, "application/json");
        signed.iter().fold(ask, |ask, (name, value)| ask.header(name, value)).body(body).send()
    };
    let mut answer = ask(body.clone()).await;
    // not all know this one, which asks for the count of tokens; those refuse the whole
    if let Ok(refused) = &answer
        && matches!(refused.status().as_u16(), 400 | 422)
        && let Some(less) = without_count(&body)
    {
        answer = ask(less).await;
    }
    let answer = match answer {
        Ok(answer) => answer,
        Err(e) => {
            let why = without_key(&e.to_string(), &signed);
            return (StatusCode::BAD_GATEWAY, format!("no answer: {why}")).into_response();
        }
    };
    let status = answer.status();
    if status.is_success() {
        return Body::from_stream(answer.bytes_stream()).into_response();
    }
    let said = without_key(&answer.text().await.unwrap_or_default(), &signed);
    let said: String = said.chars().take(600).collect();
    let said = match status.as_u16() {
        401 | 403 => format!("the key was refused (Team, Agents). {said}"),
        402 | 429 => format!("its limit is reached, or there is nothing left to spend. {said}"),
        300..=399 => "it sends elsewhere; write the address it really has (Team, Agents)".into(),
        _ => said,
    };
    (status, said).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_goes_only_where_nobody_can_read_along() {
        for (given, right) in [
            ("https://openrouter.ai/api/v1/", Some("https://openrouter.ai/api/v1")),
            ("http://localhost:11434/v1", Some("http://localhost:11434/v1")),
            ("https://a.test/v1/chat/completions", Some("https://a.test/v1")),
            ("http://a.test/v1", None),
            ("http://localhost.a.test/v1", None),
            ("https://me:secret@a.test/v1", None),
            ("https://a.test/v1?key=secret", None),
            ("https://a.test/v1#x", None),
        ] {
            assert_eq!(address(given).ok().as_deref(), right, "{given}");
        }
    }
}
