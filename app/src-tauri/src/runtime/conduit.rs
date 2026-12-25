//! Conduit's tools for the agents: the user's notes, tasks and skills, and what else they allow
//! there. An agent never sees the key: its tool is Slave's own program, and this passes on what it
//! may ask. What may be read or done is decided in Conduit, by the key.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;

use super::{Runtime, lock};

/// As the agents know it. Not just `conduit`: Codex may have one of that name from the user.
pub const SERVER: &str = "slave_conduit";
const SESSION: &str = "mcp-session-id";
/// A tool of Conduit may wait five minutes for something to happen.
const PATIENCE: Duration = Duration::from_secs(330);
/// What an agent has without the user's asking for all: each tool costs tokens in every chat.
const NOTES: [&str; 19] = [
    "briefing",
    "get",
    "note_list",
    "note_add",
    "note_update",
    "task_list",
    "task_add",
    "task_update",
    "summary_read",
    "summary_write",
    "skill_list",
    "skill_get",
    "source_list",
    "source_read",
    "web_search",
    "web_read",
    "web_check",
    "ask",
    "read_result",
];

#[derive(Serialize)]
pub struct State {
    /// The user gave a key.
    key: bool,
    /// How many tools an agent gets.
    tools: Option<usize>,
    problem: Option<String>,
}

/// One agent's connection.
struct Link {
    http: reqwest::Client,
    url: String,
    key: String,
    all: bool,
    folder: String,
    /// Whose files it may read besides the user's knowledge.
    chat: String,
    session: Mutex<Option<String>>,
    /// What the agent opened with, to open again when Conduit was started anew.
    opening: Mutex<Value>,
}

/// The answer to `id`: the body itself, or one of the events it consists of.
fn answer(body: &str, id: &Value) -> Option<Value> {
    let events = body.lines().filter_map(|line| line.strip_prefix("data:"));
    std::iter::once(body)
        .chain(events)
        .filter_map(|text| serde_json::from_str::<Value>(text).ok())
        .find(|message| message["id"] == *id)
}

impl Link {
    fn may(&self, tool: &str) -> bool {
        self.all || NOTES.contains(&tool)
    }

    fn session(&self) -> Option<String> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Nothing is there when the session is not known (any more).
    async fn post(&self, message: &Value) -> Result<Option<Value>, String> {
        let mut request = self
            .http
            .post(&self.url)
            .timeout(PATIENCE)
            .header(AUTHORIZATION, format!("Bearer {}", self.key))
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .body(message.to_string());
        if let Some(session) = self.session() {
            request = request.header(SESSION, session);
        }
        let response = request.send().await.map_err(|e| {
            if e.is_connect() {
                "Conduit is not open".to_owned()
            } else {
                format!("Conduit: {}", e.without_url())
            }
        })?;
        match response.status().as_u16() {
            401 | 403 => return Err("Conduit does not take Slave's key any more".into()),
            404 => return Ok(None),
            200..300 => {}
            status => return Err(format!("Conduit answered {status}")),
        }
        if let Some(session) = response.headers().get(SESSION).and_then(|s| s.to_str().ok()) {
            *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(session.into());
        }
        let body = response.text().await.map_err(|e| format!("Conduit: {}", e.without_url()))?;
        Ok(Some(answer(&body, &message["id"]).unwrap_or_default()))
    }

