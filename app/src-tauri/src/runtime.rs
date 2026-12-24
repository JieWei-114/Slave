//! Runs the agents: one process per chat that is in use, started when the user writes and ended
//! after a while of silence (the agent keeps the conversation, so it resumes where it was).

pub mod conduit;
mod copy;
pub mod desk;
pub mod exam;
pub mod machine;
pub mod phone;
pub mod pictures;
mod plan;
pub mod push;
mod talk;
pub mod team;
pub mod voice;

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{OnceCell, Semaphore, mpsc, oneshot};
use tokio::time::Instant;

use crate::agent::{self, Adapter};
use crate::config::{Agent, AgentKind, Config};
use crate::local::Options;
use crate::model::{self, Server, Servers};
use crate::store::{Chat, Store};
use crate::types::{Action, Change, Item, ItemKind, Spent, Step, Tool, ToolStatus, Usage};
use crate::{handover, lock as offline_lock};

/// What the interface is told, as it happens.
#[derive(Clone, Debug, Serialize)]
pub struct Notice {
    pub chat: String,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Item {
        item: Item,
    },
    Delta {
        id: String,
        text: String,
    },
    Usage {
        usage: Usage,
    },
    Spent {
        spent: Spent,
    },
    Status {
        text: String,
    },
    Running {
        running: bool,
    },
    /// The exercises moved on.
    Exam,
    /// Planned work began.
    Planned,
    /// A phone came or went.
    Phone,
    /// The download for the voice moved on.
    Voice,
    /// There is more in the activity.
    Logged,
    /// The plans were asked how much of them is used.
    Plans,
}

type Sink = Box<dyn Fn(Notice) + Send + Sync>;

#[derive(Clone, Copy)]
pub struct Timing {
    /// How long a silent agent's process is kept.
    pub idle: Duration,
    /// How long an agent has to stop by itself before its process is ended.
    pub stop: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self { idle: Duration::from_secs(300), stop: Duration::from_secs(5) }
    }
}

enum Order {
    Send { text: String, look: bool, pictures: Vec<agent::Picture> },
    Decide { approval: String, allow: bool, remember: bool },
    Stop,
}

/// One message to an agent.
struct Ask<'a> {
    /// What the chat shows as the user's message; none if it is there already.
    shown: Option<&'a str>,
    told: &'a str,
    /// New ones, as data URLs.
    pictures: &'a [String],
    /// The agent may not change files, whatever it asks.
    look: bool,
    /// The discussion this ends.
    talk: Option<u64>,
}

struct Live {
    /// Which worker this is: one that is ending must not clear away the next.
    worker: Arc<()>,
    orders: mpsc::UnboundedSender<Order>,
    running: bool,
    /// Counts the user's messages: work begun for an earlier one is not wanted any more.
    turn: u64,
    /// What the agent's tools prove with whose they are.
    token: String,
    pid: Option<i32>,
}

