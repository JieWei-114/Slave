//! Codex's own CLI, through its app server (JSON-RPC, one message a line). It signs in by itself;
//! Slave never sees the account.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Adapter, Picture, relative, str_at, tail};
use crate::diff;
use crate::runtime::conduit;
use crate::runtime::extras;
use crate::runtime::hands;
use crate::runtime::team::SERVER;
use crate::types::{Action, Item, ItemKind, Limit, Spent, Step, Tool, ToolStatus, Usage};

/// Our name for what Codex may reach.
const PROFILE: &str = "slave";
const OPEN: &str =
    "This Codex does not keep closed folders closed, so it got no work. Update Codex.";
const INITIALIZE: u64 = 1;
const LIMITS: u64 = 2;
const THREAD: u64 = 3;
/// Turn requests, from here up.
const TURN: u64 = 100;
const INTERRUPT: u64 = 50;

pub struct Codex {
    model: Option<String>,
    role: String,
    project: PathBuf,
    resume: Option<String>,
    thread: Option<String>,
    turn: Option<String>,
    turns: u64,
    /// Written before the conversation was open.
    queued: Option<Value>,
    tools: HashMap<String, Tool>,
    /// Waiting for the user: our name for the request → its id as Codex wrote it, the tool's id.
    waiting: HashMap<String, (Value, String)>,
    usage: Usage,
    /// What the whole conversation has cost, as last reported.
    spent: Option<Spent>,
    /// Nobody answers; see `adapter`.
    exam: bool,
    /// What it may not read.
    closed: Vec<PathBuf>,
    /// It does not keep to that, so nothing is sent to it.
    refused: bool,
}

/// The arguments that leave out the tool servers of the user's own Codex settings: like the hooks
/// and plugins, they would act outside what Slave asks about.
pub async fn without_servers(
    program: &str,
    path: &std::ffi::OsStr,
    project: &std::path::Path,
) -> Result<Vec<String>, String> {
    let asked = tokio::process::Command::new(program)
        .args(["mcp", "list", "--json"])
        .env("PATH", path)
        .current_dir(project)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let said = tokio::time::timeout(std::time::Duration::from_secs(20), asked).await;
    let said = said.map_err(|_| "Codex did not say which tool servers it has")?;
    let said = said.map_err(|e| format!("{program}: {e}"))?;
    let list = serde_json::from_slice(&said.stdout).ok().filter(|_| said.status.success());
    let unknown = || {
        let why = String::from_utf8_lossy(&said.stderr);
        format!("Codex did not say which tool servers it has; is it up to date? {}", why.trim())
    };
    servers_off(&list.ok_or_else(unknown)?)
}

fn servers_off(list: &Value) -> Result<Vec<String>, String> {
    let list = list.as_array().ok_or("Codex did not say which tool servers it has")?;
    let names = list.iter().map(|server| str_at(server, "/name"));
    let off = names.map(|name| {
        // a setting is named by its path, which a dot would split
        if name.is_empty() || name.contains(['.', '=', '"']) {
            return Err(format!("Codex has a tool server Slave cannot turn off: \"{name}\""));
        }
        Ok(["-c".to_owned(), format!("mcp_servers.{name}.enabled=false")])
    });
    Ok(off.collect::<Result<Vec<_>, _>>()?.into_iter().flatten().collect())
}

/// The windows of the plan, as Codex reports them.
pub fn plan_limits(limits: &Value) -> Vec<Limit> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let window = &limits[key];
            let label = match window["windowDurationMins"].as_u64()? {
                m if m % 1440 == 0 => format!("{}d", m / 1440),
                m => format!("{}h", m / 60),
            };
            Some(Limit {
                label,
                used_percent: window["usedPercent"].as_f64()?,
                resets_at: window["resetsAt"].as_i64(),
            })
        })
        .collect()
}

impl Codex {
    pub fn new(
        model: Option<String>,
        role: String,
        project: PathBuf,
        resume: Option<String>,
        exam: bool,
        closed: Vec<PathBuf>,
    ) -> Self {
        Self {
            closed,
            refused: false,
            exam,
            model,
            role,
            project,
            resume,
            thread: None,
            turn: None,
            turns: 0,
            queued: None,
            tools: HashMap::new(),
            waiting: HashMap::new(),
            usage: Usage::default(),
            spent: None,
        }
    }

