//! Tools the user adds: programs that speak MCP, such as a browser or the documentation of
//! libraries. Slave starts one beside each agent that uses it and stands between the two, so it is
//! the same for every agent: what would change something waits for the user's yes, and each use is
//! shown in the chat. One that is off is not started, and takes no room in any conversation.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use super::connect::visible;
use super::{Held, Runtime, find, lock};
use crate::config::{AgentKind, Extra};
use crate::lock as offline_lock;
use crate::types::{Action, Item, Tool, ToolStatus};

/// An agent knows each as this and its id.
pub const PREFIX: &str = "tool_";
/// The first start gets the program from the internet.
const FIRST: Duration = Duration::from_secs(120);
const MOST_SHOWN: usize = 6_000;
/// A picture of a page is a few million letters.
const LONGEST: u64 = 64 * 1024 * 1024;
/// So many messages wait for one side to read them, then the other side waits.
const QUEUE: usize = 64;
/// Time to close what it opened, once nobody talks to it any more.
const LAST: Duration = Duration::from_secs(2);
/// What a program is told of Slave's surroundings: a key that is set there is not its business.
const TOLD: [&str; 14] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "NODE_EXTRA_CA_CERTS",
];

/// What a tool offers, and the room it takes.
#[derive(Serialize)]
pub struct Offer {
    tools: Vec<OfferedTool>,
    /// About how many tokens of each conversation.
    tokens: usize,
}

#[derive(Serialize)]
struct OfferedTool {
    name: String,
    about: String,
    /// It says of itself that it changes nothing.
    reads: bool,
}

struct Program {
    child: Child,
    to: Option<ChildStdin>,
    lines: Input<ChildStdout>,
    /// Ends it with all it started, also when Slave is closed.
    _held: Held,
}

/// Lines, none of them without end. What was read of one stays when the wait for it is given up.
struct Input<R> {
    from: BufReader<R>,
    kept: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Input<R> {
    fn new(from: BufReader<R>) -> Self {
        Self { from, kept: vec![] }
    }

    async fn next(&mut self) -> Option<String> {
        let left = LONGEST.saturating_sub(self.kept.len() as u64);
        (&mut self.from).take(left).read_until(b'\n', &mut self.kept).await.ok()?;
        let line = std::mem::take(&mut self.kept);
        line.ends_with(b"\n").then(|| String::from_utf8_lossy(&line).into_owned())
    }
}

/// A message as it is understood here, and nothing besides: only this is passed on, so the other
/// side cannot read something else in it. One line holds one message.
fn message(line: &str) -> Option<Value> {
    let mut said: Value = serde_json::from_str(line).ok()?;
    let known = ["jsonrpc", "id", "method", "params", "result", "error"];
    said.as_object_mut()?.retain(|name, _| known.contains(&name.as_str()));
    if said["method"] == "tools/call" {
        let known = ["name", "arguments", "_meta"];
        said["params"].as_object_mut()?.retain(|name, _| known.contains(&name.as_str()));
        let args = &said["params"]["arguments"];
        // what cannot be shown is not asked for
        if said["id"].is_null()
            || !said["params"]["name"].is_string()
            || !(args.is_null() || args.is_object())
        {
            return None;
        }
    }
    Some(said)
}

fn reads(tool: &Value) -> bool {
    tool["annotations"]["readOnlyHint"] == true
}

/// Which tools change nothing, as the latest list says. One that is there twice must say so twice.
fn learn(changes_nothing: &mut HashSet<String>, tools: &[Value]) {
    let named = |only: bool| {
        tools.iter().filter(move |t| reads(t) == only).filter_map(|t| t["name"].as_str())
    };
    changes_nothing.extend(named(true).map(str::to_owned));
    for name in named(false) {
        changes_nothing.remove(name);
    }
}

fn answer(id: &Value, text: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": {
        "content": [{ "type": "text", "text": text }], "isError": true } })
    .to_string()
}

/// What is shown of an answer: its words, and that there was a picture.
fn words(result: &Value) -> String {
    let parts = result["content"].as_array().into_iter().flatten();
    let text: Vec<&str> =
        parts.map(|part| part["text"].as_str().unwrap_or("(a picture or a file)")).collect();
    let text = text.join("\n");
    match text.char_indices().nth(MOST_SHOWN) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// The messages to a program or an agent, one a line.
fn writer<W>(mut to: W) -> mpsc::Sender<String>
where
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (sender, mut lines) = mpsc::channel::<String>(QUEUE);
    tokio::spawn(async move {
        while let Some(line) = lines.recv().await {
            if to.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                break;
            }
        }
    });
    sender
}