    async fn open(&self, params: &Value) -> Result<Value, String> {
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.opening.lock().unwrap_or_else(PoisonError::into_inner).clone_from(params);
        let mut params = params.clone();
        params["clientInfo"] = json!({ "name": "Slave", "version": env!("CARGO_PKG_VERSION") });
        let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params });
        let opened = self.post(&hello).await?.ok_or("there is no Conduit at this address")?;
        let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        self.post(&ready).await?;
        Ok(opened)
    }

    async fn ask(&self, method: &str, params: &Value) -> Result<Value, String> {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        if let Some(answer) = self.post(&message).await? {
            return Ok(answer);
        }
        let opening = self.opening.lock().unwrap_or_else(PoisonError::into_inner).clone();
        self.open(&opening).await?;
        self.post(&message).await?.ok_or_else(|| "Conduit does not know this session".into())
    }

    /// Conduit's own answer, whole: with its result or its error.
    async fn pass(&self, request: &Value) -> Result<Value, String> {
        let mut params = request["params"].clone();
        match request["method"].as_str().unwrap_or_default() {
            "initialize" => self.open(&params).await,
            "ping" => Ok(json!({ "result": {} })),
            "tools/list" => {
                let mut answer = self.ask("tools/list", &json!({})).await?;
                if let Some(tools) = answer["result"]["tools"].as_array_mut() {
                    tools.retain(|tool| tool["name"].as_str().is_some_and(|name| self.may(name)));
                }
                Ok(answer)
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default().to_owned();
                if !self.may(&name) {
                    return Err(format!("the user did not give you `{name}`"));
                }
                // Conduit reads the session as this project's
                if name == "briefing" && params["arguments"]["folder"].is_null() {
                    params["arguments"]["folder"] = json!(self.folder);
                }
                if name == "source_read" {
                    params["arguments"]["chat"] = json!(self.chat);
                }
                self.ask("tools/call", &params).await
            }
            other => Err(format!("unknown: {other}")),
        }
    }

    /// Conduit notes that the conversation is over.
    async fn close(&self) {
        let Some(session) = self.session() else { return };
        let request = self.http.delete(&self.url).timeout(Duration::from_secs(5));
        let request = request.header(AUTHORIZATION, format!("Bearer {}", self.key));
        let _ = request.header(SESSION, session).send().await;
    }
}

/// In a file that only the user may read; an empty one is taken away.
pub(super) fn keep_secret(path: &std::path::Path, key: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(failed(e)),
        _ if key.is_empty() => return Ok(()),
        _ => {}
    }
    let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path);
    file.and_then(|mut file| file.write_all(key.as_bytes())).map_err(failed)
}

impl Runtime {
    pub(super) fn conduit_key(&self) -> PathBuf {
        self.data.join("conduit-key")
    }

