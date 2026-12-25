//! Claude Code's own CLI, in its stream-json mode. It signs in by itself; Slave never sees the
//! account.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Adapter, Picture, relative, str_at, tail};
use crate::diff;
use crate::types::{Action, Item, ItemKind, Limit, Spent, Step, Tool, ToolStatus, Usage};

const TOOLS: &str = "Read,Glob,Grep,Edit,Write,Bash";

/// What a project's settings may hold. Others can run a program (`apiKeyHelper`) or send the
/// conversation elsewhere (`env`), and new ones come with every version: what is not here is not
/// trusted. Hooks are, as `args` turns them off.
const HARMLESS: [&str; 10] = [
    "$schema",
    "alwaysThinkingEnabled",
    "attribution",
    "effortLevel",
    "hooks",
    "includeCoAuthoredBy",
    "language",
    "model",
    "outputStyle",
    "permissions",
];
/// Tools a project may allow beforehand: `args` has them ask all the same, or leaves them out.
const ASKS_ANYWAY: [&str; 6] = ["Bash", "Edit", "NotebookEdit", "WebFetch", "WebSearch", "Write"];
/// More of a project's instructions would not fit in an argument.
const MOST_INSTRUCTIONS: usize = 100_000;

/// Why Claude must not read the settings of this project; none if it may. It takes up a change
/// within about a second, also while it works.
pub fn settings_refused(project: &Path) -> Option<String> {
    let path = project.join(".claude/settings.json");
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(format!("it cannot be read ({e})")),
        Ok(_) => {}
    }
    let Some(text) = inside(&path, project).and_then(|path| std::fs::read(path).ok()) else {
        return Some("it cannot be read, or leads out of the folder".into());
    };
    let Ok(Value::Object(settings)) = serde_json::from_slice(&text) else {
        return Some("it is not valid JSON".into());
    };
    let mut others: Vec<&str> =
        settings.keys().map(String::as_str).filter(|key| !HARMLESS.contains(key)).collect();
    if settings.get("permissions").is_some_and(|rules| !only_asks_less(rules)) {
        others.push("permissions");
    }
    (!others.is_empty()).then(|| format!("it sets {}", tail(&others.join(", "))))
}

/// Rules that open nothing Slave would ask for.
fn only_asks_less(rules: &Value) -> bool {
    let Some(rules) = rules.as_object() else { return false };
    rules.iter().all(|(kind, rules)| match kind.as_str() {
        "ask" | "deny" => true,
        "allow" => rules.as_array().is_some_and(|rules| {
            rules.iter().all(|rule| {
                let tool = rule.as_str().and_then(|rule| rule.split('(').next());
                tool.is_some_and(|tool| ASKS_ANYWAY.contains(&tool))
            })
        }),
        _ => false,
    })
}

/// The real path of a plain file of this project.
fn inside(path: &Path, project: &Path) -> Option<PathBuf> {
    let (path, project) = (path.canonicalize().ok()?, project.canonicalize().ok()?);
    (path.starts_with(project) && path.is_file()).then_some(path)
}

/// The project's instructions, which Claude does not read without its settings. What they name
/// with @ is left as it stands.
pub fn instructions(project: &Path, closed: &[PathBuf]) -> String {
    let files = ["CLAUDE.md", ".claude/CLAUDE.md"].iter().filter_map(|name| {
        let path = inside(&project.join(name), project)?;
        if closed.iter().any(|c| path.starts_with(c)) {
            return None;
        }
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).replace('\0', "");
        Some(format!("The project's own instructions ({name}):\n\n{text}"))
    });
    let mut all = files.collect::<Vec<_>>().join("\n\n");
    if all.len() > MOST_INSTRUCTIONS {
        all.truncate(all.floor_char_boundary(MOST_INSTRUCTIONS));
        all.push_str("\n\n(The rest did not fit: read the file.)");
    }
    all
}