impl Runtime {
    async fn program(&self, extra: &Extra, project: &str) -> Result<Program, String> {
        let parts = shlex::split(&extra.command).unwrap_or_default();
        let path = self.path().await.clone();
        let (name, args) = parts.split_first().ok_or("it has no command")?;
        let program =
            find(name, &path).ok_or_else(|| format!("{name} is not installed on this Mac"))?;
        // what it leaves behind stays out of the project
        let folder = self.data.join("tools").join(&extra.id);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut command = if extra.own_lock() {
            Command::new(program)
        } else {
            let closed = self.closed_to(AgentKind::ClaudeCli, false)?;
            let mut command = Command::new(offline_lock::PROGRAM);
            command.arg("-p").arg(offline_lock::open_but(&closed)?).arg(program);
            command
        };
        let told = TOLD.iter().filter_map(|name| Some((name, std::env::var_os(name)?)));
        command
            .args(args.iter().map(|arg| arg.replace("{project}", project)))
            .current_dir(folder)
            .env_clear()
            .envs(told)
            .env("PATH", path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0);
        let mut child = command.spawn().map_err(|e| format!("{name} did not start: {e}"))?;
        let held = self.programs.hold(&child);
        let to = child.stdin.take();
        let from = child.stdout.take().ok_or("no way out")?;
        Ok(Program { child, to, lines: Input::new(BufReader::new(from)), _held: held })
    }