    /// Kept in a file that only the user may read, and no agent; empty takes it away.
    pub fn set_conduit_key(&self, key: &str) -> Result<(), String> {
        let key = key.trim();
        let key = key.strip_prefix("Bearer ").unwrap_or(key);
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("this is not a key of Conduit".into());
        }
        let path = self.conduit_key();
        // those at rest begin anew with the next message, with or without it
        self.free_memory();
        keep_secret(&path, key)
    }

    fn conduit_link(&self, chat: &str, folder: &str) -> Result<Link, String> {
        let config = self.config();
        let key = std::fs::read_to_string(self.conduit_key());
        // the key goes to this address and to no other it might point to
        let http =
            reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy();
        Ok(Link {
            http: http.build().map_err(|e| e.to_string())?,
            url: config.conduit.url.clone(),
            key: key.map_err(|_| "Slave has no key for Conduit yet")?,
            all: config.conduit.all,
            folder: folder.into(),
            chat: chat.into(),
            session: Mutex::default(),
            opening: Mutex::default(),
        })
    }

    /// Whether it can be reached, and what an agent would get.
    pub async fn conduit(&self) -> State {
        let look = async {
            let link = self.conduit_link("", "")?;
            let hello = json!({ "protocolVersion": "2025-06-18", "capabilities": {} });
            link.open(&hello).await?;
            let tools = link.pass(&json!({ "method": "tools/list" })).await;
            link.close().await;
            tools?["result"]["tools"].as_array().map(Vec::len).ok_or("no answer".to_owned())
        };
        let found: Result<usize, String> = look.await;
        State {
            key: self.conduit_key().exists(),
            tools: found.as_ref().ok().copied(),
            problem: found.err(),
        }
    }

    /// Whether Slave's own agent may read the user's notes. One that a
    /// service runs sends on what it reads, as the agents of others do.
    pub(super) fn notes_open(&self) -> bool {
        self.config().conduit.on && self.conduit_key().exists()
    }

    /// Whether the local model may look things up on the web in this folder.
    pub(super) fn web_open(&self, project: &str) -> Result<bool, String> {
        Ok(self.notes_open() && self.config().conduit.web && !self.offline(project)?)
    }

    /// Uses one of the few tools of Conduit a local agent has; it has no network itself.
    pub(super) async fn use_conduit(
        &self,
        chat: &str,
        name: &str,
        args: &Value,
    ) -> Result<String, String> {
        // looked at again each time: the folder may have been closed since
        let folder = lock(&self.store).chat(chat)?.project;
        let open = match name {
            "web_search" | "web_read" | "web_check" => self.web_open(&folder)?,
            "note_list" | "get" => self.notes_open(),
            _ => false,
        };
        if !open {
            return Err("this is closed to you here".into());
        }
        self.ask_conduit(chat, &folder, name, args).await
    }

    /// The user's own search, beside a chat: the same places the agents search.
    pub async fn search_web(&self, words: &str) -> Result<Value, String> {
        let found = self.ask_conduit("", "", "web_search", &json!({ "queries": [words] })).await?;
        let found: Option<Value> = serde_json::from_str(&found).ok();
        found
            .filter(|found| found["hits"].is_array())
            .ok_or_else(|| "Conduit gave no list of pages".into())
    }

    async fn ask_conduit(
        &self,
        chat: &str,
        folder: &str,
        name: &str,
        args: &Value,
    ) -> Result<String, String> {
        let link = self.conduit_link(chat, folder)?;
        link.open(&json!({ "protocolVersion": "2025-06-18", "capabilities": {} })).await?;
        let request =
            json!({ "method": "tools/call", "params": { "name": name, "arguments": args } });
        let answer = link.pass(&request).await;
        link.close().await;
        let answer = answer?;
        if let Some(problem) = answer["error"]["message"].as_str() {
            return Err(problem.into());
        }
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
        if result["isError"] == true { Err(text) } else { Ok(text) }
    }

    /// Passes on between an agent's tool and Conduit until the agent ends.
    pub(super) async fn serve_conduit(
        &self,
        chat: &str,
        mut lines: Lines<BufReader<OwnedReadHalf>>,
        mut to: OwnedWriteHalf,
    ) {
        let folder = lock(&self.store).chat(chat).map(|c| c.project).unwrap_or_default();
        let link = self.conduit_link(chat, &folder).map(Arc::new);
        let (answers, mut outbox) = mpsc::unbounded_channel::<Value>();
        let out = tokio::spawn(async move {
            while let Some(answer) = outbox.recv().await {
                if to.write_all(format!("{answer}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(request) = serde_json::from_str::<Value>(&line) else { continue };
            if request["id"].is_null() {
                continue;
            }
            let (link, answers) = (link.clone(), answers.clone());
            tokio::spawn(async move {
                let passed = match &link {
                    Ok(link) => link.pass(&request).await,
                    Err(e) => Err(e.clone()),
                };
                let method = request["method"].as_str().unwrap_or_default();
                let mut answer = match passed {
                    Ok(answer) => answer,
                    // read by the agent, which can tell the user
                    Err(e) if method == "tools/call" => json!({ "result":
                        { "content": [{ "type": "text", "text": e }], "isError": true } }),
                    // it goes on without, and knows why
                    Err(e) if method == "initialize" => json!({ "result": {
                        "protocolVersion": request["params"]["protocolVersion"],
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") },
                        "instructions": format!("The user's Conduit (notes, tasks) cannot be used \
now: {e}. Say so if the work needs it.") } }),
                    Err(_) if method == "tools/list" => json!({ "result": { "tools": [] } }),
                    Err(e) => json!({ "error": { "code": -32601, "message": e } }),
                };
                answer["jsonrpc"] = json!("2.0");
                answer["id"] = request["id"].clone();
                let _ = answers.send(answer);
            });
        }
        out.abort();
        if let Ok(link) = link {
            link.close().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_found_as_a_body_and_as_an_event() {
        let body = r#"{"jsonrpc":"2.0","id":1,"result":{"a":1}}"#;
        let events = format!(
            "data:\nid: 0\n\ndata: {{\"method\":\"x\"}}\n\nevent: message\ndata: {body}\n\n"
        );

        for text in [body, events.as_str()] {
            assert_eq!(answer(text, &json!(1)).unwrap()["result"]["a"], 1);
        }
        assert!(answer(body, &json!(2)).is_none());
    }
}
