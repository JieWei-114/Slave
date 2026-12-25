//! Sends to the user's connections what an agent asks for, if the user allows it: within the
//! limits they set, and each thing that changes something only after their yes. Nothing is sent
//! twice: when it is not known whether something arrived, that is said, and left to them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::sync::oneshot;

use super::hands::as_data;
use super::{Runtime, lock, now};
use crate::connections::{self, Action, Connection, Kind, Mode, Ready};
use crate::store::{Send, Sent};
use crate::types::{Action as Did, Item, Tool, ToolStatus};

/// After this a yes comes too late: what it is about may have changed.
const WAIT: Duration = Duration::from_secs(600);
const PATIENCE: Duration = Duration::from_secs(30);
/// Of an answer, in bytes read and in characters given to the agent.
const MOST_READ: usize = 5 << 20;
const MOST_TOLD: usize = 20_000;

/// Told to the agent, and kept in the chat, wherever that is so.
pub const UNKNOWN: &str = "It is NOT KNOWN whether it was done. Look there first; do not send it \
again without that.";

/// How a request ended.
enum End {
    Answer(u16, String),
    /// It did not leave this machine.
    NotSent(String),
    /// It may have arrived.
    Unknown(String),
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{} … (cut)", &text[..end]),
        None => text.into(),
    }
}

/// Signs that are not seen are shown.
pub(super) fn visible(given: &str) -> String {
    let unseen = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let mut text = String::new();
    for c in given.chars() {
        if unseen(c) {
            text += &format!("\\u{{{:x}}}", u32::from(c));
        } else {
            text.push(c);
        }
    }
    text
}

/// As the user reads it before they say yes: each value on a line of its own, in quotes, so that
/// a text cannot look like another value.
fn shown(to: &Connection, action: &Action, values: &Map<String, Value>) -> String {
    let mut text = format!("{}: {} ({} {})", to.name, action.name, action.method, action.path);
    for value in &action.values {
        let given = values.get(&value.name).map_or("(left out)".into(), Value::to_string);
        text += &format!("\n{}: {}", value.name, visible(&given));
    }
    text
}

/// The answer without the key, should the other side repeat it.
pub(super) fn without_key(text: &str, headers: &[(String, String)]) -> String {
    let parts =
        headers.iter().flat_map(|(_, key)| std::iter::once(key.as_str()).chain(key.split(' ')));
    parts.filter(|part| part.len() >= 6).fold(text.into(), |text, part| text.replace(part, "(key)"))
}

/// Whether the day's limits leave room for this one.
fn room(
    to: &Connection,
    action: &Action,
    values: &Map<String, Value>,
    today: &[Send],
) -> Result<(), String> {
    let practice = to.mode == Mode::Practice;
    let counted =
        today.iter().filter(|s| s.state.counts() && (s.state == Sent::Practised) == practice);
    let counted: Vec<_> = counted.collect();
    if counted.len() >= to.per_day as usize {
        return Err(format!(
            "the user allows {} a day for {}, and they are used",
            to.per_day, to.name
        ));
    }
    for value in action.values.iter().filter(|v| v.kind == Kind::Number) {
        let (Some(day), Some(this)) = (value.day, values.get(&value.name).and_then(Value::as_f64))
        else {
            continue;
        };
        let same = counted.iter().filter(|s| s.action == action.name);
        let used: f64 = same.filter_map(|s| s.given[&value.name].as_f64()).sum();
        if used + this > day {
            return Err(format!(
                "`{}`: {used} of the {day} the user allows a day are used, so {this} is too much",
                value.name
            ));
        }
    }
    Ok(())
}

/// The name an agent's key goes by, which no connection has: their ids are UUIDs.
fn agent_file(agent: &str) -> String {
    format!("agent-{agent}")
}

impl Runtime {
    pub(super) fn keys(&self) -> PathBuf {
        self.data.join("keys")
    }

    pub fn connections(&self) -> Result<Vec<Connection>, String> {
        Ok(lock(&self.store).setting("connections")?.unwrap_or_default())
    }

    /// What agents wanted to send there, the latest first.
    pub fn sends(&self, connection: &str) -> Result<Vec<Send>, String> {
        lock(&self.store).sends(connection, false, 200)
    }