pub struct Runtime {
    config: Mutex<Arc<Config>>,
    store: Mutex<Store>,
    live: Mutex<HashMap<String, Live>>,
    /// What the user allowed for the rest of a chat. Kept in memory only: a restart asks again.
    allowed: Mutex<HashSet<(String, String)>>,
    path: OnceCell<OsString>,
    team: team::Team,
    /// The chats in which helpers are discussing: their own agent is not at work, but they are.
    talks: Mutex<HashMap<String, u64>>,
    places: Arc<Semaphore>,
    /// By folder: held by the one helper that may change files there.
    changing: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Where a helper works, if not in the folder itself but in a copy.
    copies: Mutex<HashMap<String, PathBuf>>,
    /// By item: told what the user did with a change.
    reviews: Mutex<HashMap<String, oneshot::Sender<Change>>>,
    /// Told when a helper's turn is over; dropped when its chat is deleted.
    ends: Mutex<HashMap<String, oneshot::Sender<()>>>,
    exam: Mutex<Option<Arc<exam::Exam>>>,
    /// Held while the plans are read and written.
    planning: Mutex<()>,
    phone: phone::Phone,
    voice: voice::Voice,
    plan: plan::Plans,
    push: push::Push,
    machine: machine::Before,
    models: Servers,
    /// The local model's port, the same for as long as Slave runs: a lock names it.
    model_port: u16,
    data: PathBuf,
    timing: Timing,
    sink: Sink,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Runtime {
    pub fn new(data: &Path, timing: Timing, sink: Sink) -> Result<Arc<Self>, String> {
        std::fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?;
        // as the agents will know it: they ask for files by their real path
        let data = &data.canonicalize().map_err(|e| format!("{}: {e}", data.display()))?;
        let config = Config::load(data)?;
        let runtime = Arc::new(Self {
            places: Arc::new(Semaphore::new(config.limits.helpers_at_once)),
            config: Mutex::new(Arc::new(config)),
            store: Mutex::new(Store::open(&data.join("slave.db"))?),
            live: Mutex::default(),
            allowed: Mutex::default(),
            path: OnceCell::new(),
            team: team::Team::default(),
            talks: Mutex::default(),
            changing: Mutex::default(),
            copies: Mutex::default(),
            reviews: Mutex::default(),
            ends: Mutex::default(),
            models: Servers::default(),
            model_port: free_port()?,
            data: data.into(),
            timing,
            exam: Mutex::default(),
            planning: Mutex::default(),
            phone: phone::Phone::default(),
            voice: voice::Voice::default(),
            plan: plan::Plans::default(),
            push: push::Push::default(),
            machine: machine::Before::default(),
            sink,
        });
        // left by a Slave that was closed in the middle of a turn, or of an exam
        lock(&runtime.store).close_unfinished()?;
        runtime.clear_exams(true);
        let copies = [false, true].map(|offline| runtime.copies_in(offline));
        // may be many files
        std::thread::spawn(move || copies.iter().for_each(|c| copy::clear(c)));
        Ok(runtime)
    }

    pub fn config(&self) -> Arc<Config> {
        lock(&self.config).clone()
    }

    pub async fn agents(&self) -> Vec<(Agent, bool)> {
        let path = self.path().await;
        let there = |a: &Agent| {
            find(&a.program, path).is_some()
                && (a.kind != AgentKind::Local
                    || a.model.as_deref().and_then(model::folder).is_some())
        };
        self.config().agents.iter().map(|a| (a.clone(), there(a))).collect()
    }

    pub fn chats(&self) -> Result<Vec<Chat>, String> {
        let mut chats = lock(&self.store).chats()?;
        chats.retain(|c| !self.is_exam(&c.project));
        Ok(chats)
    }

    pub fn create(&self, project: &str, agent: &str) -> Result<Chat, String> {
        let project = self.config().project(project)?;
        let project = project.display().to_string();
        self.agent_for(agent, &project)?;
        let chat = Chat {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            project,
            agent: agent.into(),
            updated_at: now(),
            usage: Usage::default(),
            spent: Spent::default(),
            parent: None,
            team: vec![],
        };
        lock(&self.store).add_chat(&chat)?;
        Ok(chat)
    }

    /// What such an agent may not read, wherever it works: closed folders, for one that needs the
    /// internet the offline ones too, and what Slave itself goes by.
    fn closed_to(&self, kind: AgentKind) -> Result<Vec<PathBuf>, String> {
        let mut closed: Vec<PathBuf> = self.config().closed().collect();
        let own = ["config.json", "slave.db", "slave.db-wal", "slave.db-shm"];
        closed.extend(own.map(|name| self.data.join(name)));
        closed.push(self.pictures());
        closed.push(self.conduit_key());
        if kind != AgentKind::Local {
            closed.extend(lock(&self.store).offline_folders()?.iter().map(PathBuf::from));
            closed.push(self.data.join("local"));
        }
        Ok(closed)
    }

    /// The agent, if it may work there: an offline folder is for local ones only.
    fn agent_for(&self, agent: &str, project: &str) -> Result<Agent, String> {
        let agent = self.config().agent(agent).cloned().ok_or("this agent is not in the list")?;
        match lock(&self.store).offline(project)? {
            Some(folder) if agent.kind != AgentKind::Local => {
                Err(format!("{folder} is offline: only a local agent may work there"))
            }
            _ => Ok(agent),
        }
    }

    pub fn offline(&self, project: &str) -> Result<bool, String> {
        Ok(lock(&self.store).offline(project)?.is_some())
    }

    /// Closes a folder to every agent that needs the internet, or opens it again.
    pub fn set_offline(&self, project: &str, on: bool) -> Result<(), String> {
        let config = self.config();
        let project = config.project(project)?.display().to_string();
        // held throughout, so no agent starts there in the meantime
        let mut live = lock(&self.live);
        let store = lock(&self.store);
        // each has the closed folders in its lock from the start, so those at rest begin anew
        let online =
            |chat: &Chat| config.agent(&chat.agent).is_none_or(|a| a.kind != AgentKind::Local);
        let there: Vec<String> =
            store.chats()?.into_iter().filter(online).map(|chat| chat.id).collect();
        let (busy, idle): (Vec<_>, Vec<_>) = there.iter().partition(|id| self.busy(&live, id));
        if on && !busy.is_empty() {
            return Err(
                "an online agent is still working, and might read there; stop it first".into()
            );
        }
        store.set_offline(&project, on)?;
        for live in idle.into_iter().filter_map(|id| live.remove(id)) {
            end(live.pid);
        }
        match store.offline(&project)? {
            Some(above) if !on => Err(format!("still offline: it lies in {above}, which is")),
            _ => Ok(()),
        }
    }

    /// Where a local agent keeps a chat as its model sees it.
    fn history(&self, chat: &str) -> PathBuf {
        self.data.join("local").join(format!("{chat}.json"))
    }

    /// A chat, its items, and whether its agent is at work.
    pub fn open(&self, id: &str) -> Result<(Chat, Vec<Item>, bool), String> {
        let running = self.busy(&lock(&self.live), id);
        let store = lock(&self.store);
        Ok((store.chat(id)?, store.items(id)?, running))
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.forget_changes(id);
        let mut all = lock(&self.store).members(id)?;
        all.push(id.into());
        for id in &all {
            if let Some(live) = lock(&self.live).remove(id) {
                end(live.pid);
            }
            lock(&self.ends).remove(id);
            self.end_talk(id);
            let _ = std::fs::remove_file(self.history(id));
            let _ = std::fs::remove_dir_all(self.pictures().join(id));
        }
        lock(&self.allowed).retain(|(chat, _)| !all.contains(chat));
        lock(&self.store).delete_chat(id)
    }

    /// Gives the chat to another agent. It is told what was said so far with the next message.
    pub fn switch(&self, id: &str, agent: &str) -> Result<(), String> {
        let project = lock(&self.store).chat(id)?.project;
        let name = self.agent_for(agent, &project)?.name;
        let mut live = lock(&self.live);
        if self.busy(&live, id) {
            return Err("the agent is still working".into());
        }
        let started = {
            let store = lock(&self.store);
            if store.chat(id)?.agent == agent {
                return Ok(());
            }
            store.set_agent(id, agent)?;
            !store.items(id)?.is_empty()
        };
        if let Some(live) = live.remove(id) {
            end(live.pid);
        }
        // what the user allowed, they allowed the other one
        lock(&self.allowed).retain(|(chat, _)| chat != id);
        if started {
            let note = format!("{name} takes over");
            self.show(id, Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Note, note));
        }
        Ok(())
    }

