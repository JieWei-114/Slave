//! A team: the chat's agent leads and gives parts of the work to the agents the user picked. The
//! lead is offered one MCP tool, `delegate`; each task becomes a chat of its own under the lead's,
//! and only its conclusion goes back, so the lead's context stays small.
//!
//! The tool's program is Slave itself (`run_if_asked`), which only passes lines between the lead
//! and this runtime.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot};

use super::conduit;
use super::copy::{self, Copy, Taken};
use super::extras;
use super::hands;
use super::{Ask, Runtime, end, lock, now};
use crate::config::AgentKind;
use crate::rules::{self, Rule};
use crate::store::Chat;
use crate::types::{Action, Item, ItemKind, Member, Review, Spent, ToolStatus, Usage};

pub const FLAG: &str = "--team-tool";
/// As the agents know it: tools of this server are Slave's own.
pub const SERVER: &str = "team";

const MAX_TASKS: usize = 6;
/// What the lead is given of one helper's answer.
const MAX_ANSWER: usize = 8_000;

#[derive(Default)]
pub(super) struct Team {
    /// Where the tool reaches this runtime; made with the first lead.
    socket: tokio::sync::OnceCell<PathBuf>,
}

impl Drop for Team {
    fn drop(&mut self) {
        if let Some(socket) = self.socket.get() {
            let _ = std::fs::remove_file(socket);
        }
    }
}

#[derive(Deserialize)]
struct Tasks {
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Task {
    /// One of the user's kinds of work: the rules say who does it.
    #[serde(default)]
    work: Option<String>,
    #[serde(default)]
    agent: Option<String>,
    task: String,
    #[serde(default)]
    changes: bool,
    /// Goes on with this helper: its number in the chat, from 1.
    #[serde(default)]
    follow_up: Option<usize>,
}

/// One agent's part, however it came about.
#[derive(Clone)]
pub(super) struct Job {
    pub agent: String,
    pub shown: String,
    pub told: String,
    pub changes: bool,
    pub follow_up: Option<usize>,
    pub note: String,
    /// Works there, and not in the folder itself.
    pub copy: Option<PathBuf>,
    /// As data URLs.
    pub pictures: Vec<String>,
    /// Works in the place of the one that waits for it, and does not wait for one of its own.
    pub lent: bool,
}

/// A job that is shown under the lead, and not begun.
pub(super) struct Begun {
    job: Job,
    number: usize,
    name: String,
    child: Chat,
    item: Item,
    _engaged: Engaged,
}

impl Begun {
    pub fn chat(&self) -> &str {
        &self.child.id
    }
}

/// What the user does with a change.
#[derive(Clone, Copy, PartialEq)]
enum Decision {
    Take,
    Leave,
    Undo,
}

/// A helper has one task at a time; this one is over when this goes.
struct Engaged(Arc<Mutex<HashSet<String>>>, String);

impl Drop for Engaged {
    fn drop(&mut self) {
        lock(&self.0).remove(&self.1);
    }
}

pub(super) struct Outcome {
    pub agent: String,
    /// The helper's number in the chat, for a follow-up.
    pub number: usize,
    pub name: String,
    pub status: ToolStatus,
    pub answer: String,
    /// Its card under the lead.
    pub item: Item,
}

const CHECK: &str = "You check another assistant's work. Below are the task it was given, its \
answer, and what it really did as Slave saw it. Test the claims against the files; run the tests \
if there are any. Look for what is wrong, missing, or done beyond the task, not for matters of \
taste. Do not change any file. Begin your last message with the one word OK or PROBLEM; after \
PROBLEM, list each fault with file and line and how you know. Under 3000 characters.";

pub(super) const LOOK: &str = "Do not change any file; an edit will be refused.";
const CHANGE: &str = "Make the change in the files and check that it works.";
const ALONE: &str = "Others change other parts at the same time, so you work in a copy of the \
project that only you change: write there and nowhere else, there is no network, and nobody can be \
asked. Read CLAUDE.md or AGENTS.md first if there is one. Commit nothing: what differs at the end \
is shown to the user.";

fn briefing(task: &Task, alone: bool) -> String {
    let mode = if task.changes { CHANGE } else { LOOK };
    let mode = if alone { format!("{mode} {ALONE}") } else { mode.into() };
    if task.follow_up.is_some() {
        return format!(
            "{mode} Again, only your last message is seen.\n\nThe task:\n\n{}",
            task.task
        );
    }
    format!(
        "You are helping another assistant with one part of its work. {mode} Do only what is \
asked. Your last message is all it will see, so put the conclusion there, in under 6000 \
characters: what you found or did, with file paths and line numbers, and what you are not sure \
of.\n\nThe task:\n\n{}",
        task.task
    )
}

/// Becomes the tool when this process was started as one: lines in, lines out.
pub fn run_if_asked() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(FLAG) {
        return;
    }
    let done = pass_on(args.next().unwrap_or_default(), args.next().unwrap_or_default());
    if let Err(e) = &done {
        eprintln!("{e}");
    }
    std::process::exit(i32::from(done.is_err()));
}