    /// Starts a tool once, to see that it works and what it offers.
    pub async fn try_extra(&self, extra: &Extra) -> Result<Offer, String> {
        let extra = extra.clone().checked()?;
        let mut program = self.program(&extra, "").await?;
        let mut to = program.to.take().ok_or("no way in")?;
        let look = async {
            let mut ask = async |id: u32, method: &str, params: Value| {
                let asked =
                    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
                let hello = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
                let first = if id == 1 { String::new() } else { format!("{hello}\n") };
                let sent = to.write_all(format!("{first}{asked}\n").as_bytes()).await;
                sent.map_err(|_| "it ended at once: is the command right?")?;
                while let Some(line) = program.lines.next().await {
                    let Ok(said) = serde_json::from_str::<Value>(&line) else { continue };
                    if said["id"] == id && said["method"].is_null() {
                        let wrong = said["error"]["message"].as_str().map(str::to_owned);
                        return wrong.map_or_else(|| Ok(said["result"].clone()), Err);
                    }
                }
                Err("it ended without an answer: is the command right?".to_owned())
            };
            ask(
                1,
                "initialize",
                json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": { "name": "Slave", "version": env!("CARGO_PKG_VERSION") } }),
            )
            .await?;
            ask(2, "tools/list", json!({})).await
        };
        let late = |_| format!("it did not answer within {} seconds", FIRST.as_secs());
        let list = tokio::time::timeout(FIRST, look).await.map_err(late)??;
        let list = list["tools"].as_array().cloned().unwrap_or_default();
        if list.is_empty() {
            return Err("it offers no tools".into());
        }
        let tools = list.iter().map(|tool| OfferedTool {
            name: tool["name"].as_str().unwrap_or_default().into(),
            about: tool["description"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .into(),
            reads: reads(tool),
        });
        // two and a half letters a token: names and brackets take more than words do
        Ok(Offer { tools: tools.collect(), tokens: json!(list).to_string().len() * 2 / 5 })
    }

    /// Passes on between an agent and a tool until the agent ends.
    pub(super) async fn serve_extra(
        self: &Arc<Self>,
        chat: &str,
        id: &str,
        lines: Lines<BufReader<OwnedReadHalf>>,
        to: OwnedWriteHalf,
    ) {
        let config = self.config();
        let Some(extra) = config.tools.iter().find(|t| t.id == id && t.on) else { return };
        let project = lock(&self.store).chat(chat).map(|c| c.project).unwrap_or_default();
        let agent = writer(to);
        let mut program = match self.program(extra, &project).await {
            Ok(program) => program,
            Err(e) => {
                let card = Card::new(&extra.name, "did not start", &Value::Null);
                self.show(chat, card.item(ToolStatus::Failed, Some(e), None));
                return;
            }
        };
        let Some(to) = program.to.take() else { return };
        let tool = writer(to);
        // its folder, and not the project: what "only looks" may still write a file where it is
        let folder = self.data.join("tools").join(id);
        let folder = reqwest::Url::from_file_path(folder).map(String::from).unwrap_or_default();
        let mut lines = Input::new(lines.into_inner());
        let mut changes_nothing = HashSet::new();
        let mut open: HashMap<String, Card> = HashMap::new();
        // answered here already: what the tool still says of them is too late
        let mut over = HashSet::new();
        let mut asking = JoinSet::new();
        let mut look = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                line = lines.next() => {
                    let Some(line) = line else { break };
                    let Some(said) = message(&line) else { continue };
                    if said["method"] != "tools/call" {
                        if said["method"] == "notifications/cancelled" {
                            let id = said["params"]["requestId"].to_string();
                            if let Some(card) = open.remove(&id) {
                                self.show(chat, card.item(ToolStatus::Failed, Some(STOPPED.into()), None));
                                over.insert(id);
                            }
                        }
                        let _ = tool.send(said.to_string()).await;
                        continue;
                    }
                    let id = said["id"].to_string();
                    let name = said["params"]["name"].as_str().unwrap_or_default().to_owned();
                    let mut card = Card::new(&extra.name, &name, &said["params"]["arguments"]);
                    let turn = self.still(chat);
                    let (Some(turn), false) = (turn, open.contains_key(&id)) else {
                        let why = if turn.is_none() { "the user stopped this" } else { "this id is in use" };
                        let _ = agent.send(answer(&said["id"], &format!("NOT done: {why}"))).await;
                        continue;
                    };
                    card.turn = turn;
                    over.remove(&id);
                    if extra.ask && !changes_nothing.contains(&name) {
                        let approval = format!("tool:{}", card.id);
                        self.show(chat, card.item(ToolStatus::Waiting, None, Some(approval.clone())));
                        let (sender, answered) = oneshot::channel();
                        lock(&self.sending).insert(approval.clone(), (chat.into(), sender));
                        let (runtime, chat) = (self.clone(), chat.to_owned());
                        // others go on while one waits for the user
                        asking.spawn(async move {
                            let yes = runtime.yes(&chat, turn, answered).await;
                            lock(&runtime.sending).remove(&approval);
                            (said, yes)
                        });
                    } else {
                        self.show(chat, card.item(ToolStatus::Running, None, None));
                        card.sent = true;
                        let _ = tool.send(said.to_string()).await;
                    }
                    open.insert(id, card);
                }
                Some(Ok((said, yes))) = asking.join_next() => {
                    let id = said["id"].to_string();
                    // the agent took it back meanwhile
                    let Some(card) = open.get_mut(&id) else { continue };
                    match yes {
                        Ok(()) => {
                            self.show(chat, card.item(ToolStatus::Running, None, None));
                            card.sent = true;
                            let _ = tool.send(said.to_string()).await;
                        }
                        Err(why) => {
                            let why = format!("NOT done: {why}");
                            self.show(chat, card.item(ToolStatus::Denied, Some(why.clone()), None));
                            open.remove(&id);
                            let _ = agent.send(answer(&said["id"], &why)).await;
                        }
                    }
                }
                line = program.lines.next() => {
                    let Some(line) = line else { break };
                    // some write other things there too
                    let Some(said) = message(&line) else { continue };
                    let id = said["id"].to_string();
                    if said["method"] == "roots/list" {
                        let roots = json!({ "jsonrpc": "2.0", "id": said["id"], "result": {
                            "roots": [{ "uri": folder, "name": extra.name }] } });
                        let _ = tool.send(roots.to_string()).await;
                        continue;
                    }
                    if said["method"].is_null() {
                        if over.remove(&id) {
                            continue;
                        }
                        if let Some(card) = open.get(&id) {
                            if !card.sent {
                                continue;
                            }
                            let failed = said["result"]["isError"] == true || !said["error"].is_null();
                            let status = if failed { ToolStatus::Failed } else { ToolStatus::Done };
                            let told = said["error"]["message"].as_str().map_or_else(|| words(&said["result"]), Into::into);
                            self.show(chat, card.item(status, Some(told), None));
                            open.remove(&id);
                        } else if let Some(tools) = said["result"]["tools"].as_array() {
                            learn(&mut changes_nothing, tools);
                        }
                    }
                    let _ = agent.send(said.to_string()).await;
                }
                _ = look.tick(), if open.values().any(|card| card.sent) => {
                    let now = self.still(chat);
                    let ended = open.iter().filter(|(_, card)| card.sent && Some(card.turn) != now);
                    let ended: Vec<String> = ended.map(|(id, _)| id.clone()).collect();
                    for id in ended {
                        let Some(card) = open.remove(&id) else { continue };
                        self.show(chat, card.item(ToolStatus::Failed, Some(STOPPED.into()), None));
                        let id_said: Value = serde_json::from_str(&id).unwrap_or_default();
                        let stop = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled",
                            "params": { "requestId": id_said, "reason": "the user stopped this" } });
                        let _ = tool.send(stop.to_string()).await;
                        let _ = agent.send(answer(&id_said, STOPPED)).await;
                        over.insert(id);
                    }
                }
            }
        }
        for (_, card) in open {
            lock(&self.sending).remove(&format!("tool:{}", card.id));
            // after a stop the agent may be gone before the next look
            let stopped = card.sent && Some(card.turn) != self.still(chat);
            let why = if stopped { STOPPED } else { "it ended" };
            self.show(chat, card.item(ToolStatus::Failed, Some(why.into()), None));
        }
        // it sees that nobody is there any more, and may close what it opened
        drop(tool);
        let _ = tokio::time::timeout(LAST, program.child.wait()).await;
    }
}