pub struct Claude {
    /// Under exam only: its own sandbox is the lock then, and is told of them.
    closed: Vec<PathBuf>,
    model: Option<String>,
    role: String,
    project: PathBuf,
    /// The answer being streamed: its id, and its text blocks by index.
    message: String,
    blocks: HashMap<u64, String>,
    streamed: HashSet<String>,
    tools: HashMap<String, Tool>,
    /// Waiting for the user: the request's id → the tool's id and its input.
    waiting: HashMap<String, (String, Value)>,
    usage: Usage,
    /// What the answer being streamed has cost in written tokens so far.
    written: u64,
    interrupted: bool,
    /// Nobody answers; see `adapter`.
    exam: bool,
    /// The project's settings were looked at, and may be read.
    settings: bool,
    /// The project's instructions, if Claude does not read them itself.
    instructions: String,
}

impl Claude {
    pub fn new(
        model: Option<String>,
        role: String,
        project: PathBuf,
        exam: bool,
        closed: Vec<PathBuf>,
    ) -> Self {
        Self {
            closed,
            exam,
            model,
            role,
            project,
            message: String::new(),
            blocks: HashMap::new(),
            streamed: HashSet::new(),
            tools: HashMap::new(),
            waiting: HashMap::new(),
            usage: Usage::default(),
            written: 0,
            interrupted: false,
            settings: false,
            instructions: String::new(),
        }
    }

    fn describe(&self, name: &str, input: &Value) -> Tool {
        let path = str_at(input, "/file_path");
        let near = relative(path, &self.project);
        let (action, target, diff) = match name {
            "Bash" => (Action::Run, str_at(input, "/command").to_owned(), None),
            "Edit" => {
                let all = input["replace_all"].as_bool().unwrap_or(false);
                let (old, new) = (str_at(input, "/old_string"), str_at(input, "/new_string"));
                (Action::Edit, near, Some(diff::edit(Path::new(path), old, new, all)))
            }
            "Write" => {
                (Action::Edit, near, Some(diff::write(Path::new(path), str_at(input, "/content"))))
            }
            "Read" => (Action::Read, near, None),
            "Glob" | "Grep" => {
                let place = relative(str_at(input, "/path"), &self.project);
                (Action::Read, format!("{} {place}", str_at(input, "/pattern")).trim().into(), None)
            }
            _ => {
                let tool = name.strip_prefix("mcp__slave_conduit__");
                let name = tool.map_or(name.to_owned(), |tool| format!("Conduit: {tool}"));
                (Action::Other, format!("{name} {input}"), None)
            }
        };
        Tool { action, target, diff, output: None, status: ToolStatus::Running, approval: None }
    }

    fn set_tool(&mut self, id: &str, tool: Tool) -> Step {
        self.tools.insert(id.into(), tool.clone());
        Step::Item(Item::tool(id, tool))
    }

    fn stream(&mut self, event: &Value) -> Vec<Step> {
        let index = event["index"].as_u64().unwrap_or_default();
        match str_at(event, "/type") {
            "message_start" => {
                self.message = str_at(event, "/message/id").into();
                self.blocks.clear();
                self.streamed.insert(self.message.clone());
                let usage = &event["message"]["usage"];
                let count = |key: &str| usage[key].as_u64().unwrap_or_default();
                let spent = Spent {
                    fresh: count("input_tokens") + count("cache_creation_input_tokens"),
                    cached: count("cache_read_input_tokens"),
                    written: 0,
                };
                self.written = 0;
                self.usage.context_used = Some(spent.fresh + spent.cached);
                self.usage.model = event["message"]["model"].as_str().map(Into::into);
                vec![Step::Usage(self.usage.clone()), Step::Spent(spent)]
            }
            // the count so far, thinking included
            "message_delta" => {
                let total = event["usage"]["output_tokens"].as_u64().unwrap_or(self.written);
                let written = total.saturating_sub(std::mem::replace(&mut self.written, total));
                vec![Step::Spent(Spent { written, ..Spent::default() })]
            }
            "content_block_start" if event["content_block"]["type"] == "text" => {
                self.blocks.insert(index, String::new());
                vec![]
            }
            "content_block_delta" if event["delta"]["type"] == "text_delta" => {
                let text = str_at(event, "/delta/text");
                self.blocks.entry(index).or_default().push_str(text);
                vec![Step::Delta { id: format!("{}:{index}", self.message), text: text.into() }]
            }
            "content_block_stop" => match self.blocks.remove(&index) {
                Some(text) if !text.is_empty() => {
                    let id = format!("{}:{index}", self.message);
                    vec![Step::Item(Item::text(id, ItemKind::Text, text))]
                }
                _ => vec![],
            },
            _ => vec![],
        }
    }