#[tokio::main(flavor = "current_thread")]
async fn pass_on(socket: String, token: String) -> std::io::Result<()> {
    let (mut from, mut to) = UnixStream::connect(socket).await?.into_split();
    to.write_all(format!("{token}\n").as_bytes()).await?;
    // whichever side goes, the other has no more use for this process
    tokio::select! {
        done = async { tokio::io::copy(&mut tokio::io::stdin(), &mut to).await } => done.map(drop),
        done = async {
            let mut lines = BufReader::new(&mut from).lines();
            let mut out = tokio::io::stdout();
            while let Some(line) = lines.next_line().await? {
                out.write_all(format!("{line}\n").as_bytes()).await?;
                out.flush().await?;
            }
            Ok(())
        } => done,
    }
}

impl Runtime {
    /// Who may help in a chat. The lead's process starts anew with the next message, to know it.
    pub fn set_team(&self, id: &str, team: &[String]) -> Result<(), String> {
        let chat = lock(&self.store).chat(id)?;
        if chat.parent.is_some() {
            return Err("a helper has no team of its own".into());
        }
        for agent in team {
            self.agent_for(agent, &chat.project)?;
        }
        let mut live = lock(&self.live);
        if self.busy(&live, id) {
            return Err("the agent is still working".into());
        }
        lock(&self.store).set_team(id, team)?;
        if let Some(live) = live.remove(id) {
            end(live.pid);
        }
        Ok(())
    }

    pub fn members(&self, lead: &str) -> Result<Vec<String>, String> {
        lock(&self.store).members(lead)
    }

    /// The arguments that give an agent these tool servers.
    pub(super) async fn tool_args(
        self: &Arc<Self>,
        kind: AgentKind,
        token: &str,
        servers: &[&str],
    ) -> Result<Vec<String>, String> {
        // a helper may take long, and may wait for the user
        const SECONDS: u64 = 7_200;
        if servers.is_empty() || kind.own() {
            return Ok(vec![]);
        }
        let socket = self.team.socket.get_or_try_init(|| async { self.listen() }).await?;
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        let args = |server: &str| json!([FLAG, socket, format!("{server} {token}")]);
        Ok(if kind == AgentKind::ClaudeCli {
            let entry = |server: &&str| {
                let entry = json!({ "command": program, "args": args(server),
                    "timeout": SECONDS * 1000, "alwaysLoad": true });
                ((*server).to_owned(), entry)
            };
            let list: serde_json::Map<_, _> = servers.iter().map(entry).collect();
            let allowed: Vec<_> = servers.iter().map(|server| format!("mcp__{server}")).collect();
            vec![
                format!("--mcp-config={}", json!({ "mcpServers": list })),
                format!("--allowedTools={}", allowed.join(",")),
            ]
        } else {
            // values are TOML, where these strings and lists are written as in JSON
            let settings = |server: &&str| {
                [
                    format!("command={}", json!(program)),
                    format!("args={}", args(server)),
                    format!("tool_timeout_sec={SECONDS}"),
                    "default_tools_approval_mode=\"approve\"".into(),
                ]
                .map(|setting| format!("mcp_servers.{server}.{setting}"))
            };
            servers.iter().flat_map(settings).flat_map(|s| ["-c".into(), s]).collect()
        })
    }