    pub fn send(self: &Arc<Self>, id: &str, text: &str) -> Result<(), String> {
        self.send_with(id, text, &[])
    }

    pub fn send_with(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        pictures: &[String],
    ) -> Result<(), String> {
        if lock(&self.store).chat(id)?.parent.is_some() {
            return Err("write to the one it helps".into());
        }
        self.begin(id, &Ask { shown: Some(text), told: text, pictures, look: false, talk: None })
    }

    /// Refuses when the agent's plan is used as much as the user allows.
    fn plan_left(&self, agent: &Agent) -> Result<(), String> {
        let most = self.config().limits.plan_percent;
        if most == 100 || agent.kind == AgentKind::Local {
            return Ok(());
        }
        let used = lock(&self.store).plan_used(agent.kind, now())?;
        if used < f64::from(most) {
            return Ok(());
        }
        Err(format!(
            "{} has used {used:.0}% of its plan, and you set the limit at {most}% (Settings, Limits)",
            agent.name
        ))
    }

    /// The chat's agent, or helpers in a discussion, are at work.
    fn busy(&self, live: &HashMap<String, Live>, id: &str) -> bool {
        live.get(id).is_some_and(|l| l.running) || lock(&self.talks).contains_key(id)
    }

    fn begin(self: &Arc<Self>, id: &str, ask: &Ask) -> Result<(), String> {
        let (told, look) = (ask.told.trim(), ask.look);
        let empty = told.is_empty() || ask.shown.is_some_and(|text| text.trim().is_empty());
        if empty && ask.pictures.is_empty() {
            return Err("nothing to send".into());
        }
        pictures::check(ask.pictures)?;
        let chat = lock(&self.store).chat(id)?;
        // looked at again on every message: the folder or the settings may have changed
        let project = self.config().project(&chat.project)?;
        let mut live = lock(&self.live);
        // looked up with `live` held, as set_offline does
        let agent = self.agent_for(&chat.agent, &chat.project)?;
        if live.get(id).is_some_and(|l| l.running) || (ask.talk.is_none() && self.busy(&live, id)) {
            return Err("the agent is still working".into());
        }
        let blind = agent.kind == AgentKind::Local;
        if blind && !ask.pictures.is_empty() {
            return Err(format!("{} cannot see pictures; pick another agent", agent.name));
        }
        self.plan_left(&agent)?;
        // stopped or deleted in the meantime
        if ask.talk.is_some() && lock(&self.talks).get(id).copied() != ask.talk {
            return Err("stopped".into());
        }
        let place = lock(&self.store).place(id, &chat.agent)?;
        let missed = lock(&self.store).items_after(id, &place)?;
        let mut seen = missed.clone();
        if let Some(text) = ask.shown.map(str::trim) {
            let mut item = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::User, text);
            item.pictures = self.keep_pictures(id, ask.pictures)?;
            lock(&self.store).touch(id, &title(text), now())?;
            self.show(id, item.clone());
            seen.push(item);
        }