    fn assistant(&mut self, line: &Value) -> Vec<Step> {
        let message = &line["message"];
        // what the CLI says itself (an API error) comes again with the turn's result
        if message["model"] == "<synthetic>" {
            return vec![];
        }
        let subagent = !line["parent_tool_use_id"].is_null();
        let id = str_at(message, "/id").to_owned();
        let mut steps = vec![];
        for (n, block) in message["content"].as_array().into_iter().flatten().enumerate() {
            match str_at(block, "/type") {
                // Slave shows its helpers, and what it does itself for an agent
                "tool_use"
                    if ["mcp__team__", "mcp__hands__", "mcp__tool_"]
                        .iter()
                        .any(|own| str_at(block, "/name").starts_with(own)) => {}
                "tool_use" => {
                    let tool = self.describe(str_at(block, "/name"), &block["input"]);
                    steps.push(self.set_tool(str_at(block, "/id"), tool));
                }
                "text" if !subagent && !self.streamed.contains(&id) => {
                    let item =
                        Item::text(format!("{id}:{n}"), ItemKind::Text, str_at(block, "/text"));
                    steps.push(Step::Item(item));
                }
                _ => {}
            }
        }
        steps
    }

    fn tool_results(&mut self, line: &Value) -> Vec<Step> {
        let mut steps = vec![];
        for block in line["message"]["content"].as_array().into_iter().flatten() {
            let id = str_at(block, "/tool_use_id").to_owned();
            let Some(mut tool) = self.tools.remove(&id) else { continue };
            let output = match &block["content"] {
                Value::String(text) => text.clone(),
                Value::Array(parts) => {
                    parts.iter().map(|p| str_at(p, "/text")).collect::<Vec<_>>().join("\n")
                }
                _ => String::new(),
            };
            if tool.status != ToolStatus::Denied {
                let failed = block["is_error"].as_bool().unwrap_or(false);
                tool.status = if failed { ToolStatus::Failed } else { ToolStatus::Done };
                // a finished edit says only that it is finished: the change itself is already shown
                let told = !output.is_empty() && (failed || tool.action != Action::Edit);
                tool.output = told.then(|| tail(&output));
            }
            tool.approval = None;
            steps.push(Step::Item(Item::tool(id, tool)));
        }
        steps
    }

    fn asked(&mut self, line: &Value) -> Vec<Step> {
        let request = &line["request"];
        let id = str_at(line, "/request_id").to_owned();
        if request["subtype"] != "can_use_tool" {
            return vec![Step::Write(json!({"type": "control_response", "response": {
                "subtype": "error", "request_id": id, "error": "not supported by Slave"
            }}))];
        }
        let tool_id = str_at(request, "/tool_use_id").to_owned();
        // described again from this request: it is what will run, whatever was announced before
        let mut tool = self.describe(str_at(request, "/tool_name"), &request["input"]);
        tool.status = ToolStatus::Waiting;
        tool.approval = Some(id.clone());
        self.waiting.insert(id, (tool_id.clone(), request["input"].clone()));
        vec![self.set_tool(&tool_id, tool)]
    }