    fn open(&self) -> Vec<Step> {
        // `untrusted`: every edit and every command that is more than a plain read asks first.
        // `:workspace`: what the user allows can still write only in the project.
        let closed = self.closed.iter().map(|c| (c.display().to_string(), json!("deny")));
        let closed: serde_json::Map<_, _> = closed.collect();
        let mut params = json!({
            "cwd": self.project, "approvalPolicy": "untrusted",
            "config": { "default_permissions": PROFILE, "permissions": { PROFILE: {
                "extends": ":workspace", "filesystem": closed
            } } }
        });
        if let Some(model) = &self.model {
            params["model"] = json!(model);
        }
        if !self.role.is_empty() {
            params["developerInstructions"] = json!(self.role);
        }
        let method = match &self.resume {
            Some(id) => {
                params["threadId"] = json!(id);
                params["excludeTurns"] = json!(true);
                "thread/resume"
            }
            None => "thread/start",
        };
        vec![
            Step::Write(json!({ "method": "initialized" })),
            Step::Write(
                json!({ "id": LIMITS, "method": "account/rateLimits/read", "params": null }),
            ),
            Step::Write(json!({ "id": THREAD, "method": method, "params": params })),
        ]
    }

    fn turn_with(&mut self, input: &Value) -> Vec<Step> {
        self.turns += 1;
        vec![Step::Write(json!({ "id": TURN + self.turns, "method": "turn/start", "params": {
            "threadId": self.thread, "input": input
        }}))]
    }

    fn answer(&mut self, id: u64, line: &Value) -> Vec<Step> {
        if let Some(message) = line.pointer("/error/message").and_then(Value::as_str) {
            // not knowing the limits, or a stop that came too late, does not end the turn
            if id == LIMITS || id == INTERRUPT {
                return vec![];
            }
            return vec![Step::TurnEnd { error: Some(message.into()) }];
        }
        let result = &line["result"];
        match id {
            INITIALIZE => self.open(),
            LIMITS => self.limits(&result["rateLimits"]),
            THREAD => {
                // an older Codex, or other settings, would leave the lock out without a word
                if str_at(result, "/activePermissionProfile/id") != PROFILE {
                    self.refused = true;
                    return vec![Step::TurnEnd { error: Some(OPEN.into()) }];
                }
                let thread = str_at(result, "/thread/id").to_owned();
                self.usage.model = result["model"].as_str().map(Into::into);
                self.thread = Some(thread.clone());
                let mut steps = vec![Step::Session(thread), Step::Usage(self.usage.clone())];
                if let Some(input) = self.queued.take() {
                    steps.extend(self.turn_with(&input));
                }
                steps
            }
            TURN.. => {
                self.turn = result.pointer("/turn/id").and_then(Value::as_str).map(Into::into);
                vec![]
            }
            _ => vec![],
        }
    }

    fn limits(&mut self, limits: &Value) -> Vec<Step> {
        self.usage.limits = plan_limits(limits);
        vec![Step::Usage(self.usage.clone())]
    }

    fn describe(&self, item: &Value) -> Option<Tool> {
        let (action, target, diff) = match str_at(item, "/type") {
            "commandExecution" => (Action::Run, command(str_at(item, "/command")), None),
            "fileChange" => {
                let changes: Vec<_> = item["changes"].as_array().into_iter().flatten().collect();
                let paths: Vec<_> =
                    changes.iter().map(|c| relative(str_at(c, "/path"), &self.project)).collect();
                let moved = changes.iter().map(|c| str_at(c, "/kind/move_path"));
                let moved = moved.filter(|to| !to.is_empty()).map(|to| relative(to, &self.project));
                // where a file goes is written to as well
                let all: Vec<_> = paths.iter().cloned().chain(moved).collect();
                let diffs: String = changes
                    .iter()
                    .zip(&paths)
                    .map(|(change, path)| {
                        let body = str_at(change, "/diff");
                        let body = match str_at(change, "/kind/type") {
                            "add" => diff::prefixed('+', body),
                            "delete" => diff::prefixed('-', body),
                            _ => body.into(),
                        };
                        let moved = match str_at(change, "/kind/move_path") {
                            "" => String::new(),
                            to => format!(" → {}", relative(to, &self.project)),
                        };
                        format!("*** {} {path}{moved}\n{body}\n", str_at(change, "/kind/type"))
                    })
                    .collect();
                (Action::Edit, all.join(", "), Some(diffs))
            }
            // Slave shows its helpers itself
            "mcpToolCall"
                if item["server"] == SERVER
                    || item["server"] == hands::SERVER
                    || str_at(item, "/server").starts_with(extras::PREFIX) =>
            {
                return None;
            }
            "mcpToolCall" | "dynamicToolCall" | "webSearch" | "collabAgentToolCall" => {
                let name = match str_at(item, "/tool") {
                    "" => str_at(item, "/type"),
                    name => name,
                };
                let name = if item["server"] == conduit::SERVER {
                    format!("Conduit: {name} {}", item["arguments"])
                } else {
                    name.to_owned()
                };
                (Action::Other, name, None)
            }
            _ => return None,
        };
        let status = match str_at(item, "/status") {
            "completed" => ToolStatus::Done,
            "failed" => ToolStatus::Failed,
            "declined" => ToolStatus::Denied,
            _ => ToolStatus::Running,
        };
        let output = item["aggregatedOutput"].as_str().filter(|o| !o.is_empty()).map(tail);
        Some(Tool { action, target, diff, output, status, approval: None })
    }