    /// Those that have a key.
    pub fn with_key(&self) -> Result<Vec<String>, String> {
        let mut all: Vec<String> = self.connections()?.into_iter().map(|c| c.id).collect();
        all.retain(|id| self.keys().join(id).exists());
        Ok(all)
    }

    pub fn set_connections(&self, all: Vec<Connection>) -> Result<Vec<Connection>, String> {
        let all = connections::checked(all)?;
        let old = self.connections()?;
        let gone = |id: &String| all.iter().all(|c| c.id != *id);
        let watches = self.watches()?;
        if let Some(watch) =
            watches.iter().find(|w| !w.connection.is_empty() && gone(&w.connection))
        {
            return Err(format!("\"{}\" in Watch still uses this connection", watch.name));
        }
        lock(&self.store).set_setting("connections", &all)?;
        for one in old.iter().filter(|c| gone(&c.id)) {
            let _ = std::fs::remove_file(self.keys().join(&one.id));
        }
        // agents at rest begin anew, with the tools as they are now
        self.end_idle();
        Ok(all)
    }

    /// Kept in a file that only the user may read, and no agent; empty takes it away.
    pub fn set_key(&self, connection: &str, key: &str) -> Result<(), String> {
        let config = self.config();
        let agent = config.agents.iter().find(|a| agent_file(&a.id) == connection);
        if agent.is_none() && !self.connections()?.iter().any(|c| c.id == connection) {
            return Err("save it first".into());
        }
        let key = key.trim();
        if reqwest::header::HeaderValue::from_str(key).is_err() {
            return Err("a key has no line breaks or other signs of that kind".into());
        }
        let keys = self.keys();
        std::fs::create_dir_all(&keys).map_err(|e| format!("{}: {e}", keys.display()))?;
        match agent {
            // with the address it is for: it must not follow the agent to another
            Some(agent) if !key.is_empty() => {
                let key = format!("{}\n{key}", agent.address);
                super::conduit::keep_secret(&keys.join(connection), &key)
            }
            _ => super::conduit::keep_secret(&keys.join(connection), key),
        }
    }

    /// Where the key is that the service of this agent is asked with.
    pub(super) fn agent_key(&self, agent: &str) -> PathBuf {
        self.keys().join(agent_file(agent))
    }

    pub(super) fn forget_agent_key(&self, agent: &str) {
        let _ = std::fs::remove_file(self.agent_key(agent));
    }

    /// The agents that have a key.
    pub fn agents_with_key(&self) -> Vec<String> {
        let config = self.config();
        let has = |a: &&crate::config::Agent| {
            super::relay::key_for(&a.address, &self.agent_key(&a.id)).is_some()
        };
        config.agents.iter().filter(has).map(|a| a.id.clone()).collect()
    }

    /// The headers a request to this connection carries.
    pub(super) fn signed(&self, to: &Connection) -> Result<Vec<(String, String)>, String> {
        if to.header.is_empty() {
            return Ok(vec![]);
        }
        let key = std::fs::read_to_string(self.keys().join(&to.id));
        let key = key.map_err(|_| format!("{} has no key yet (Connections)", to.name))?;
        Ok(vec![(to.header.clone(), key)])
    }