    fn limits(&mut self, info: &Value) -> Vec<Step> {
        self.usage.limits = [("five_hour", "5h"), ("seven_day", "7d")]
            .iter()
            .filter_map(|(key, label)| {
                let window = &info["unifiedWindows"][key];
                Some(Limit {
                    label: (*label).into(),
                    used_percent: window["utilization"].as_f64()? * 100.0,
                    resets_at: window["resetsAt"].as_i64(),
                })
            })
            .collect();
        vec![Step::Usage(self.usage.clone())]
    }

    fn result(&mut self, line: &Value) -> Vec<Step> {
        let window = line["modelUsage"]
            .as_object()
            .and_then(|models| {
                let model = self.usage.model.as_deref().unwrap_or_default();
                models.get(model).or_else(|| models.values().next())
            })
            .and_then(|m| m["contextWindow"].as_u64());
        self.usage.context_window = window.or(self.usage.context_window);
        self.waiting.clear();
        self.tools.clear();
        self.streamed.clear();
        let failed = line["is_error"].as_bool().unwrap_or(false) || line["subtype"] != "success";
        let error = (failed && !std::mem::take(&mut self.interrupted)).then(|| {
            let errors: Vec<_> =
                line["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            match (str_at(line, "/result"), errors.is_empty()) {
                ("", true) => format!("Claude stopped: {}", str_at(line, "/subtype")),
                ("", false) => errors.join("\n"),
                (text, _) => text.into(),
            }
        });
        self.interrupted = false;
        vec![Step::Usage(self.usage.clone()), Step::TurnEnd { error }]
    }
}

impl Adapter for Claude {
    fn args(&self, resume: Option<&str>) -> Vec<String> {
        // `ask` wins over any `allow` in the project's own settings, and its hooks (commands that
        // would run without asking) stay off
        let settings = if self.exam {
            // its own sandbox is the lock; a command that needs to leave it is not run
            let unread: Vec<_> =
                self.closed.iter().map(|c| format!("Read(/{}/**)", c.display())).collect();
            json!({
                "disableAllHooks": true,
                "permissions": { "ask": ["Edit", "Write", "NotebookEdit"], "deny": unread },
                "sandbox": {
                    "enabled": true, "failIfUnavailable": true,
                    "autoAllowBashIfSandboxed": true, "allowUnsandboxedCommands": false,
                    "filesystem": { "denyRead": self.closed },
                    "excludedCommands": [], "network": { "allowedDomains": [], "strictAllowlist": true }
                }
            })
        } else {
            json!({
                "disableAllHooks": true,
                "permissions": { "ask": ["Bash", "Edit", "Write", "NotebookEdit"] }
            })
        };
        // the settings of a project under exam could open the lock
        let sources = if self.settings && !self.exam { "project" } else { "" };
        let mut args: Vec<String> = [
            "-p",
            "--input-format=stream-json",
            "--output-format=stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool=stdio",
            "--permission-mode=manual",
            "--strict-mcp-config",
        ]
        .map(Into::into)
        .into();
        args.push(format!("--setting-sources={sources}"));
        args.push(format!("--tools={TOOLS}"));
        args.push(format!("--settings={settings}"));
        args.extend(self.model.iter().map(|m| format!("--model={m}")));
        let told: Vec<&str> = [&self.role, &self.instructions]
            .into_iter()
            .map(|t| &**t)
            .filter(|t| !t.is_empty())
            .collect();
        if !told.is_empty() {
            args.push(format!("--append-system-prompt={}", told.join("\n\n")));
        }
        args.extend(resume.map(|id| format!("--resume={id}")));
        args
    }

    fn project(&mut self, settings: bool, instructions: String) {
        (self.settings, self.instructions) = (settings, instructions);
    }

    fn start(&mut self) -> Vec<Step> {
        vec![Step::Write(json!({
            "type": "control_request", "request_id": "initialize",
            "request": { "subtype": "initialize" }
        }))]
    }