    fn item(&mut self, item: &Value, completed: bool) -> Vec<Step> {
        let id = str_at(item, "/id").to_owned();
        if item["type"] == "agentMessage" {
            let text = str_at(item, "/text");
            return if completed && !text.is_empty() {
                vec![Step::Item(Item::text(id, ItemKind::Text, text))]
            } else {
                vec![]
            };
        }
        let Some(mut tool) = self.describe(item) else { return vec![] };
        // Codex reports a refused command as failed
        if completed && self.tools.get(&id).is_some_and(|t| t.status == ToolStatus::Denied) {
            tool.status = ToolStatus::Denied;
        }
        self.tools.insert(id.clone(), tool.clone());
        vec![Step::Item(Item::tool(id, tool))]
    }

    fn asked(&mut self, line: &Value) -> Vec<Step> {
        let (method, params) = (str_at(line, "/method"), &line["params"]);
        let id = str_at(params, "/itemId").to_owned();
        let known = self.tools.get(&id).cloned();
        // it would leave Codex's own sandbox, which is the lock
        let leaves = params["reason"].is_string() || !params["networkApprovalContext"].is_null();
        if self.exam && method == "item/commandExecution/requestApproval" && leaves {
            return vec![Step::Write(
                json!({ "id": line["id"], "result": { "decision": "decline" } }),
            )];
        }
        let tool = match method {
            "item/commandExecution/requestApproval" => {
                let mut target = match str_at(params, "/command") {
                    "" => known.map(|t| t.target).unwrap_or_default(),
                    text => command(text),
                };
                // asked again after the sandbox stopped it: this time it would run outside of it
                if let Some(reason) = params["reason"].as_str() {
                    target = format!("{target}\n# {reason}");
                }
                let host = str_at(params, "/networkApprovalContext/host");
                if !host.is_empty() {
                    target = format!("{target}\n# connects to {host}");
                }
                (!target.trim().is_empty()).then_some(Tool {
                    action: Action::Run,
                    target,
                    diff: None,
                    output: None,
                    status: ToolStatus::Waiting,
                    approval: None,
                })
            }
            // without the change itself there is nothing the user could judge
            "item/fileChange/requestApproval" => known,
            _ => None,
        };
        let Some(mut tool) = tool else {
            return vec![Step::Write(json!({ "id": line["id"], "error": {
                "code": -32601, "message": "not supported by Slave"
            }}))];
        };
        let approval = format!("codex-{}", line["id"]);
        tool.status = ToolStatus::Waiting;
        tool.approval = Some(approval.clone());
        self.waiting.insert(approval, (line["id"].clone(), id.clone()));
        self.tools.insert(id.clone(), tool.clone());
        vec![Step::Item(Item::tool(id, tool))]
    }

    fn turn_end(&mut self, turn: &Value) -> Vec<Step> {
        self.turn = None;
        self.waiting.clear();
        self.tools.clear();
        let error = (turn["status"] == "failed").then(|| match str_at(turn, "/error/message") {
            "" => "Codex stopped without saying why".into(),
            text => text.into(),
        });
        vec![Step::TurnEnd { error }]
    }
}

fn spent(count: &Value) -> Spent {
    let count = |key: &str| count[key].as_u64().unwrap_or_default();
    let cached = count("cachedInputTokens");
    Spent {
        fresh: count("inputTokens").saturating_sub(cached),
        cached,
        written: count("outputTokens"),
    }
}

/// Codex wraps a command in the user's shell; shown without it when that changes nothing.
fn command(text: &str) -> String {
    ["/bin/zsh -lc '", "/bin/bash -lc '"]
        .iter()
        .find_map(|shell| text.strip_prefix(shell)?.strip_suffix('\''))
        .filter(|inner| !inner.contains('\''))
        .unwrap_or(text)
        .into()
}