    /// Does what an agent asks of a connection, as far as the user allows.
    pub(super) async fn reach(
        self: &Arc<Self>,
        chat: &str,
        to: &Connection,
        action: &Action,
        args: &Value,
    ) -> Result<String, String> {
        let what = format!("{}: {}", to.name, action.name);
        let checked = action.check(args).and_then(|v| action.ready(to, &v).map(|ready| (v, ready)));
        let (values, ready) = match checked {
            Ok(checked) => checked,
            Err(e) => return self.with_card(chat, &what, args, Err(e)),
        };
        if !action.changes {
            let done = match self.request(to, &ready).await {
                End::Answer(status, text) if (200..300).contains(&status) => {
                    Ok(as_data(&to.name, &cut(&text, MOST_TOLD)))
                }
                End::Answer(status, text) => {
                    Err(format!("{} answered {status}: {}", to.name, cut(&text, 2_000)))
                }
                End::NotSent(e) | End::Unknown(e) => Err(e),
            };
            return self.with_card(chat, &what, args, done);
        }
        let send = match self.write_down(chat, to, action, &values) {
            Ok(send) => send,
            Err(e) => return self.with_card(chat, &what, args, Err(e)),
        };
        if send.state == Sent::Practised {
            let done = Ok(format!(
                "PRACTICE: this was checked and written down as number {}, and NOT sent. Nothing \
happened at {}.",
                &send.id[..8],
                to.name
            ));
            return self.with_card(chat, &format!("Practice, not sent. {what}"), args, done);
        }
        // goes on by itself: were it left when the agent goes away, nobody would learn how it went
        let (runtime, chat, to, action) =
            (self.clone(), chat.to_owned(), to.clone(), action.clone());
        let sent = tokio::spawn(async move {
            runtime.ask_and_send(&chat, &to, &action, &values, &ready, &send).await
        });
        sent.await.map_err(|e| e.to_string())?
    }

    /// Takes the room it needs of the day's limits, so two at once cannot both have the last of it.
    fn write_down(
        &self,
        chat: &str,
        to: &Connection,
        action: &Action,
        values: &Map<String, Value>,
    ) -> Result<Send, String> {
        let store = lock(&self.store);
        let state = match to.mode {
            Mode::Read => return Err(format!("the user has closed {} for sending", to.name)),
            Mode::Practice => Sent::Practised,
            Mode::Real => Sent::Asked,
        };
        room(to, action, values, &store.sends(&to.id, true, 10_000)?)?;
        let agent = store.chat(chat)?.agent;
        let config = self.config();
        let send = Send {
            id: uuid::Uuid::new_v4().to_string(),
            at: now(),
            connection: to.id.clone(),
            action: action.name.clone(),
            chat: chat.into(),
            who: config.agent(&agent).map_or(agent, |a| a.name.clone()),
            given: Value::Object(values.clone()),
            state,
            answer: String::new(),
        };
        store.add_send(&send)?;
        Ok(send)
    }

    async fn ask_and_send(
        self: &Arc<Self>,
        chat: &str,
        to: &Connection,
        action: &Action,
        values: &Map<String, Value>,
        ready: &Ready,
        send: &Send,
    ) -> Result<String, String> {
        let approval = format!("send:{}", send.id);
        let card = |status, output: Option<String>| {
            let tool = Tool {
                action: Did::Send,
                target: shown(to, action, values),
                diff: None,
                output,
                status,
                approval: (status == ToolStatus::Waiting).then(|| approval.clone()),
            };
            self.show(chat, Item::tool(send.id.clone(), tool));
        };
        let end = |state: Sent, status, told: String| {
            // the agent hears how it went, whatever becomes of the record
            if let Err(e) = lock(&self.store).set_send(&send.id, state, &cut(&told, MOST_TOLD)) {
                eprintln!("{}: not written down: {e}", to.name);
            }
            card(status, Some(told.clone()));
            if state == Sent::Done { Ok(told) } else { Err(told) }
        };
        let refused =
            |why: String| end(Sent::Refused, ToolStatus::Denied, format!("NOT sent: {why}"));
        let Some(turn) = self.still(chat) else { return refused("the user stopped this".into()) };
        let headers = match self.signed(to) {
            Ok(headers) => headers,
            Err(e) => return refused(e),
        };
        let (sender, answered) = oneshot::channel();
        lock(&self.sending).insert(approval.clone(), (chat.into(), sender));
        card(ToolStatus::Waiting, None);
        let yes = self.yes(chat, turn, answered).await;
        lock(&self.sending).remove(&approval);
        if let Err(why) = yes {
            return refused(why);
        }
        // what the user said yes to is what was shown: another limit, key or address is another
        // question
        let now_as =
            self.connections().ok().and_then(|all| all.into_iter().find(|c| c.id == to.id));
        if now_as.as_ref() != Some(to) || self.signed(to).ok().as_ref() != Some(&headers) {
            return refused("the connection was changed in the meantime".into());
        }
        // written down before it is done: what cannot be written down is not done
        if let Err(e) = self.take_room(to, action, values, &send.id) {
            return refused(e);
        }
        card(ToolStatus::Running, None);
        let name = &to.name;
        let ended = match self.request(to, ready).await {
            End::Answer(status, text) if (200..300).contains(&status) => {
                return end(Sent::Done, ToolStatus::Done, as_data(name, &cut(&text, MOST_TOLD)));
            }
            // it may have been done all the same: led on to what was made, too slow, there already
            End::Answer(status, text)
                if !(400..500).contains(&status) || matches!(status, 408 | 409) =>
            {
                format!(
                    "{name} answered {status}. {UNKNOWN}\n{}",
                    as_data(name, &cut(&text, 2_000))
                )
            }
            End::Answer(status, text) => {
                let told = format!(
                    "{name} refused it with {status}.\n{}",
                    as_data(name, &cut(&text, 2_000))
                );
                return end(Sent::Failed, ToolStatus::Failed, told);
            }
            End::NotSent(e) => {
                return end(Sent::Failed, ToolStatus::Failed, format!("NOT sent: {e}"));
            }
            End::Unknown(e) => format!("{e}. {UNKNOWN}"),
        };
        end(Sent::Unknown, ToolStatus::Failed, ended)
    }