        let copy = lock(&self.copies).get(id).cloned();
        let exam = copy.is_some() || self.is_exam(&chat.project);
        let project = copy.unwrap_or(project);
        let closed = self.closed_to(agent.kind)?;
        // what is said in an offline folder must not reach the others by way of a note
        let conduit = self.config().conduit.on
            && self.conduit_key().exists()
            && chat.parent.is_none()
            && !exam
            && agent.kind != AgentKind::Local
            && !self.offline(&chat.project)?;
        let entry = live.entry(id.into()).or_insert_with(|| {
            let (orders, inbox) = mpsc::unbounded_channel();
            let token = Arc::new(());
            let secret = uuid::Uuid::new_v4().to_string();
            let options = Options {
                project: project.clone(),
                history: self.history(id),
                resume: place.session.is_some(),
                port: self.model_port,
                name: agent.model.clone().unwrap_or_default(),
                context: agent.context,
                thinking: agent.thinking,
            };
            let worker = Worker {
                token: token.clone(),
                adapter: agent::adapter(
                    &agent,
                    &project,
                    place.session.as_deref(),
                    options,
                    exam,
                    &closed,
                ),
                closed,
                agent: agent.clone(),
                server: None,
                resume: place.session,
                runtime: self.clone(),
                chat: id.into(),
                project,
                open: HashMap::new(),
                look,
                exam,
                secret: secret.clone(),
                leads: !chat.team.is_empty(),
                conduit,
            };
            tokio::spawn(worker.run(inbox));
            Live { worker: token, orders, running: false, turn: 0, token: secret, pid: None }
        });
        entry.running = true;
        entry.turn += 1;
        self.end_talk(id);
        let pictures = if blind { vec![] } else { self.pictures_of(id, &seen) };
        let text = handover::message(&missed, told);
        let sent = entry.orders.send(Order::Send { text, look, pictures });
        drop(live);
        self.tell(id, Event::Running { running: true });
        sent.map_err(|_| "the agent just ended; send it again".into())
    }

    pub fn decide(&self, id: &str, approval: &str, allow: bool, remember: bool) {
        self.order(id, Order::Decide { approval: approval.into(), allow, remember });
    }

    pub fn stop(&self, id: &str) {
        if self.end_talk(id) {
            self.stop_members(id);
            let note = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Note, "Stopped");
            self.show(id, note);
            self.tell(id, Event::Running { running: false });
        }
        self.order(id, Order::Stop);
    }

    /// Slave is closing: nothing it started may go on without it.
    pub fn shutdown(&self) {
        for (_, live) in lock(&self.live).drain() {
            end(live.pid);
        }
        self.models.end();
        self.phone.close();
        self.hush();
    }

    fn order(&self, id: &str, order: Order) {
        if let Some(live) = lock(&self.live).get(id) {
            let _ = live.orders.send(order);
        }
    }

    fn tell(&self, chat: &str, event: Event) {
        let notice = Notice { chat: chat.into(), event };
        self.phone.hear(&notice);
        self.push.hear(&notice);
        (self.sink)(notice);
    }

    /// Keeps an item and shows it. A failure to keep it is shown too: the user must not believe a
    /// history that is not there.
    fn show(&self, chat: &str, item: Item) {
        let kept = lock(&self.store).put_item(chat, &item);
        if let Err(e) = self.log_step(chat, &item) {
            eprintln!("activity not written: {e}");
        }
        self.tell(chat, Event::Item { item });
        if let Err(e) = kept {
            let text = format!("This could not be saved: {e}");
            let item = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Error, text);
            self.tell(chat, Event::Item { item });
        }
    }

    /// PATH as the user's shell sets it: an app opened from Finder has only the system's.
    async fn path(&self) -> &OsString {
        self.path
            .get_or_init(|| async {
                const MARK: &str = "__slave_path__";
                let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
                let ask = Command::new(shell)
                    .args(["-lic", &format!("printf '{MARK}%s' \"$PATH\"")])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .output();
                let own = std::env::var_os("PATH").unwrap_or_default();
                match tokio::time::timeout(Duration::from_secs(10), ask).await {
                    Ok(Ok(out)) => String::from_utf8_lossy(&out.stdout)
                        .rsplit_once(MARK)
                        .map(|(_, path)| path.trim().into())
                        .filter(|path: &OsString| !path.is_empty())
                        .unwrap_or(own),
                    _ => own,
                }
            })
            .await
    }
}

