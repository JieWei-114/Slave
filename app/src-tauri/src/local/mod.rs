//! Slave's own agent, for a model on this machine or one that a service runs. It is a process of its own, started
//! inside the lock (see `lock`), and speaks with Slave in lines of JSON: `Input` in, `Step` out.

mod chat;
pub use chat::LOST;
mod tools;
mod web;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use crate::types::{Item, ItemKind, Step, Tool, ToolStatus, Usage};

pub const FLAG: &str = "--local-agent";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    /// What the relay to a service asks for; empty for a model on this machine.
    Pass {
        pass: String,
        /// The model as the server names it; empty where it has but one.
        model: String,
    },
    /// Pictures as data URLs.
    Send {
        text: String,
        pictures: Vec<String>,
    },
    Decide {
        approval: String,
        allow: bool,
    },
    Conduit {
        id: String,
        found: Result<String, String>,
    },
    Interrupt,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Options {
    pub project: PathBuf,
    /// Where the conversation is kept, as the model sees it.
    pub history: PathBuf,
    pub resume: bool,
    pub port: u16,
    pub name: String,
    /// The most tokens the conversation may take.
    pub context: u64,
    pub thinking: bool,
    pub role: String,
    /// It may look things up: Slave does it, this process has no network.
    pub web: bool,
    /// It may read the user's notes and tasks in Conduit.
    pub notes: bool,
    /// As 2026-12-25.
    pub today: String,
    /// The model is one of a service, reached by way of a relay in Slave.
    pub service: bool,
    #[serde(skip)]
    pub pass: String,
    #[serde(skip)]
    pub served: String,
}

/// Becomes the agent when this process was started as one.
pub fn run_if_asked() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(FLAG) {
        return;
    }
    let done = args
        .next()
        .ok_or_else(|| "no options".to_owned())
        .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
        .and_then(run);
    if let Err(e) = &done {
        eprintln!("{e}");
    }
    std::process::exit(i32::from(done.is_err()));
}

#[tokio::main]
async fn run(options: Options) -> Result<(), String> {
    // a stopped command is ended with a signal to the whole group, this process included
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move { while terminate.recv().await.is_some() {} });
    let (sender, input) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(order) = serde_json::from_str(&line) {
                let _ = sender.send(order);
            }
        }
    });
    Agent::open(options, input)?.serve().await
}

fn emit(step: &Step) {
    if let Ok(line) = serde_json::to_string(step) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }
}

/// Why a turn did not come to its own end.
enum Halt {
    Stopped,
    /// Slave is gone.
    Closed,
    Failed(String),
}

const MAX_STEPS: usize = 60;
const RULES: &str = "You are an assistant working in the user's project folder on their Mac, on code \
and on whatever else they ask.\n\
- Look before you change: search and read the code involved, then make the smallest change that does it.\n\
- edit_file needs `old` copied exactly from the file, long enough to occur once.\n\
- After a change, run the project's tests or build to check it. Read the errors and fix them.\n\
- The user approves every edit and command. When they refuse one, stop and ask what they want.\n\
- Never claim something works without having run it. Answer briefly, in the user's language.";

/// How often an answer from the web is sent back for its evidence.
const MOST_CORRECTIONS: usize = 2;

const NO_WEB: &str = "You have no internet: use what is on this machine and what you know, and say \
so when you are not sure.";

struct Agent {
    options: Options,
    /// What was read on the web in this turn, and the addresses it may open.
    looked: web::Looked,
    input: mpsc::UnboundedReceiver<Input>,
    messages: Vec<Value>,
    usage: Usage,
}

impl Agent {
    fn open(options: Options, input: mpsc::UnboundedReceiver<Input>) -> Result<Self, String> {
        let path = &options.history;
        let rules = json!({ "role": "system", "content": system(&options) });
        let messages = if options.resume && path.exists() {
            let text = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut kept: Vec<Value> =
                serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            // as they are now: the role may have changed since
            if let Some(first) = kept.first_mut() {
                *first = rules;
            }
            kept
        } else {
            vec![rules]
        };
        let usage = Usage {
            model: Some(options.name.clone()),
            context_window: Some(options.context),
            ..Usage::default()
        };
        Ok(Self { options, input, messages, usage, looked: web::Looked::default() })
    }