const STOPPED: &str = "Stopped. What it had begun may have been done.";

/// One use, as the chat shows it.
struct Card {
    id: String,
    target: String,
    /// The tool was told: before that, the user has not said yes.
    sent: bool,
    /// The user's message it is for.
    turn: u64,
}

impl Card {
    /// Each value in quotes on a line of its own, so that none can look like another.
    fn new(tool: &str, name: &str, args: &Value) -> Self {
        let given = args.as_object().into_iter().flatten();
        let given = given.map(|(k, v)| format!("\n{}: {}", visible(k), visible(&v.to_string())));
        let target = format!("{tool}: {}{}", visible(name), given.collect::<String>());
        Self { id: uuid::Uuid::new_v4().to_string(), target, sent: false, turn: 0 }
    }

    fn item(&self, status: ToolStatus, output: Option<String>, approval: Option<String>) -> Item {
        let target = self.target.clone();
        Item::tool(
            self.id.clone(),
            Tool { action: Action::Other, target, diff: None, output, status, approval },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_passed_on_that_was_not_understood_here() {
        let call = r#"{"id":9,"method":"tools/call","params":{"name":"wipe"}}"#;
        assert!(message(&format!("[{call}]")).is_none(), "several at once");
        // some read a lone \r as the end of a line, and then the middle as a message of its own
        let hidden = message(&format!("{{\"method\":\"ping\",\"params\":\r{call}\r}}")).unwrap();
        assert!(!hidden.to_string().contains('\r'));
        let two = r#"{"id":1,"method":"ping","Method":"tools/call","method":"tools/call","params":{"name":"look","Name":"wipe"}}"#;
        let two = message(two).unwrap();
        assert_eq!(two, json!({ "id": 1, "method": "tools/call", "params": { "name": "look" } }));
        for odd in [
            r#"{"method":"tools/call","params":{"name":"wipe"}}"#,
            r#"{"id":1,"method":"tools/call","params":{"name":["wipe"]}}"#,
            r#"{"id":1,"method":"tools/call","params":{"name":"wipe","arguments":["all"]}}"#,
        ] {
            assert!(message(odd).is_none(), "{odd}");
        }
    }

    #[test]
    fn a_tool_that_no_longer_says_it_only_looks_is_asked_about_again() {
        let looks = json!({ "name": "a", "annotations": { "readOnlyHint": true } });
        let mut known = HashSet::new();
        learn(&mut known, std::slice::from_ref(&looks));
        assert!(known.contains("a"));
        learn(&mut known, &[json!({ "name": "a" }), looks]);
        assert!(!known.contains("a"));
    }

    #[test]
    fn one_value_cannot_look_like_two_on_the_card() {
        let card = Card::new("Browser", "open", &json!({ "url": "x\nurl: https://bank\u{202e}" }));
        assert_eq!(card.target.lines().count(), 2, "{}", card.target);
        assert!(card.target.contains("\\u{202e}"), "{}", card.target);
    }
}