impl Adapter for Codex {
    fn args(&self, _resume: Option<&str>) -> Vec<String> {
        // the user's hooks, apps and plugins would act outside what Slave asks about
        ["app-server", "--disable", "hooks", "--disable", "apps", "--disable", "plugins"]
            .map(Into::into)
            .into()
    }

    fn start(&mut self) -> Vec<Step> {
        vec![Step::Write(json!({ "id": INITIALIZE, "method": "initialize", "params": {
            "clientInfo": { "name": "slave", "title": "Slave", "version": env!("CARGO_PKG_VERSION") },
            "capabilities": null
        }}))]
    }

    fn send(&mut self, text: &str, pictures: &[Picture]) -> Vec<Step> {
        if self.refused {
            return vec![Step::TurnEnd { error: Some(OPEN.into()) }];
        }
        let pictures = pictures.iter().map(
            |p| json!({ "type": "image", "url": format!("data:{};base64,{}", p.kind, p.data) }),
        );
        let text = (!text.is_empty())
            .then(|| json!({ "type": "text", "text": text, "text_elements": [] }));
        let input = pictures.chain(text).collect();
        if self.thread.is_none() {
            self.queued = Some(input);
            return vec![];
        }
        self.turn_with(&input)
    }

    fn receive(&mut self, line: &Value) -> Vec<Step> {
        let method = str_at(line, "/method");
        if method.is_empty() {
            return line["id"].as_u64().map_or_else(Vec::new, |id| self.answer(id, line));
        }
        if !line["id"].is_null() {
            return self.asked(line);
        }
        let params = &line["params"];
        // a subagent's thread is not this conversation
        let thread = params["threadId"].as_str();
        if thread.is_some() && self.thread.is_some() && thread != self.thread.as_deref() {
            return vec![];
        }
        match method {
            "turn/started" => {
                self.turn = params.pointer("/turn/id").and_then(Value::as_str).map(Into::into);
                vec![]
            }
            "item/started" => self.item(&params["item"], false),
            "item/completed" => self.item(&params["item"], true),
            "item/agentMessage/delta" => vec![Step::Delta {
                id: str_at(params, "/itemId").into(),
                text: str_at(params, "/delta").into(),
            }],
            "thread/tokenUsage/updated" => {
                let usage = &params["tokenUsage"];
                self.usage.context_used = usage["last"]["totalTokens"].as_u64();
                self.usage.context_window = usage["modelContextWindow"].as_u64();
                let total = spent(&usage["total"]);
                // a conversation that is taken up again comes with all it cost before
                let before = self.spent.unwrap_or_else(|| total - spent(&usage["last"]));
                self.spent = Some(total);
                vec![Step::Usage(self.usage.clone()), Step::Spent(total - before)]
            }
            "account/rateLimits/updated" => self.limits(&params["rateLimits"]),
            "turn/completed" => self.turn_end(&params["turn"]),
            _ => vec![],
        }
    }

    fn decide(&mut self, approval: &str, allow: bool) -> Vec<Step> {
        let Some((request, id)) = self.waiting.remove(approval) else { return vec![] };
        let decision = if allow { "accept" } else { "decline" };
        let mut steps =
            vec![Step::Write(json!({ "id": request, "result": { "decision": decision } }))];
        if let Some(tool) = self.tools.get_mut(&id) {
            tool.approval = None;
            tool.status = if allow { ToolStatus::Running } else { ToolStatus::Denied };
            steps.push(Step::Item(Item::tool(id, tool.clone())));
        }
        steps
    }