    async fn serve(mut self) -> Result<(), String> {
        emit(&Step::Session("local".into()));
        emit(&Step::Usage(self.usage.clone()));
        while let Some(order) = self.input.recv().await {
            let (text, pictures) = match order {
                Input::Send { text, pictures } => (text, pictures),
                Input::Pass { pass, model } => {
                    self.options.pass = pass;
                    self.options.served = model;
                    continue;
                }
                _ => continue,
            };
            self.looked.begin(&text);
            self.messages.push(json!({ "role": "user", "content": shown(&text, &pictures) }));
            let end = self.turn().await;
            self.save()?;
            match end {
                Ok(()) | Err(Halt::Stopped) => emit(&Step::TurnEnd { error: None }),
                Err(Halt::Failed(error)) => emit(&Step::TurnEnd { error: Some(error) }),
                Err(Halt::Closed) => break,
            }
        }
        Ok(())
    }

    /// Written beside and moved into place: a crash leaves the old one, not half of a new one.
    fn save(&self) -> Result<(), String> {
        let path = &self.options.history;
        let beside = path.with_extension("new");
        let text = serde_json::to_vec(&self.messages).map_err(|e| e.to_string())?;
        std::fs::write(&beside, text)
            .and_then(|()| std::fs::rename(&beside, path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    async fn turn(&mut self) -> Result<(), Halt> {
        self.wait_for_model().await?;
        let mut last = (Value::Null, 0);
        let mut unreadable = 0;
        let (mut corrected, mut rewrite) = (0, None);
        for _ in 0..MAX_STEPS {
            // what the last tools brought is not in the count yet
            let used = self.usage.context_used.unwrap_or(0).max(size(&self.messages));
            if used > self.options.context * 3 / 4 {
                shorten(&mut self.messages, self.options.context);
            }
            let (id, answer) = self.ask_model(rewrite.as_deref()).await?;
            let calls = answer["tool_calls"].as_array().cloned().unwrap_or_default();
            let silent = answer["content"].as_str().is_none_or(|t| t.trim().is_empty());
            self.messages.push(answer);
            if calls.is_empty() {
                if !silent {
                    let text = self.messages.last().and_then(|m| m["content"].as_str());
                    let text = text.unwrap_or_default().to_owned();
                    match self.evidence(&text, corrected < MOST_CORRECTIONS).await? {
                        Some(faults) => {
                            corrected += 1;
                            // the better answer takes the place of this one
                            rewrite = Some(id);
                            self.messages.push(json!({ "role": "user", "content": faults }));
                            continue;
                        }
                        None => return Ok(()),
                    }
                }
                // the server drops a tool call it cannot read, and leaves nothing
                unreadable += 1;
                if unreadable > 2 {
                    return Err(Halt::Failed("The model gave no answer it could act on".into()));
                }
                self.messages.push(json!({ "role": "user", "content":
                    "(Slave: nothing readable came back. Call a tool in the right format, or answer in text.)" }));
                continue;
            }
            for (n, call) in calls.iter().enumerate() {
                let same = call["function"] == last.0;
                last = (call["function"].clone(), if same { last.1 + 1 } else { 1 });
                if last.1 > 4 {
                    self.skip(&calls[n..], "not run: repeated");
                    return Err(Halt::Failed("The model keeps repeating the same step".into()));
                }
                let result = match self.use_tool(&call["function"]).await {
                    Ok(result) => result,
                    Err(halt) => {
                        self.skip(&calls[n..], "The user stopped this.");
                        return Err(halt);
                    }
                };
                self.answer_call(call, &result);
            }
            self.save().map_err(Halt::Failed)?;
        }
        Err(Halt::Failed(format!("Stopped after {MAX_STEPS} steps. Send a message to go on.")))
    }

    fn answer_call(&mut self, call: &Value, result: &str) {
        self.messages
            .push(json!({ "role": "tool", "tool_call_id": call["id"], "content": result }));
    }

    fn skip(&mut self, calls: &[Value], why: &str) {
        for call in calls {
            self.answer_call(call, why);
        }
    }

    /// The next interruption, while something else is going on.
    async fn halted(input: &mut mpsc::UnboundedReceiver<Input>) -> Halt {
        loop {
            match input.recv().await {
                None => return Halt::Closed,
                Some(Input::Interrupt) => return Halt::Stopped,
                Some(_) => {}
            }
        }
    }

    async fn wait_for_model(&mut self) -> Result<(), Halt> {
        let port = self.options.port;
        let ready = async {
            for tried in 0..1200 {
                if chat::healthy(port, &self.options.pass).await {
                    return Ok(());
                }
                if tried == 2 {
                    emit(&Step::Status("Loading the model…".into()));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(Halt::Failed("The model did not load. Its own words are in model.log".into()))
        };
        tokio::select! {
            done = ready => done,
            halt = Self::halted(&mut self.input) => Err(halt),
        }
    }

    /// Looks up whether the quotes of an answer from the web stand on their pages. Gives what is
    /// wrong, for the model; the user sees the outcome when it is the last word.
    async fn evidence(&mut self, answer: &str, again: bool) -> Result<Option<String>, Halt> {
        if !self.looked.read_any() {
            return Ok(None);
        }
        let quotes = web::quotes(answer);
        if quotes.is_empty() {
            if again {
                return Ok(Some(web::NO_QUOTES.into()));
            }
            let what = "Evidence: this answer names none".into();
            emit(&Step::Item(web::card(what, None, false)));
            return Ok(None);
        }
        emit(&Step::Status("Checking the evidence…".into()));
        let args = json!({ "quotes": quotes });
        let found = match self.look("web_check", args).await? {
            Ok(text) => serde_json::from_str::<Value>(&text).unwrap_or_default(),
            Err(e) => {
                emit(&Step::Item(web::card(
                    "Evidence: it could not be checked".into(),
                    Some(e),
                    false,
                )));
                return Ok(None);
            }
        };
        let (all, wrong, listed) = web::verdict(&found);
        let numbers = self.looked.unread_numbers(answer);
        let good = all > 0 && wrong.is_empty() && numbers.is_empty();
        if !good && again {
            return Ok(Some(web::faults(&wrong, &numbers)));
        }
        let mut what =
            format!("Evidence: {} of {all} quotes stand on their pages", all - wrong.len());
        if !numbers.is_empty() {
            what.push_str(&format!(". On no page it read: {}", numbers.join(", ")));
        }
        emit(&Step::Item(web::card(what, Some(listed), good)));
        Ok(None)
    }

    /// Has Slave use a tool of Conduit, and waits for what comes of it.
    async fn look(&mut self, name: &str, args: Value) -> Result<Result<String, String>, Halt> {
        let id = uuid::Uuid::new_v4().to_string();
        emit(&Step::Conduit { id: id.clone(), name: name.into(), args });
        loop {
            match self.input.recv().await {
                None => return Err(Halt::Closed),
                Some(Input::Interrupt) => return Err(Halt::Stopped),
                Some(Input::Conduit { id: of, found }) if of == id => return Ok(found),
                Some(_) => {}
            }
        }
    }

    async fn use_conduit(&mut self, name: &str, args: Value) -> Result<String, Halt> {
        if let Err(problem) = self.looked.may(name, &args) {
            return Ok(format!("Error: {problem}"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut tool = web::shown(name, &args);
        emit(&Step::Item(Item::tool(&id, tool.clone())));
        let found = self.look(name, args).await?;
        tool.status = if found.is_ok() { ToolStatus::Done } else { ToolStatus::Failed };
        let told = match found {
            Ok(text) => {
                self.looked.saw(name, &text);
                tool.output = Some(web::for_user(name, &text));
                text
            }
            Err(e) => {
                self.looked.failed(name);
                tool.output = Some(e.clone());
                format!("Error: {e}")
            }
        };
        emit(&Step::Item(Item::tool(&id, tool)));
        Ok(told)
    }

    /// `rewrite`: the item this answer takes the place of, once it is there as a whole.
    async fn ask_model(&mut self, rewrite: Option<&str>) -> Result<(String, Value), Halt> {
        let mut request = json!({
            "messages": self.messages,
            "tools": tools::definitions(self.options.web, self.options.notes),
            "stream": true,
            "stream_options": { "include_usage": true }
        });
        // some services refuse what they do not know, and each model has its own best settings
        let more = if self.options.service {
            json!({})
        } else {
            json!({
                "max_tokens": 8192,
                "temperature": 0.6, "top_p": 0.95, "top_k": 20,
                // kept, so what the model already read stays the same and is not read again
                "chat_template_kwargs": {
                    "enable_thinking": self.options.thinking, "preserve_thinking": true
                }
            })
        };
        if !self.options.served.is_empty() {
            request["model"] = json!(self.options.served);
        }
        if let (Some(request), Value::Object(more)) = (request.as_object_mut(), more) {
            request.extend(more);
        }
        let mut answer = chat::Answer::default();
        let mut id = uuid::Uuid::new_v4().to_string();
        if rewrite.is_some() {
            emit(&Step::Status("Correcting the answer…".into()));
        }
        let asked =
            chat::ask(self.options.port, &self.options.pass, &request, &mut answer, |piece| {
                match piece {
                    chat::Piece::Text(_) if rewrite.is_some() => {}
                    chat::Piece::Text(text) => emit(&Step::Delta { id: id.clone(), text }),
                    chat::Piece::Status(status) => emit(&Step::Status(status)),
                }
            });
        let end = tokio::select! {
            done = asked => done.map_err(Halt::Failed),
            halt = Self::halted(&mut self.input) => Err(halt),
        };
        if let (Some(old), Err(_)) = (rewrite, &end) {
            // half a correction does not replace a whole answer
            emit(&Step::Status(String::new()));
            answer.text.clear();
            id = old.into();
        } else if let (Some(old), true) = (rewrite, answer.calls.is_empty()) {
            id = old.into();
        }
        let text = answer.text.trim();
        if !text.is_empty() {
            emit(&Step::Item(Item::text(&id, ItemKind::Text, text)));
        }
        if let Err(halt) = end {
            // what was said so far stays; a half-written tool call does not
            if !text.is_empty() {
                self.messages.push(json!({ "role": "assistant", "content": text }));
            }
            return Err(halt);
        }
        if let Some(used) = answer.tokens {
            self.usage.context_used = Some(used);
            emit(&Step::Usage(self.usage.clone()));
            emit(&Step::Spent(answer.spent));
        }
        let mut message = json!({ "role": "assistant", "content": answer.text });
        if !answer.details.is_empty() {
            message["reasoning_details"] = json!(answer.details);
        } else if !answer.reasoning.is_empty() {
            // mlx-lm wants it back under another name than it gives it; services under their own
            let name =
                if self.options.service { &*answer.reasoning_as } else { "reasoning_content" };
            message[name] = json!(answer.reasoning);
        }
        if !answer.calls.is_empty() {
            message["tool_calls"] = json!(answer.calls);
        }
        Ok((id, message))
    }

    /// Runs one tool, asking the user first when it changes something or leaves the project.
    async fn use_tool(&mut self, function: &Value) -> Result<String, Halt> {
        let name = function["name"].as_str().unwrap_or_default();
        let args = match &function["arguments"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
            other => other.clone(),
        };
        let its = |on: bool, tools: [&str; 2]| on && tools.contains(&name);
        if its(self.options.web, web::TOOLS) || its(self.options.notes, web::NOTES) {
            return self.use_conduit(name, args).await;
        }
        let plan = match tools::plan(&self.options.project, name, &args) {
            Ok(plan) => plan,
            Err(problem) => return Ok(format!("Error: {problem}")),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let mut tool = plan.shown();
        if plan.asks() {
            let approval = uuid::Uuid::new_v4().to_string();
            tool.status = ToolStatus::Waiting;
            tool.approval = Some(approval.clone());
            emit(&Step::Item(Item::tool(&id, tool.clone())));
            let allowed = self.decision(&approval).await?;
            tool.approval = None;
            if !allowed {
                tool.status = ToolStatus::Denied;
                emit(&Step::Item(Item::tool(&id, tool)));
                return Ok("The user did not allow this. Do not try it another way; ask what they want instead.".into());
            }
            tool.status = ToolStatus::Running;
        }
        emit(&Step::Item(Item::tool(&id, tool.clone())));
        let done = tokio::select! {
            done = plan.run(&self.options.project) => done,
            halt = Self::halted(&mut self.input) => {
                tools::end_command();
                return Err(halt);
            }
        };
        Ok(finish(&id, tool, done))
    }

    async fn decision(&mut self, approval: &str) -> Result<bool, Halt> {
        loop {
            match self.input.recv().await {
                None => return Err(Halt::Closed),
                Some(Input::Interrupt) => return Err(Halt::Stopped),
                Some(Input::Decide { approval: id, allow }) if id == approval => return Ok(allow),
                Some(_) => {}
            }
        }
    }
}

fn finish(id: &str, mut tool: Tool, done: tools::Done) -> String {
    tool.status = if done.ok { ToolStatus::Done } else { ToolStatus::Failed };
    tool.output = done.shown;
    emit(&Step::Item(Item::tool(id, tool)));
    done.told
}

fn system(options: &Options) -> String {
    let project: &Path = &options.project;
    let guide = ["AGENTS.md", "CLAUDE.md"]
        .iter()
        .find_map(|name| std::fs::read_to_string(project.join(name)).ok())
        .map(|text| text.chars().take(6000).collect::<String>())
        .map(|text| format!("\n\nThe project's own guide:\n{text}"))
        .unwrap_or_default();
    let role = if options.role.is_empty() {
        String::new()
    } else {
        format!("\n\nYour role, as the user set it:\n{}", options.role)
    };
    let web = if options.web { web::rules(&options.today) } else { NO_WEB.into() };
    let notes = if options.notes { web::HOW_NOTES } else { "" };
    format!("{RULES}\n\n{web}\n\n{notes}The project is {}.{role}{guide}", project.display())
}

/// A message as the model gets it.
fn shown(text: &str, pictures: &[String]) -> Value {
    if pictures.is_empty() {
        return json!(text);
    }
    let picture = |url| json!({ "type": "image_url", "image_url": { "url": url } });
    let mut parts: Vec<Value> = pictures.iter().map(picture).collect();
    parts.push(json!({ "type": "text", "text": text }));
    json!(parts)
}

fn size(messages: &[Value]) -> u64 {
    // about three characters a token, in code; a picture takes 1,600 however it is written
    let one = |m: &Value| match m["content"].as_array() {
        Some(parts) => parts
            .iter()
            .map(|p| p["text"].as_str().map_or(1_600, |t| t.chars().count() as u64 / 3))
            .sum(),
        None => m.to_string().chars().count() as u64 / 3,
    };
    messages.iter().map(one).sum()
}

/// Makes room: old results and old thoughts first, then whole steps. The rules, the first request
/// and the latest messages stay.
fn shorten(messages: &mut Vec<Value>, context: u64) {
    const LATEST: usize = 6;
    let old = messages.len().saturating_sub(LATEST);
    for message in &mut messages[..old] {
        if let Some(fields) = message.as_object_mut() {
            for name in ["reasoning_content", "reasoning", "reasoning_details"] {
                fields.remove(name);
            }
        }
        if let Some(parts) = message["content"].as_array() {
            let text = parts.iter().find_map(|p| p["text"].as_str()).unwrap_or_default();
            message["content"] = json!(format!("(a picture that is no longer shown)\n{text}"));
        }
        if message["role"] == "tool" {
            let text = message["content"].as_str().unwrap_or_default();
            if text.chars().count() > 300 {
                let start: String = text.chars().take(200).collect();
                message["content"] = json!(format!("{start}\n(cut; use the tool again if needed)"));
            }
        }
    }
    let target = context / 2;
    while size(messages) > target && messages.len() > LATEST + 2 {
        messages.remove(2);
        // a result does not stand without the call before it
        while messages.len() > 3 && messages[2]["role"] == "tool" {
            messages.remove(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_picture_makes_room_and_its_words_stay() {
        let url = format!("data:image/png;base64,{}", "A".repeat(3_000_000));
        let mut messages = vec![json!({"role": "user", "content": shown("WHAT IS IT", &[url])})];
        messages.extend((0..8).map(|n| json!({"role": "assistant", "content": n.to_string()})));

        let before = size(&messages);
        shorten(&mut messages, 32_768);

        assert!((1_600..2_000).contains(&before), "it is not counted by its letters: {before}");
        assert_eq!(messages[0]["content"], "(a picture that is no longer shown)\nWHAT IS IT");
    }

    #[test]
    fn making_room_keeps_the_rules_the_request_and_whole_steps() {
        let mut messages = vec![
            json!({"role": "system", "content": "RULES"}),
            json!({"role": "user", "content": "THE GOAL"}),
        ];
        for n in 0..40 {
            messages.push(
                json!({"role": "assistant", "content": format!("step {n} {}", "x".repeat(900)),
                "reasoning_content": "hm", "tool_calls": [{"id": n}]}),
            );
            messages.push(json!({"role": "tool", "tool_call_id": n, "content": "y".repeat(5000)}));
        }

        shorten(&mut messages, 16_000);

        assert!(size(&messages) <= 16_000, "{}", size(&messages));
        assert_eq!(messages[0]["content"], "RULES");
        assert_eq!(messages[1]["content"], "THE GOAL");
        assert_eq!(messages[2]["role"], "assistant", "no result without its call");
        assert_eq!(messages.last().unwrap()["content"], "y".repeat(5000), "the latest is whole");
    }
}