/// What a chat is called by its first message.
fn title(text: &str) -> String {
    let line = text.lines().next().filter(|line| !line.is_empty()).unwrap_or("Picture");
    line.chars().take(60).collect()
}

fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|address| address.port())
        .map_err(|e| format!("no free port: {e}"))
}

fn find(program: &str, path: &OsString) -> Option<PathBuf> {
    if program.contains('/') {
        return Path::new(program).is_file().then(|| program.into());
    }
    std::env::split_paths(path).map(|dir| dir.join(program)).find(|file| file.is_file())
}

/// Slave itself may have been started from inside an agent.
fn unnested(command: &mut Command) {
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(|n| n == "CLAUDECODE" || n.starts_with("CLAUDE_CODE_")) {
            command.env_remove(name);
        }
    }
}

/// Ends the agent and everything it started: each agent leads a process group of its own.
fn end(pid: Option<i32>) {
    if let Some(pid) = pid {
        // SAFETY: killpg takes no pointer; the worst a stale id can do is fail
        unsafe { libc::killpg(pid, libc::SIGKILL) };
    }
}

/// What "for the rest of this chat" covers: this very command, or edits to files of the project.
fn scope(tool: &Tool) -> Option<String> {
    match tool.action {
        Action::Run => Some(format!("run:{}", tool.target)),
        Action::Edit => {
            let inside = tool.target.split(", ").all(|p| {
                let path = Path::new(p);
                path.is_relative() && !path.components().any(|c| c.as_os_str() == "..")
            });
            inside.then(|| "edit".into())
        }
        Action::Read | Action::Other => None,
    }
}

struct Worker {
    /// What it may not read.
    closed: Vec<PathBuf>,
    token: Arc<()>,
    adapter: Box<dyn Adapter>,
    agent: Agent,
    /// The local model, there for as long as someone holds it.
    server: Option<Arc<Server>>,
    resume: Option<String>,
    runtime: Arc<Runtime>,
    chat: String,
    project: PathBuf,
    /// Tools that have not finished.
    open: HashMap<String, Item>,
    /// It may not change files.
    look: bool,
    /// Nobody is there to answer: what stays in the copy is allowed, all else is not.
    exam: bool,
    /// What its tools prove with whose they are.
    secret: String,
    /// It has a team.
    leads: bool,
    /// It has Conduit's tools.
    conduit: bool,
}