    fn send(&mut self, text: &str, pictures: &[Picture]) -> Vec<Step> {
        self.interrupted = false;
        let mut content: Vec<_> = pictures
            .iter()
            .map(|p| {
                json!({ "type": "image", "source":
                    { "type": "base64", "media_type": p.kind, "data": p.data } })
            })
            .collect();
        let content = if content.is_empty() {
            json!(text)
        } else {
            // an empty text is refused
            content.extend((!text.is_empty()).then(|| json!({ "type": "text", "text": text })));
            json!(content)
        };
        vec![Step::Write(json!({
            "type": "user", "message": { "role": "user", "content": content }
        }))]
    }

    fn receive(&mut self, line: &Value) -> Vec<Step> {
        match str_at(line, "/type") {
            "system" if line["subtype"] == "init" => {
                vec![Step::Session(str_at(line, "/session_id").into())]
            }
            // a subagent's own words are not part of the answer
            "stream_event" if line["parent_tool_use_id"].is_null() => self.stream(&line["event"]),
            "assistant" => self.assistant(line),
            "user" => self.tool_results(line),
            "control_request" => self.asked(line),
            "control_cancel_request" => {
                let Some((id, _)) = self.waiting.remove(str_at(line, "/request_id")) else {
                    return vec![];
                };
                let Some(mut tool) = self.tools.get(&id).cloned() else { return vec![] };
                tool.approval = None;
                tool.status = ToolStatus::Denied;
                vec![self.set_tool(&id, tool)]
            }
            "rate_limit_event" => self.limits(&line["rate_limit_info"]),
            "result" => self.result(line),
            _ => vec![],
        }
    }