    fn listen(self: &Arc<Self>) -> Result<PathBuf, String> {
        // the user's own temporary folder: a socket's path may only be about 100 characters
        let name = format!("slave-{}.sock", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let path = std::env::temp_dir().join(name);
        let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let runtime = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Some(runtime) = runtime.upgrade() else { break };
                tokio::spawn(runtime.serve_tool(stream));
            }
        });
        Ok(path)
    }

    /// The chat whose agent was given this token.
    fn lead(&self, token: &str) -> Option<String> {
        let live = lock(&self.live);
        live.iter().find(|(_, l)| !token.is_empty() && l.token == token).map(|(id, _)| id.clone())
    }

    async fn serve_tool(self: Arc<Self>, stream: UnixStream) {
        let (from, mut to) = stream.into_split();
        let mut lines = BufReader::new(from).lines();
        let Ok(Some(first)) = lines.next_line().await else { return };
        let (server, token) = first.split_once(' ').unwrap_or_default();
        let token = token.to_owned();
        let Some(lead) = self.lead(&token) else { return };
        if server == conduit::SERVER {
            return self.serve_conduit(&lead, lines, to).await;
        }
        if let Some(id) = server.strip_prefix(extras::PREFIX) {
            return self.serve_extra(&lead, id, lines, to).await;
        }
        let hands = server == hands::SERVER;
        let (answers, mut outbox) = mpsc::unbounded_channel::<Value>();
        tokio::spawn(async move {
            while let Some(answer) = outbox.recv().await {
                if to.write_all(format!("{answer}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(request) = serde_json::from_str::<Value>(&line) else { continue };
            let id = request["id"].clone();
            if id.is_null() {
                continue;
            }
            let (runtime, lead, answers) = (self.clone(), lead.clone(), answers.clone());
            // a call takes minutes; others are answered in the meantime
            tokio::spawn(async move {
                let answer = match runtime.answer_tool(&lead, hands, &request).await {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    Err(e) => json!({ "jsonrpc": "2.0", "id": id,
                        "error": { "code": -32601, "message": e } }),
                };
                let _ = answers.send(answer);
            });
        }
        // the lead's process is gone: nobody waits for its helpers any more
        if self.lead(&token).is_none() {
            self.stop_members(&lead);
        }
    }

    async fn answer_tool(
        self: &Arc<Self>,
        lead: &str,
        hands: bool,
        request: &Value,
    ) -> Result<Value, String> {
        let params = &request["params"];
        match request["method"].as_str().unwrap_or_default() {
            "initialize" => Ok(json!({
                "protocolVersion": params["protocolVersion"],
                "capabilities": { "tools": {} },
                "serverInfo": { "name": SERVER, "version": env!("CARGO_PKG_VERSION") },
            })),
            "ping" => Ok(json!({})),
            "tools/list" if hands => Ok(json!({ "tools": self.hands(lead)? })),
            "tools/list" => {
                let chat = lock(&self.store).chat(lead)?;
                let tool =
                    if chat.parent.is_some() { self.ask_tool(&chat) } else { self.tool(lead) };
                Ok(json!({ "tools": [tool?] }))
            }
            "tools/call" if hands => {
                let name = params["name"].as_str().unwrap_or_default();
                Ok(told(self.use_hand(lead, name, &params["arguments"]).await))
            }
            "tools/call" if matches!(params["name"].as_str(), Some("delegate" | "ask")) => {
                let done = if params["name"] == "ask" {
                    self.ask(lead, &params["arguments"]).await
                } else {
                    self.delegate(lead, &params["arguments"]).await
                };
                Ok(told(done))
            }
            other => Err(format!("unknown: {other}")),
        }
    }

    fn tool(&self, lead: &str) -> Result<Value, String> {
        let team = lock(&self.store).chat(lead)?.team;
        let name = |id: &String| self.config().agent(id).map_or(id.clone(), |a| a.name.clone());
        let mut rules = self.rules()?;
        rules.retain(|rule| rule.agents.iter().any(|a| team.contains(a)));
        let by_rule: String = rules
            .iter()
            .map(|rule| {
                let who = rule.agents.iter().find(|a| team.contains(a)).map(name);
                format!("\n- \"{}\": {}", rule.work, who.unwrap_or_default())
            })
            .collect();
        let by_rule = if by_rule.is_empty() {
            by_rule
        } else {
            format!(
                "\nThe user decided who does which work. More than a small step of one of these \
kinds goes to them: give `work` instead of `agent`. Slave picks the agent, takes the next if it \
fails, and has the result checked where the user wants that.{by_rule}"
            )
        };
        let kinds: Vec<&String> = rules.iter().map(|rule| &rule.work).collect();
        let config = self.config();
        let agents = team.iter().filter_map(|id| config.agent(id));
        let list: String =
            agents.map(|a| format!("\n- `{}` ({}): {}", a.id, a.name, a.about)).collect();
        Ok(json!({
            "name": "delegate",
            "description": format!(
                "Give a part of the work to a helper. It already works in this project folder, so \
        name files relative to it. You get back only its conclusion.\n\
        Do the work yourself unless one of these holds. A helper costs about 10k tokens before it has read \
        a single file, and it reads again what you have already read.\n\
        - It means reading much (roughly ten files or more) for a short answer.\n\
        - It is a large part that does not depend on the rest.\n\
        - It is long and simple, and a much cheaper helper can do it.\n\
        - The decision is risky, and you want a second opinion that did not see yours.\n\
        - The user asked for it.\n\
        Never for a small edit, a single file, or a command you could run. Tasks of one call run at the \
        same time. Two or more that change files each work in a copy of the folder; the user looks at each result \
        and takes it into the folder or not, and you are told which. So give them parts that do not touch the same lines, \
        and check the whole when they are in. Check what matters in the answers. To ask more \
        about an answer, give `follow_up` the number it came with: that helper still knows what it read, a new one starts \
        from nothing.\n\
        Your helpers:{list}{by_rule}"),
            "inputSchema": { "type": "object", "required": ["tasks"], "properties": { "tasks": {
                "type": "array", "minItems": 1, "maxItems": MAX_TASKS, "items": {
                    "type": "object", "required": ["task"], "properties": {
                        "work": { "type": "string", "enum": kinds },
                        "agent": { "type": "string", "enum": team,
                            "description": "Only when no kind of `work` fits, or for a follow-up" },
                        "task": { "type": "string", "description": "All it needs to know: the goal, the \
        files to start from, what is already ruled out, and what to answer with. It sees nothing of this conversation." },
                        "changes": { "type": "boolean", "description":
                            "true if it is to change files; otherwise it can only look" },
                        "follow_up": { "type": "integer", "description":
                            "The number of a helper that worked before, to go on with it" }
                    } } } } },
        }))
    }

    /// Who may do a task, best first, and who checks it.
    fn who(
        &self,
        chat: &Chat,
        task: &Task,
        installed: &[String],
    ) -> Result<(Vec<String>, Option<String>), String> {
        let may = |id: &String| {
            chat.team.contains(id)
                && installed.contains(id)
                && self.agent_for(id, &chat.project).is_ok()
        };
        let Some(work) = &task.work else {
            let agent = task.agent.clone().ok_or("give `work` or `agent`")?;
            if !chat.team.contains(&agent) {
                let team = chat.team.join(", ");
                return Err(format!("`{agent}` is not in the team; it is: {team}"));
            }
            return Ok((vec![agent], None));
        };
        let rules = self.rules()?;
        let rule = rules.into_iter().find(|rule| rule.work == *work);
        let mut rule = rule.ok_or(format!("the user has no rule for \"{work}\""))?;
        rule.agents.retain(may);
        if rule.agents.is_empty() {
            return Err(format!("nobody who does \"{work}\" may be used here; do it yourself"));
        }
        Ok((rule.agents, rule.check.filter(may)))
    }

    async fn delegate(self: &Arc<Self>, lead: &str, args: &Value) -> Result<String, String> {
        let Tasks { tasks } = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        if tasks.is_empty() || tasks.len() > MAX_TASKS {
            return Err(format!("give 1 to {MAX_TASKS} tasks at a time"));
        }
        let turn = self.turn(lead).ok_or("the user stopped this")?;
        let installed: Vec<String> = self
            .agents()
            .await
            .into_iter()
            .filter(|(_, there)| *there)
            .map(|(a, _)| a.id)
            .collect();
        let (chat, items) = {
            let store = lock(&self.store);
            (store.chat(lead)?, store.items(lead)?)
        };
        let asked = items.iter().rev().take_while(|i| i.kind != ItemKind::User);
        let used = asked.filter(|i| i.kind == ItemKind::Member).count();
        let most = self.config().limits.parts_a_message;
        if used + tasks.len() > most {
            return Err(format!(
                "{used} of {most} tasks for this message are used. Go on yourself, or tell \
the user what is left."
            ));
        }
        let who = tasks.iter().map(|task| self.who(&chat, task, &installed));
        let who = who.collect::<Result<Vec<_>, _>>()?;
        // all are shown at once, in the order given
        let mut working = vec![];
        let (mut copies, why) = self.copies_for(&chat, &tasks).await;
        for (task, (mut agents, check)) in tasks.into_iter().zip(who) {
            let copy = if task.changes { copies.pop() } else { None };
            let place = copy.as_ref().map(|c| c.project.clone());
            let first = self.start(
                &chat,
                Job {
                    agent: agents.remove(0),
                    shown: task.task.clone(),
                    told: briefing(&task, copy.is_some()),
                    changes: task.changes,
                    follow_up: task.follow_up,
                    note: if task.changes { why.clone() } else { String::new() },
                    copy: place,
                    pictures: vec![],
                    lent: false,
                },
            );
            let (runtime, chat) = (self.clone(), chat.clone());
            working.push(tokio::spawn(async move {
                match first {
                    Ok(first) => {
                        runtime.see_through(turn, &chat, &task, first, agents, check, copy).await
                    }
                    Err(e) => format!("## It could not start\n{e}"),
                }
            }));
        }
        let mut answers = vec![];
        for work in working {
            answers.push(work.await.map_err(|e| e.to_string())?);
        }
        Ok(answers.join("\n\n"))
    }

    /// One task to its end: the next agent when one fails, the check, and one round of repair.
    #[allow(clippy::too_many_arguments)]
    async fn see_through(
        self: &Arc<Self>,
        turn: u64,
        chat: &Chat,
        task: &Task,
        first: Begun,
        others: Vec<String>,
        check: Option<String>,
        copy: Option<Copy>,
    ) -> String {
        let place = copy.as_ref().map(|c| c.project.clone());
        let (mut told, last) =
            self.to_the_end(turn, chat, task, first, others, check, place.as_ref()).await;
        if let Some(copy) = copy {
            self.leave(&copy.project);
            told = format!("{told}\n[Slave: {}]", self.review(turn, chat, copy, last).await);
        }
        told
    }

    #[allow(clippy::too_many_arguments)]
    async fn to_the_end(
        self: &Arc<Self>,
        turn: u64,
        chat: &Chat,
        task: &Task,
        first: Begun,
        others: Vec<String>,
        check: Option<String>,
        place: Option<&PathBuf>,
    ) -> (String, Outcome) {
        let wanted = || self.turn(&chat.id) == Some(turn);
        let section = |o: &Outcome, what: &str| {
            format!("## Helper {}, {}{what}\n{}", o.number, o.name, o.answer)
        };
        let mut done = self.finish(turn, first).await;
        for agent in others {
            if done.status != ToolStatus::Failed || !wanted() {
                break;
            }
            let job = Job {
                agent,
                shown: task.task.clone(),
                told: format!(
                    "{}\n\nAnother assistant began this and failed; it may have left changes in the \
files. The end of its answer:\n{}",
                    briefing(task, place.is_some()),
                    done.answer
                ),
                changes: task.changes,
                follow_up: None,
                note: format!("instead of {}", done.name),
                copy: place.cloned(),
                pictures: vec![],
                lent: false,
            };
            match self.start(chat, job) {
                Ok(begun) => done = self.finish(turn, begun).await,
                Err(e) => done.answer = format!("{}\n[Slave: {e}]", done.answer),
            }
        }
        let mut told = section(&done, "");
        let check = check.filter(|c| *c != done.agent && done.status == ToolStatus::Done);
        let Some(checker) = check else { return (told, done) };
        let mut checked: Option<Outcome> = None;
        for round in 0..2 {
            if !wanted() {
                break;
            }
            let job = Job {
                agent: checker.clone(),
                shown: format!("Check: {}", task.task),
                told: format!(
                    "{CHECK}\n\nThe task:\n{}\n\nIts answer:\n{}",
                    task.task, done.answer
                ),
                changes: false,
                follow_up: checked.as_ref().map(|c| c.number),
                note: format!("checks {}", done.name),
                copy: place.cloned(),
                pictures: vec![],
                lent: false,
            };
            let Ok(begun) = self.start(chat, job) else { break };
            let verdict = self.finish(turn, begun).await;
            told = format!("{told}\n\n{}", section(&verdict, ", checked this"));
            let problem = verdict.status == ToolStatus::Done && says_problem(&verdict.answer);
            if !problem || round == 1 || !wanted() {
                break;
            }
            let job = Job {
                agent: done.agent.clone(),
                shown: format!("Repair what {} found", verdict.name),
                told: format!(
                    "{} Another assistant checked your work and found faults. Look at each: repair \
it if it is right, say why if it is not. Then give your whole answer again, corrected.\n\n{}",
                    if task.changes { CHANGE } else { LOOK },
                    verdict.answer
                ),
                changes: task.changes,
                follow_up: Some(done.number),
                note: format!("after {}'s check", verdict.name),
                copy: place.cloned(),
                pictures: vec![],
                lent: false,
            };
            let Ok(begun) = self.start(chat, job) else { break };
            done = self.finish(turn, begun).await;
            told = format!("{told}\n\n{}", section(&done, ", after that check"));
            if done.status != ToolStatus::Done {
                break;
            }
            checked = Some(verdict);
        }
        (told, done)
    }

    /// Offline ones lie where no agent that needs the internet can read.
    pub(super) fn copies_in(&self, offline: bool) -> PathBuf {
        if offline { self.data.join("local/copies") } else { self.data.join("copies") }
    }

    /// A copy for each task that changes files, when there are several. Without them they take
    /// turns in the folder, and the second value says why.
    async fn copies_for(&self, chat: &Chat, tasks: &[Task]) -> (Vec<Copy>, String) {
        let wanted = tasks.iter().filter(|t| t.changes).count();
        if wanted < 2 {
            return (vec![], String::new());
        }
        let made = async {
            let project = self.config().project(&chat.project)?;
            let offline = self.offline(&chat.project)?;
            let kind = if offline { AgentKind::Local } else { AgentKind::ClaudeCli };
            let (closed, copies) = (self.closed_to(kind, offline)?, self.copies_in(offline));
            let make =
                move || (0..wanted).map(|_| Copy::make(&copies, &project, &closed)).collect();
            tokio::task::spawn_blocking(make).await.map_err(|e| e.to_string())?
        };
        match made.await {
            Ok(copies) => (copies, String::new()),
            Err(e) => (vec![], format!("takes turns: {e}")),
        }
    }

    /// Nobody works in this copy any more. Who goes on later does so in the folder, and is told
    /// anew what was said: an agent knows its conversation only in the place it was held.
    fn leave(&self, place: &PathBuf) {
        // not with the store in the same moment: others hold that and look here
        let gone: Vec<String> =
            lock(&self.copies).extract_if(|_, p| p == place).map(|(id, _)| id).collect();
        for id in gone {
            let _ = lock(&self.store).forget_places(&id);
        }
    }

    /// Shows the user what was changed in a copy, and waits for what they do with it. Gives what
    /// the lead is to know.
    async fn review(&self, turn: u64, lead: &Chat, copy: Copy, done: Outcome) -> String {
        let finished = tokio::task::spawn_blocking(move || copy.finish()).await;
        let say = |text: &str| {
            // unless the chat was deleted in the meantime
            if lock(&self.store).chat(&lead.id).is_ok() {
                let id = uuid::Uuid::new_v4().to_string();
                self.show(&lead.id, Item::text(id, ItemKind::Note, text));
            }
        };
        let copy::Finished { change, left } =
            match finished.map_err(|e| e.to_string()).and_then(|finished| finished) {
                Ok(finished) => finished,
                Err(e) => {
                    let told = format!("{}'s changes could not be shown: {e}", done.name);
                    say(&told);
                    return format!("they are NOT in the folder. {told}");
                }
            };
        let mut apart = String::new();
        if !left.is_empty() {
            let left: Vec<_> = left.iter().map(|path| path.display().to_string()).collect();
            apart = format!(
                "{} made a git repository of its own, which cannot be brought in with its changes. It is in {}{}",
                done.name,
                left.join("; "),
                if change.is_some() { " until its changes are brought in or left out" } else { "" }
            );
            say(&apart);
            apart.push_str(". ");
        }
        let Some(change) = change else {
            return format!("{apart}it changed no file that git keeps track of");
        };
        let mut item = done.item;
        // deleted in the meantime
        if lock(&self.store).chat(&lead.id).is_err() {
            for offline in [false, true] {
                copy::forget(&self.copies_in(offline), &change.id);
            }
            return String::new();
        }
        if let Some(member) = &mut item.member {
            member.change = Some(change);
        }
        let (sender, mut settled) = oneshot::channel();
        lock(&self.reviews).insert(item.id.clone(), sender);
        self.show(&lead.id, item.clone());
        let change = loop {
            tokio::select! {
                change = &mut settled => break change.ok(),
                () = tokio::time::sleep(Duration::from_millis(500)) => {
                    if self.turn(&lead.id) != Some(turn) {
                        break None;
                    }
                }
            }
        };
        lock(&self.reviews).remove(&item.id);
        let Some(change) = change else {
            return format!("{apart}the user has not decided on its changes");
        };
        let files = change.files.join("; ");
        let what = match change.review {
            Review::Taken => format!("the user took its changes; now in the folder: {files}"),
            _ if !change.clash.is_empty() => format!(
                "its changes are NOT in the folder: they touch the same lines as what is there \
now, in {}. If they are still wanted, do them again on the files as they are",
                change.clash.join("; ")
            ),
            _ => "the user looked at its changes and left them out; they are NOT in the folder. \
Do not do them again without asking"
                .into(),
        };
        format!("{apart}{what}")
    }

    /// The user takes a change into the folder, or leaves it out. One that clashes goes on
    /// waiting, and says with what.
    pub async fn settle(
        &self,
        lead: &str,
        item: &str,
        take: bool,
        who: &str,
    ) -> Result<(), String> {
        self.settled(lead, item, if take { Decision::Take } else { Decision::Leave }, who).await
    }

    /// Takes a change out of the folder again. What was changed in other places since stays.
    pub async fn undo(&self, lead: &str, item: &str, who: &str) -> Result<(), String> {
        self.settled(lead, item, Decision::Undo, who).await
    }

    async fn settled(
        &self,
        lead: &str,
        item: &str,
        what: Decision,
        who: &str,
    ) -> Result<(), String> {
        let chat = lock(&self.store).chat(lead)?;
        let folder = lock(&self.changing).entry(chat.project.clone()).or_default().clone();
        let _alone =
            folder.try_lock().map_err(|_| "the files are being changed; try again in a moment")?;
        // read with the folder held: a second press finds it settled
        let items = lock(&self.store).items(lead)?;
        let item = items.into_iter().find(|i| i.id == item);
        let mut item = item.ok_or("this is not in the chat")?;
        let change = item.member.as_mut().and_then(|m| m.change.as_mut());
        let undo = what == Decision::Undo;
        let change = change.filter(|c| match what {
            Decision::Undo => c.review == Review::Taken && c.undo.is_some(),
            Decision::Take | Decision::Leave => c.review == Review::Waiting,
        });
        let change = change.ok_or("this was answered already")?;
        let offline = self.offline(&chat.project)?;
        let copies = [offline, !offline].map(|o| self.copies_in(o));
        // the folder may have been closed to online agents since
        let copies = copies.iter().find(|c| c.join(&change.id).exists()).unwrap_or(&copies[0]);
        let mut trees = None;
        if what != Decision::Leave {
            let project = self.config().project(&chat.project)?;
            let kind = if offline { AgentKind::Local } else { AgentKind::ClaudeCli };
            let (closed, copies, wanted) =
                (self.closed_to(kind, offline)?, copies.clone(), change.turned(undo));
            if undo && !copies.join(&change.id).exists() {
                return Err(format!("it can be undone for {} days; that is over", copy::UNDO_DAYS));
            }
            let work = move || copy::take(&copies, &project, &closed, &wanted);
            let taken = tokio::task::spawn_blocking(work).await.map_err(|e| e.to_string())??;
            match taken {
                Taken::Clash(files) if undo => {
                    return Err(format!(
                        "Nothing was undone: the same lines were changed since in {}",
                        files.join(", ")
                    ));
                }
                Taken::Clash(files) => {
                    change.clash = files;
                    self.show(lead, item);
                    return Ok(());
                }
                Taken::Yes(done) => trees = done,
            }
            change.clash.clear();
        }
        change.review = if what == Decision::Take { Review::Taken } else { Review::Left };
        change.undone = undo;
        change.undo = trees.filter(|_| what == Decision::Take);
        if change.undo.is_none() {
            copy::forget(copies, &change.id);
        }
        let settled = change.clone();
        let whose = item.member.as_ref().map(|m| m.agent.clone()).unwrap_or_default();
        let id = item.id.clone();
        self.show(lead, item);
        if let Some(wait) = lock(&self.reviews).remove(&id) {
            let _ = wait.send(settled.clone());
        }
        let did = match what {
            Decision::Take => "took",
            Decision::Leave => "left out",
            Decision::Undo => "took out again",
        };
        let what = format!("{did} the changes of {whose}: {}", settled.files.join(", "));
        self.log(who, lead, &chat.project, &what, "")
    }

    /// With a chat goes what waits in it.
    pub(super) fn forget_changes(&self, lead: &str) {
        let items = lock(&self.store).items(lead).unwrap_or_default();
        for change in items.into_iter().filter_map(|i| i.member?.change) {
            for offline in [false, true] {
                copy::forget(&self.copies_in(offline), &change.id);
            }
        }
    }

    /// Shows a job under the lead.
    pub(super) fn start(&self, lead: &Chat, mut job: Job) -> Result<Begun, String> {
        let name = self.config().agent(&job.agent).map_or(job.agent.clone(), |a| a.name.clone());
        let (number, child, turn) = {
            let store = lock(&self.store);
            let members = store.members(&lead.id)?;
            if let Some(number) = job.follow_up {
                let id = number.checked_sub(1).and_then(|n| members.get(n));
                let child = store.chat(id.ok_or(format!("there is no helper {number}"))?)?;
                if child.agent != job.agent {
                    return Err(format!("helper {number} is `{}`", child.agent));
                }
                let asked = store.items(&child.id)?;
                let asked = asked.iter().filter(|i| i.kind == ItemKind::User).count();
                (number, child, asked + 1)
            } else {
                let child = Chat {
                    id: uuid::Uuid::new_v4().to_string(),
                    title: String::new(),
                    project: lead.project.clone(),
                    agent: job.agent.clone(),
                    updated_at: now(),
                    usage: Usage::default(),
                    spent: Spent::default(),
                    parent: Some(lead.id.clone()),
                    team: vec![],
                };
                store.add_chat(&child)?;
                (members.len() + 1, child, 1)
            }
        };
        if self.turn(&child.id).is_some() || !lock(&self.engaged).insert(child.id.clone()) {
            return Err("it is still working".into());
        }
        let engaged = Engaged(self.engaged.clone(), child.id.clone());
        let item = Item::member(Member {
            chat: child.id.clone(),
            turn,
            agent: name.clone(),
            task: job.shown.clone(),
            note: job.note.clone(),
            given: given(&job.told),
            elsewhere: false,
            changes: job.changes,
            status: ToolStatus::Running,
            spent: Spent::default(),
            change: None,
        });
        if let Some(place) = &job.copy {
            // the lead names files by where it is itself
            job.told = job.told.replace(&lead.project, &place.display().to_string());
            let old = lock(&self.copies).insert(child.id.clone(), place.clone());
            // it began somewhere else, where its conversation stays
            if job.follow_up.is_some() && old.as_ref() != Some(place) {
                if let Some(live) = lock(&self.live).remove(&child.id) {
                    end(live.pid);
                }
                lock(&self.store).forget_places(&child.id)?;
            }
        }
        self.show(&lead.id, item.clone());
        Ok(Begun { job, number, name, child, item, _engaged: engaged })
    }

    /// Sees a job through.
    pub(super) async fn finish(self: &Arc<Self>, turn: u64, begun: Begun) -> Outcome {
        let Begun { job, number, name, child, mut item, _engaged } = begun;
        let lead = child.parent.clone().unwrap_or_default();
        let (status, answer) = match self.work(turn, &lead, &job, &child).await {
            Ok(()) => {
                let items = lock(&self.store).items(&child.id).unwrap_or_default();
                let turn = items.iter().rposition(|i| i.kind == ItemKind::User).unwrap_or(0);
                report(&items[turn..])
            }
            Err(e) => (ToolStatus::Failed, e),
        };
        let answer = match &job.copy {
            Some(place) => answer.replace(&place.display().to_string(), &child.project),
            None => answer,
        };
        // a local model stays loaded for the next task until it is idle for long enough
        let local = self.config().agent(&job.agent).is_some_and(|a| a.kind == AgentKind::Local);
        if (!local || job.copy.is_some())
            && let Some(live) = lock(&self.live).remove(&child.id)
        {
            end(live.pid);
        }
        let spent = lock(&self.store).chat(&child.id).map(|c| c.spent).unwrap_or_default();
        if let Some(member) = &mut item.member {
            member.status = status;
            member.spent = spent - child.spent;
        }
        item.text.clone_from(&answer);
        self.show(&lead, item.clone());
        Outcome { agent: job.agent, number, name, status, answer, item }
    }

    async fn work(
        self: &Arc<Self>,
        turn: u64,
        lead: &str,
        job: &Job,
        child: &Chat,
    ) -> Result<(), String> {
        let folder = lock(&self.changing).entry(child.project.clone()).or_default().clone();
        // two that change the same files at once would undo each other's work
        let _alone =
            if job.changes && job.copy.is_none() { Some(folder.lock().await) } else { None };
        let _place = if job.lent {
            None
        } else {
            Some(self.places.acquire().await.map_err(|e| e.to_string())?)
        };
        if self.turn(lead) != Some(turn) {
            return Err("Not started: the user stopped this.".into());
        }
        let (sender, ended) = oneshot::channel();
        lock(&self.ends).insert(child.id.clone(), sender);
        let ask = Ask {
            shown: Some(&job.shown),
            told: &job.told,
            pictures: &job.pictures,
            files: &[],
            look: !job.changes,
            talk: None,
            again: None,
        };
        if let Err(e) = self.begin(&child.id, &ask) {
            lock(&self.ends).remove(&child.id);
            return Err(e);
        }
        // stopped in the moment it began
        if self.turn(lead) != Some(turn) {
            self.stop(&child.id);
        }
        ended.await.map_err(|_| "The chat was deleted.".to_owned())
    }

    pub fn rules(&self) -> Result<Vec<Rule>, String> {
        Ok(lock(&self.store).setting("rules")?.unwrap_or_else(rules::default))
    }

    pub fn set_rules(&self, rules: Vec<Rule>) -> Result<Vec<Rule>, String> {
        let rules = rules::checked(rules, &self.config())?;
        lock(&self.store).set_setting("rules", &rules)?;
        Ok(rules)
    }

    /// The turn or the discussion a chat is in.
    pub(super) fn turn(&self, id: &str) -> Option<u64> {
        let live = lock(&self.live);
        let talk = lock(&self.talks).get(id).copied();
        talk.or_else(|| live.get(id).filter(|l| l.running).map(|l| l.turn))
    }

    /// The turn, while the user still wants it: after a stop the agent goes on for a moment.
    pub(super) fn still(&self, id: &str) -> Option<u64> {
        let stopped = lock(&self.live).get(id).is_some_and(|l| l.stopped);
        self.turn(id).filter(|_| !stopped)
    }

    pub(super) fn stop_members(&self, lead: &str) {
        let members = self.members(lead).unwrap_or_default();
        for id in members {
            self.stop(&id);
        }
    }
}

/// The answer of a tool, as the agent reads it.
fn told(done: Result<String, String>) -> Value {
    let failed = done.is_err();
    let text = done.unwrap_or_else(|e| e);
    json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
}

/// Kept with the chat for as long as it is there, so not without end.
fn given(told: &str) -> String {
    const MOST: usize = 50_000;
    match told.char_indices().nth(MOST) {
        Some((end, _)) => format!("{} … (cut)", &told[..end]),
        None => told.into(),
    }
}

fn says_problem(verdict: &str) -> bool {
    let start = verdict.trim_start_matches(|c: char| !c.is_alphanumeric());
    start.get(..7).is_some_and(|word| word.eq_ignore_ascii_case("problem"))
}

/// What a helper said last, and what it really did: the lead is not to take its word for that.
pub(super) fn report(items: &[Item]) -> (ToolStatus, String) {
    let said = items.iter().rfind(|i| i.kind == ItemKind::Text).map(|i| i.text.trim());
    let error = items.iter().rfind(|i| i.kind == ItemKind::Error).map(|i| i.text.trim());
    let tools = |action: Action, wanted: &[ToolStatus]| {
        let mut targets: Vec<&str> = items
            .iter()
            .filter_map(|i| i.tool.as_ref())
            .filter(|t| t.action == action && wanted.contains(&t.status))
            .map(|t| t.target.as_str())
            .collect();
        targets.dedup();
        targets.join("; ")
    };
    let text = said.unwrap_or("It gave no answer.");
    let mut answer: String = text.chars().take(MAX_ANSWER).collect();
    if answer.len() < text.len() {
        answer.push_str(" … (cut)");
    }
    for (what, list) in [
        ("Files it changed", tools(Action::Edit, &[ToolStatus::Done])),
        ("Commands it ran", tools(Action::Run, &[ToolStatus::Done])),
        ("Commands that failed", tools(Action::Run, &[ToolStatus::Failed])),
        ("Not allowed", tools(Action::Edit, &[ToolStatus::Denied])),
        ("Commands not allowed", tools(Action::Run, &[ToolStatus::Denied])),
        ("It ended with an error", error.unwrap_or_default().into()),
    ] {
        if !list.is_empty() {
            let list: String = list.chars().take(1_000).collect();
            answer = format!("{answer}\n[Slave: {what}: {list}]");
        }
    }
    let good = said.is_some() && error.is_none();
    (if good { ToolStatus::Done } else { ToolStatus::Failed }, answer)
}