/// Ends the process however the worker ends.
struct Process {
    child: Child,
    pid: Option<i32>,
}

impl Drop for Process {
    fn drop(&mut self) {
        // once waited for, the id may belong to another process
        if self.child.id().is_some() {
            end(self.pid);
        }
    }
}

impl Worker {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Order>) {
        let error = match self.start().await {
            Ok((process, stdin)) => self.serve(process, stdin, &mut inbox).await,
            Err(e) => Some(e),
        };
        let was_running = self.leave().is_some_and(|l| l.running);
        if was_running {
            self.finish_turn(Some(error.unwrap_or_else(|| "the agent ended".into())));
        }
    }

    /// Slave's own agent, off the network, with the model it talks to already starting.
    fn locked(&mut self, server: &Path) -> Result<Command, String> {
        let runtime = &self.runtime;
        let model = self.agent.model.as_deref().and_then(model::folder);
        let model = model.ok_or("the model is not downloaded, or not whole")?;
        let folder = runtime.data.join("local");
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let log = runtime.data.join("model.log");
        self.server = Some(runtime.models.get(server, &model, runtime.model_port, &log)?);
        let port = runtime.model_port.to_string();
        let config = runtime.config();
        let ports = config.local_ports.iter().map(String::as_str);
        let mut lock = offline_lock::reaching(ports.chain([port.as_str()]));
        if self.exam {
            lock = offline_lock::only(lock, &[&self.project, &folder])?;
        }
        lock = offline_lock::without(lock, &self.closed)?;
        let itself = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut command = Command::new(offline_lock::PROGRAM);
        command.arg("-p").arg(lock).arg(itself);
        Ok(command)
    }

    async fn start(&mut self) -> Result<(Process, ChildStdin), String> {
        let path = self.runtime.path().await.clone();
        let program = find(&self.agent.program, &path).ok_or_else(|| {
            format!("{} is not installed (not found on PATH)", self.agent.program)
        })?;
        let mut command = if self.agent.kind == AgentKind::Local {
            self.locked(&program)?
        } else if self.agent.kind == AgentKind::ClaudeCli && !self.exam {
            let mut command = Command::new(offline_lock::PROGRAM);
            command.arg("-p").arg(offline_lock::open_but(&self.closed)?).arg(program);
            command
        } else {
            // it has a lock of its own, told of the same; one in another is not possible
            Command::new(program)
        };
        let mut servers = vec![];
        if self.leads {
            servers.push(team::SERVER);
        }
        if self.conduit {
            servers.push(conduit::SERVER);
        }
        let tools = self.runtime.tool_args(self.agent.kind, &self.secret, &servers).await?;
        command
            .args(self.adapter.args(self.resume.as_deref()))
            .args(tools)
            // they are there from the start, not searched for
            .env("ENABLE_TOOL_SEARCH", "false")
            .current_dir(&self.project)
            .env("PATH", path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        unnested(&mut command);
        let mut child =
            command.spawn().map_err(|e| format!("{} did not start: {e}", self.agent.program))?;
        let stdin = child.stdin.take().ok_or("no input to the agent")?;
        let pid = child.id().and_then(|id| i32::try_from(id).ok());
        let process = Process { child, pid };
        match lock(&self.runtime.live).get_mut(&self.chat) {
            Some(live) if Arc::ptr_eq(&live.worker, &self.token) => live.pid = pid,
            _ => return Err("the chat was deleted".into()),
        }
        Ok((process, stdin))
    }

    /// Until the agent ends, or has been silent long enough. The error is why it ended.
    async fn serve(
        &mut self,
        mut process: Process,
        mut stdin: ChildStdin,
        inbox: &mut mpsc::UnboundedReceiver<Order>,
    ) -> Option<String> {
        let mut lines = BufReader::new(process.child.stdout.take()?).lines();
        let mut stderr = process.child.stderr.take()?;
        let complaints = tokio::spawn(async move {
            let (mut kept, mut buffer) = (Vec::new(), [0; 4096]);
            while let Ok(n @ 1..) = stderr.read(&mut buffer).await {
                kept.extend_from_slice(&buffer[..n]);
                let extra = kept.len().saturating_sub(4000);
                kept.drain(..extra);
            }
            String::from_utf8_lossy(&kept).trim().to_owned()
        });

        let timing = self.runtime.timing;
        let mut running = false;
        let mut deadline = Instant::now() + timing.idle;
        let mut stopping = false;
        let first = self.adapter.start();
        if let Err(e) = self.take(first, &mut stdin, &mut running).await {
            return Some(e);
        }
        loop {
            let was_running = running;
            let steps = tokio::select! {
                order = inbox.recv() => match order? {
                    Order::Send { text, look, pictures } => {
                        self.look = look;
                        running = true;
                        self.adapter.send(&text, &pictures)
                    }
                    Order::Decide { approval, allow, remember } => {
                        if allow && remember {
                            self.remember(&approval);
                        }
                        self.adapter.decide(&approval, allow)
                    }
                    Order::Stop if running && !stopping => {
                        stopping = true;
                        deadline = Instant::now() + timing.stop;
                        self.adapter.interrupt()
                    }
                    Order::Stop => vec![],
                },
                line = lines.next_line() => match line {
                    Ok(Some(line)) => match serde_json::from_str::<Value>(&line) {
                        Ok(line) => self.adapter.receive(&line),
                        Err(_) => vec![],
                    },
                    _ => {
                        let status = process.child.wait().await.ok();
                        let said = tokio::time::timeout(Duration::from_secs(1), complaints).await;
                        let said = said.ok().and_then(Result::ok).unwrap_or_default();
                        let status = status.map(|s| s.to_string()).unwrap_or_default();
                        return Some(format!("{} ended ({status}) {said}", self.agent.program).trim().into());
                    }
                },
                () = tokio::time::sleep_until(deadline), if stopping || !running => {
                    if stopping {
                        // it did not stop by itself
                        drop(process);
                        // first out of the way, so a message sent now starts a new process
                        self.leave();
                        self.finish_turn(None);
                        return None;
                    }
                    let mut live = lock(&self.runtime.live);
                    // a message sent this very moment is in the inbox: it is seen here or it
                    // finds the chat gone and starts a new process
                    if inbox.is_empty() {
                        live.remove(&self.chat);
                        return None;
                    }
                    vec![]
                }
            };
            if let Err(e) = self.take(steps, &mut stdin, &mut running).await {
                return Some(e);
            }
            if was_running && !running {
                stopping = false;
                deadline = Instant::now() + timing.idle;
            }
        }
    }

    async fn take(
        &mut self,
        steps: Vec<Step>,
        stdin: &mut ChildStdin,
        running: &mut bool,
    ) -> Result<(), String> {
        let mut steps = std::collections::VecDeque::from(steps);
        while let Some(step) = steps.pop_front() {
            match step {
                Step::Write(line) => {
                    let line = format!("{line}\n");
                    let written = async {
                        stdin.write_all(line.as_bytes()).await?;
                        stdin.flush().await
                    };
                    written
                        .await
                        .map_err(|e| format!("{} does not listen: {e}", self.agent.program))?;
                }
                Step::Item(item) => {
                    if let Some(approval) = self.refused(&item) {
                        self.open.insert(item.id.clone(), item);
                        steps.extend(self.adapter.decide(&approval, false));
                        continue;
                    }
                    if let Some(approval) = self.allowed_before(&item) {
                        steps.extend(self.adapter.decide(&approval, true));
                        continue;
                    }
                    match item.tool.as_ref().map(|t| t.status) {
                        Some(ToolStatus::Running | ToolStatus::Waiting) => {
                            self.open.insert(item.id.clone(), item.clone());
                        }
                        Some(_) => {
                            self.open.remove(&item.id);
                        }
                        None => {}
                    }
                    self.runtime.show(&self.chat, item);
                }
                Step::Delta { id, text } => {
                    self.runtime.tell(&self.chat, Event::Delta { id, text });
                }
                Step::Session(id) => {
                    // without it the next message would start a new conversation unnoticed
                    lock(&self.runtime.store).set_session(&self.chat, &self.agent.id, &id)?;
                }
                // the last words of an agent that was replaced are not the new one's
                Step::Usage(_) if !self.in_charge() => {}
                Step::Usage(usage) => {
                    {
                        let store = lock(&self.runtime.store);
                        let _ = store.set_usage(&self.chat, &usage);
                        if !usage.limits.is_empty() {
                            let _ = store.set_plan(self.agent.kind, &usage.limits, now());
                        }
                    }
                    self.runtime.tell(&self.chat, Event::Usage { usage });
                }
                Step::Spent(more) => {
                    if let Ok(spent) =
                        lock(&self.runtime.store).add_spent(&self.chat, &self.agent.id, more)
                    {
                        self.runtime.tell(&self.chat, Event::Spent { spent });
                    }
                }
                Step::Status(text) => self.runtime.tell(&self.chat, Event::Status { text }),
                Step::TurnEnd { error } => {
                    *running = false;
                    // a failure here only means it is told again what it already knows
                    let _ = lock(&self.runtime.store).set_seen(&self.chat, &self.agent.id);
                    self.finish_turn(error);
                }
            }
        }
        Ok(())
    }

    fn refused(&self, item: &Item) -> Option<String> {
        let tool = item
            .tool
            .as_ref()
            .filter(|t| (self.look && t.action == Action::Edit) || (self.exam && !self.stays(t)))?;
        tool.approval.clone()
    }

    /// In an exam: an edit in the copy, or a command in the lock. Claude's locked commands do not
    /// ask, so one that does would leave it.
    fn stays(&self, tool: &Tool) -> bool {
        match tool.action {
            Action::Edit => scope(tool).is_some() && self.lands_inside(&tool.target),
            Action::Run => self.agent.kind != AgentKind::ClaudeCli,
            Action::Read | Action::Other => false,
        }
    }

    /// Not through a link that leads out of the project.
    fn lands_inside(&self, target: &str) -> bool {
        let Ok(project) = self.project.canonicalize() else { return false };
        target.split(", ").all(|file| {
            let path = self.project.join(file);
            // one that does not exist yet lands where its folder is; a broken link leads anywhere
            let there = path.ancestors().find(|p| p.symlink_metadata().is_ok());
            there.and_then(|p| p.canonicalize().ok()).is_some_and(|p| p.starts_with(&project))
        })
    }

    fn allowed_before(&self, item: &Item) -> Option<String> {
        let tool = item.tool.as_ref()?;
        let approval = tool.approval.clone()?;
        if self.exam {
            return Some(approval);
        }
        let key = (self.chat.clone(), scope(tool)?);
        lock(&self.runtime.allowed).contains(&key).then_some(approval)
    }

    fn remember(&self, approval: &str) {
        let tool = self
            .open
            .values()
            .filter_map(|item| item.tool.as_ref())
            .find(|tool| tool.approval.as_deref() == Some(approval));
        if let Some(scope) = tool.and_then(scope) {
            lock(&self.runtime.allowed).insert((self.chat.clone(), scope));
        }
    }

    fn finish_turn(&mut self, error: Option<String>) {
        for (_, mut item) in std::mem::take(&mut self.open) {
            if item.close_unfinished() {
                self.runtime.show(&self.chat, item);
            }
        }
        if let Some(text) = error {
            let id = uuid::Uuid::new_v4().to_string();
            self.runtime.show(&self.chat, Item::text(id, ItemKind::Error, text));
        }
        {
            let mut live = lock(&self.runtime.live);
            if let Some(l) =
                live.get_mut(&self.chat).filter(|l| Arc::ptr_eq(&l.worker, &self.token))
            {
                l.running = false;
            }
        }
        self.runtime.tell(&self.chat, Event::Running { running: false });
        self.runtime.stop_members(&self.chat);
        if let Some(end) = lock(&self.runtime.ends).remove(&self.chat) {
            let _ = end.send(());
        }
    }

    fn in_charge(&self) -> bool {
        let live = lock(&self.runtime.live);
        live.get(&self.chat).is_some_and(|l| Arc::ptr_eq(&l.worker, &self.token))
    }

    /// Gives up the chat's place, if it is still this worker's.
    fn leave(&self) -> Option<Live> {
        let mut live = lock(&self.runtime.live);
        let ours = live.get(&self.chat).is_some_and(|l| Arc::ptr_eq(&l.worker, &self.token));
        if ours { live.remove(&self.chat) } else { None }
    }
}