    /// It counts on the day it is sent, which may be another than the one it was asked on.
    fn take_room(
        &self,
        to: &Connection,
        action: &Action,
        values: &Map<String, Value>,
        id: &str,
    ) -> Result<(), String> {
        let store = lock(&self.store);
        let mut today = store.sends(&to.id, true, 10_000)?;
        today.retain(|other| other.id != id);
        room(to, action, values, &today)?;
        store.sending(id, now())
    }

    /// Waits for the user, for as long as the agent does.
    pub(super) async fn yes(
        &self,
        chat: &str,
        turn: u64,
        mut answered: oneshot::Receiver<bool>,
    ) -> Result<(), String> {
        let late = tokio::time::sleep(WAIT);
        tokio::pin!(late);
        loop {
            tokio::select! {
                answer = &mut answered => return match answer {
                    Ok(true) => Ok(()),
                    _ => Err("the user did not allow it".into()),
                },
                () = &mut late => {
                    return Err(format!("nobody said yes within {} minutes", WAIT.as_secs() / 60));
                }
                () = tokio::time::sleep(Duration::from_millis(500)) => {
                    if self.turn(chat) != Some(turn) {
                        return Err("stopped".into());
                    }
                }
            }
        }
    }

    async fn request(&self, to: &Connection, ready: &Ready) -> End {
        let headers = match self.signed(to) {
            Ok(headers) => headers,
            Err(e) => return End::NotSent(e),
        };
        // the key goes to this address and to no other it might point to
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build();
        let http = match http {
            Ok(http) => http,
            Err(e) => return End::NotSent(e.to_string()),
        };
        let mut request = http.request(ready.method.clone(), ready.url.clone()).timeout(PATIENCE);
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        request = request.header("accept", "application/json");
        if let Some(body) = &ready.body {
            request = request.header("content-type", "application/json").body(body.to_string());
        }
        let answer = match request.send().await {
            Ok(answer) => answer,
            Err(e) if e.is_connect() || e.is_builder() => {
                return End::NotSent(format!("{} cannot be reached", to.name));
            }
            Err(e) => return End::Unknown(format!("{}: {}", to.name, e.without_url())),
        };
        let status = answer.status().as_u16();
        match whole(answer, MOST_READ).await {
            Ok(text) => End::Answer(status, without_key(&text, &headers)),
            // it did answer: that much is known
            Err(_) => End::Answer(status, String::new()),
        }
    }
}

/// The text of an answer, if it is no longer than this many bytes.
pub(super) async fn whole(mut answer: reqwest::Response, most: usize) -> Result<String, String> {
    let mut bytes = vec![];
    while let Some(part) = answer.chunk().await.map_err(|e| e.without_url().to_string())? {
        bytes.extend_from_slice(&part);
        if bytes.len() > most {
            return Err(format!("it is larger than {} MB", most >> 20));
        }
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