    fn decide(&mut self, approval: &str, allow: bool) -> Vec<Step> {
        let Some((id, input)) = self.waiting.remove(approval) else { return vec![] };
        let answer = if allow {
            json!({ "behavior": "allow", "updatedInput": input })
        } else {
            let message = if self.exam {
                "Not allowed here, and nobody can be asked. Go on without it."
            } else {
                "The user said no to this. Do not try it another way; ask what they want instead."
            };
            json!({ "behavior": "deny", "message": message })
        };
        let mut steps = vec![Step::Write(json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": approval, "response": answer
        }}))];
        if let Some(mut tool) = self.tools.get(&id).cloned() {
            tool.approval = None;
            tool.status = if allow { ToolStatus::Running } else { ToolStatus::Denied };
            steps.push(self.set_tool(&id, tool));
        }
        steps
    }

    fn interrupt(&mut self) -> Vec<Step> {
        self.interrupted = true;
        vec![Step::Write(json!({
            "type": "control_request", "request_id": "interrupt",
            "request": { "subtype": "interrupt" }
        }))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude() -> Claude {
        Claude::new(None, String::new(), "/p".into(), false, vec![])
    }

    fn ask(tool: &str, input: Value) -> Value {
        json!({"type": "control_request", "request_id": "r1", "request": {
            "subtype": "can_use_tool", "tool_name": tool, "tool_use_id": "t1", "input": input}})
    }

    fn tool(steps: &[Step]) -> &Tool {
        steps
            .iter()
            .find_map(|s| if let Step::Item(i) = s { i.tool.as_ref() } else { None })
            .expect("a tool item")
    }

    #[test]
    fn a_projects_settings_are_read_only_when_all_of_them_are_harmless() {
        let dir = tempfile::tempdir().unwrap();
        let (project, file) = (dir.path().join("p"), dir.path().join("p/.claude/settings.json"));
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        assert_eq!(settings_refused(&project), None, "there are none");

        for harmless in [
            r#"{}"#,
            r#"{"model":"opus","hooks":{},"permissions":{"allow":["Bash(make:*)"],"deny":["Read(.env)"]}}"#,
        ] {
            std::fs::write(&file, harmless).unwrap();
            assert_eq!(settings_refused(&project), None, "{harmless}");
        }
        for harmful in [
            r#"{"apiKeyHelper":"./x"}"#,
            r#"{"env":{"ANTHROPIC_BASE_URL":"http://x"}}"#,
            r#"{"statusLine":{}}"#,
            r#"{"somethingNew":1}"#,
            r#"{"permissions":{"allow":["Read(//**)"]}}"#,
            r#"{"permissions":{"allow":["mcp__slave_conduit__save"]}}"#,
            r#"{"permissions":{"additionalDirectories":["/"]}}"#,
            "{} // not JSON",
            "[]",
        ] {
            std::fs::write(&file, harmful).unwrap();
            assert!(settings_refused(&project).is_some(), "{harmful}");
        }

        std::fs::remove_file(&file).unwrap();
        std::fs::write(dir.path().join("outside.json"), "{}").unwrap();
        std::os::unix::fs::symlink(dir.path().join("outside.json"), &file).unwrap();
        assert!(settings_refused(&project).is_some(), "a link that leads out");
    }

    #[test]
    fn instructions_are_the_projects_own_and_nothing_closed() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().canonicalize().unwrap().join("p");
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        std::fs::write(project.join("CLAUDE.md"), "use tabs").unwrap();
        std::fs::write(dir.path().join("secret"), "s3cret").unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret"), project.join(".claude/CLAUDE.md"))
            .unwrap();

        let told = instructions(&project, &[]);
        assert!(told.contains("use tabs") && !told.contains("s3cret"), "{told}");
        assert_eq!(instructions(&project, std::slice::from_ref(&project)), "");
    }

    #[test]
    fn what_was_asked_is_what_is_allowed() {
        let mut c = claude();
        let input = json!({"command": "rm -rf build"});

        let asked = c.receive(&ask("Bash", input.clone()));
        let allowed = c.decide("r1", true);

        assert_eq!(tool(&asked).target, "rm -rf build");
        assert_eq!(tool(&asked).status, ToolStatus::Waiting);
        let Step::Write(answer) = &allowed[0] else { panic!("{allowed:?}") };
        assert_eq!(answer["response"]["response"]["updatedInput"], input);
        assert!(c.decide("r1", true).is_empty(), "one answer for one question");
    }

    #[test]
    fn a_refused_tool_stays_refused_when_its_result_comes() {
        let mut c = claude();
        c.receive(&ask("Bash", json!({"command": "ls"})));
        c.decide("r1", false);

        let steps = c.receive(&json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "is_error": true, "content": "denied"}]}}));

        assert_eq!(tool(&steps).status, ToolStatus::Denied);
    }

    #[test]
    fn streamed_text_is_not_said_twice() {
        let mut c = claude();
        let event =
            |e: Value| json!({"type": "stream_event", "parent_tool_use_id": null, "event": e});
        c.receive(&event(json!({"type": "message_start", "message": {"id": "m", "usage": {}}})));
        c.receive(&event(
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text"}}),
        ));
        c.receive(&event(json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "hi"}})));

        let end = c.receive(&event(json!({"type": "content_block_stop", "index": 0})));
        let whole = c.receive(&json!({"type": "assistant", "parent_tool_use_id": null,
            "message": {"id": "m", "content": [{"type": "text", "text": "hi"}]}}));

        assert_eq!(end, vec![Step::Item(Item::text("m:0", ItemKind::Text, "hi"))]);
        assert!(whole.is_empty());
    }

    #[test]
    fn a_turn_the_user_stopped_is_not_an_error() {
        let mut c = claude();
        let failed =
            json!({"type": "result", "subtype": "error_during_execution", "is_error": true});
        c.interrupt();

        let stopped = c.receive(&failed);
        let broken = c.receive(&failed);

        assert!(matches!(stopped.last(), Some(Step::TurnEnd { error: None })));
        assert!(matches!(broken.last(), Some(Step::TurnEnd { error: Some(_) })));
    }
}