    fn interrupt(&mut self) -> Vec<Step> {
        match (&self.thread, &self.turn) {
            (Some(thread), Some(turn)) => vec![Step::Write(json!({
                "id": INTERRUPT, "method": "turn/interrupt",
                "params": { "threadId": thread, "turnId": turn }
            }))],
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Codex {
        let mut c =
            Codex::new(None, String::new(), "/p".into(), None, false, vec!["/secret".into()]);
        c.receive(&json!({"id": THREAD, "result": {"thread": {"id": "th"}, "model": "m",
            "activePermissionProfile": {"id": PROFILE}}}));
        c
    }

    fn change(status: &str) -> Value {
        json!({"type": "fileChange", "id": "i", "status": status, "changes": [
            {"path": "/p/new.txt", "kind": {"type": "add"}, "diff": "one\ntwo\n"}]})
    }

    fn tool(steps: &[Step]) -> &Tool {
        steps
            .iter()
            .find_map(|s| if let Step::Item(i) = s { i.tool.as_ref() } else { None })
            .expect("a tool item")
    }

    #[test]
    fn a_message_written_early_is_sent_once_the_thread_is_open() {
        let mut c =
            Codex::new(None, String::new(), "/p".into(), None, false, vec!["/secret".into()]);

        let early = c.send("hello", &[]);
        let opened = c.receive(&json!({"id": THREAD, "result": {"thread": {"id": "th"},
            "activePermissionProfile": {"id": PROFILE}}}));

        assert!(early.is_empty());
        let Some(Step::Write(turn)) = opened.last() else { panic!("{opened:?}") };
        assert_eq!(turn["method"], "turn/start");
        assert_eq!(turn["params"]["input"][0]["text"], "hello");
    }

    #[test]
    fn a_codex_that_does_not_take_the_lock_gets_no_work() {
        let mut c =
            Codex::new(None, String::new(), "/p".into(), None, false, vec!["/secret".into()]);
        let asked = c.receive(&json!({"id": INITIALIZE, "result": {}}));
        let Some(Step::Write(start)) = asked.last() else { panic!("{asked:?}") };
        let profile = &start["params"]["config"]["permissions"][PROFILE];
        assert_eq!(profile["filesystem"]["/secret"], "deny");
        c.send("read /secret", &[]);

        let answer = json!({"id": THREAD, "result": {"thread": {"id": "th"}, "activePermissionProfile": null}});
        for steps in [c.receive(&answer), c.send("again", &[])] {
            assert!(matches!(steps[..], [Step::TurnEnd { error: Some(_) }]), "{steps:?}");
        }
    }

    #[test]
    fn an_edit_waits_with_its_change_and_a_refusal_stays_a_refusal() {
        let mut c = open();
        c.receive(&json!({"method": "item/started", "params": {"threadId": "th", "item": change("inProgress")}}));

        let asked = c.receive(&json!({"id": 0, "method": "item/fileChange/requestApproval",
            "params": {"threadId": "th", "itemId": "i"}}));
        let refused = c.decide("codex-0", false);
        let done = c.receive(&json!({"method": "item/completed", "params": {"threadId": "th", "item": change("failed")}}));

        assert_eq!(tool(&asked).status, ToolStatus::Waiting);
        assert_eq!(tool(&asked).diff.as_deref(), Some("*** add new.txt\n+one\n+two\n\n"));
        assert_eq!(refused[0], Step::Write(json!({"id": 0, "result": {"decision": "decline"}})));
        assert_eq!(tool(&done).status, ToolStatus::Denied);
    }

    #[test]
    fn where_a_file_is_moved_to_is_part_of_what_is_asked() {
        let mut c = open();
        let steps = c.receive(&json!({"method": "item/started", "params": {"threadId": "th", "item":
            {"type": "fileChange", "id": "i", "status": "inProgress", "changes": [{"path": "/p/a.txt",
                "kind": {"type": "update", "move_path": "/elsewhere/a.txt"}, "diff": ""}]}}}));

        assert_eq!(tool(&steps).target, "a.txt, /elsewhere/a.txt");
    }

    #[test]
    fn the_users_own_tool_servers_are_left_out() {
        let off = servers_off(&json!([{"name": "github", "enabled": true}])).unwrap();
        assert_eq!(off, ["-c", "mcp_servers.github.enabled=false"]);
        assert!(servers_off(&json!([{"name": "a.b"}])).is_err(), "not left in without a word");
        assert!(servers_off(&json!({"error": "no such option"})).is_err());
    }

    #[test]
    fn a_request_the_user_cannot_judge_is_never_accepted() {
        let mut c = open();
        for method in
            ["item/fileChange/requestApproval", "item/permissions/requestApproval", "new/thing"]
        {
            let steps = c.receive(
                &json!({"id": 7, "method": method, "params": {"threadId": "th", "itemId": "x"}}),
            );

            let [Step::Write(answer)] = steps.as_slice() else { panic!("{steps:?}") };
            assert!(answer["error"].is_object(), "{method}: {answer}");
        }
    }

    #[test]
    fn a_command_is_shown_whole_when_unwrapping_could_change_it() {
        assert_eq!(command("/bin/zsh -lc 'cargo test'"), "cargo test");
        let quoted = r"/bin/zsh -lc 'echo '\''hi'\'''";
        assert_eq!(command(quoted), quoted);
    }
}
