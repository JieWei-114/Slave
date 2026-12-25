//! Runs the agents: one process per chat that is in use, started when the user writes and ended
//! after a while of silence (the agent keeps the conversation, so it resumes where it was).

mod ask;
pub mod conduit;
mod connect;
pub use connect::UNKNOWN;
mod copy;
pub mod desk;
pub mod disk;
mod end;
pub mod exam;
pub mod extras;
pub mod eyes;
pub mod files;
pub mod hands;
mod look;
pub mod machine;
pub mod phone;
pub mod pictures;
mod plan;
pub mod push;
pub mod relay;
pub mod studio;
mod talk;
pub mod teach;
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

use crate::agent::{self, Adapter, claude, codex};
use crate::config::{Agent, AgentKind, Config};
use crate::local::LOST;
use crate::local::Options;
use crate::model::{self, Server, Servers};
use crate::store::{BEFORE, Chat, Place, Store};
use crate::types::{
    Action, Change, ChatFile, Item, ItemKind, Review, Spent, Step, Tool, ToolStatus, Usage,
};
use crate::{handover, lock as offline_lock};
use end::end;

/// What the interface is told, as it happens.
#[derive(Clone, Debug, Serialize)]
pub struct Notice {
    pub chat: String,
    /// Notices are numbered as they are told, so a snapshot can say which of them it holds.
    pub n: u64,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// one at a time, and most are the large one
#[allow(clippy::large_enum_variant)]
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
    /// The model studio moved on.
    Studio,
    /// A watch was looked at.
    Watched,
    /// Something the user is to know now.
    News {
        news: push::News,
    },
    /// A chat waits for the user, who may be looking at something else.
    Waits {
        news: push::News,
    },
}

type Sink = Box<dyn Fn(Notice) + Send + Sync>;

/// A chat as it is, with the number of the last notice that is in it: later ones go on from here.
pub struct Snapshot {
    pub n: u64,
    pub chat: Chat,
    pub items: Vec<Item>,
    pub running: bool,
}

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
    Send {
        text: String,
        look: bool,
        pictures: Vec<agent::Picture>,
        first: First,
    },
    Decide {
        approval: String,
        allow: bool,
        remember: bool,
    },
    /// What came of a local agent's use of Conduit.
    Conduit {
        id: String,
        found: Result<String, String>,
    },
    Stop,
}

/// A message as it was given, to begin anew with when the agent's conversation is gone.
struct First {
    told: String,
    shown: bool,
}

struct Again {
    worker: Arc<()>,
    /// The chat shows this message already, as its last one.
    shown: bool,
}

/// One message to an agent.
struct Ask<'a> {
    /// What the chat shows as the user's message; none if it is there already.
    shown: Option<&'a str>,
    told: &'a str,
    /// New ones, as data URLs.
    pictures: &'a [String],
    files: &'a [ChatFile],
    /// The agent may not change files, whatever it asks.
    look: bool,
    /// The discussion this ends.
    talk: Option<u64>,
    /// Begun by this worker, whose agent lost its conversation.
    again: Option<Again>,
}

/// Programs Slave runs beside its agents. They end with it.
#[derive(Clone, Default)]
pub struct Programs(Arc<Mutex<HashSet<i32>>>);

/// One of them, which leads a process group: what it leaves behind ends with this.
struct Held(Programs, Option<i32>);

impl Programs {
    fn hold(&self, child: &Child) -> Held {
        let pid = child.id().and_then(|id| i32::try_from(id).ok());
        lock(&self.0).extend(pid);
        Held(self.clone(), pid)
    }

    fn end(&self) {
        lock(&self.0).drain().for_each(|pid| end(Some(pid)));
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(pid) = self.1.filter(|pid| lock(&self.0.0).remove(pid)) {
            end(Some(pid));
        }
    }
}

struct Live {
    /// Which worker this is: one that is ending must not clear away the next.
    worker: Arc<()>,
    orders: mpsc::UnboundedSender<Order>,
    running: bool,
    /// Counts the user's messages: work begun for an earlier one is not wanted any more.
    turn: u64,
    /// The user stopped this turn; the agent takes a moment to end it.
    stopped: bool,
    /// What the agent's tools prove with whose they are.
    token: String,
    pid: Option<i32>,
    /// It answers with the model on this Mac.
    local: bool,
}

pub struct Runtime {
    setting_up_eyes: tokio::sync::Mutex<()>,
    config: Mutex<Arc<Config>>,
    store: Mutex<Store>,
    live: Mutex<HashMap<String, Live>>,
    /// By chat: what its agent has said so far of an answer that is not whole.
    partial: Mutex<HashMap<String, Item>>,
    /// The number of the last notice. Held until it is told, so they arrive in this order; taken
    /// after `partial` where both are.
    told_last: Mutex<u64>,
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
    /// The changes that wait for the user, each with its chat; none until they are asked for.
    unsettled: Mutex<Option<Vec<(String, Item)>>>,
    /// Told when a helper's turn is over; dropped when its chat is deleted.
    ends: Mutex<HashMap<String, oneshot::Sender<()>>>,
    /// The helpers with a task, begun or still waiting for a place.
    engaged: Arc<Mutex<HashSet<String>>>,
    /// The helpers that wait for a colleague's answer.
    asking: Mutex<HashSet<String>>,
    asked: Mutex<ask::Asked>,
    /// By the approval they wait for: what an agent wants to send to a connection.
    sending: Mutex<HashMap<String, (String, oneshot::Sender<bool>)>>,
    /// By chat: when its agent sent the user a word.
    told: Mutex<HashMap<String, Vec<Instant>>>,
    /// The watches that are being looked at.
    looking: Mutex<HashSet<String>>,
    /// Held while the watches and what is kept of them are read and written.
    watching: Mutex<()>,
    /// The same for the lessons.
    teaching: Mutex<()>,
    /// The lesson that is being tested.
    testing: Mutex<Option<String>>,
    /// By chat: the role an agent is tested with, in place of its own.
    roles: Mutex<HashMap<String, String>>,
    /// By its key: the number a given file has in Conduit.
    taken: Mutex<HashMap<String, i64>>,
    exam: Mutex<Option<Arc<exam::Exam>>>,
    programs: Programs,
    /// Held while the plans are read and written.
    planning: Mutex<()>,
    phone: phone::Phone,
    voice: voice::Voice,
    studio: studio::Studio,
    plan: plan::Plans,
    push: push::Push,
    machine: machine::Before,
    look: disk::Look,
    models: Servers,
    /// The local model's port, the same for as long as Slave runs: a lock names it.
    model_port: u16,
    data: PathBuf,
    /// Held for as long as this Slave uses the data.
    only: Mutex<Option<std::fs::File>>,
    timing: Timing,
    sink: Sink,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Runtime {
    pub fn new(data: &Path, timing: Timing, sink: Sink) -> Result<Arc<Self>, String> {
        std::fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?;
        // as the agents will know it: they ask for files by their real path
        let data = &data.canonicalize().map_err(|e| format!("{}: {e}", data.display()))?;
        let only = only_one(data)?;
        let config = Config::load(data)?;
        let runtime = Arc::new(Self {
            setting_up_eyes: tokio::sync::Mutex::default(),
            places: Arc::new(Semaphore::new(config.limits.helpers_at_once)),
            config: Mutex::new(Arc::new(config)),
            store: Mutex::new(Store::open(&data.join("slave.db"))?),
            live: Mutex::default(),
            partial: Mutex::default(),
            // higher than any before a restart: a phone's page may still know one of those
            told_last: Mutex::new(now().unsigned_abs()),
            allowed: Mutex::default(),
            path: OnceCell::new(),
            team: team::Team::default(),
            talks: Mutex::default(),
            changing: Mutex::default(),
            copies: Mutex::default(),
            reviews: Mutex::default(),
            unsettled: Mutex::default(),
            ends: Mutex::default(),
            engaged: Arc::default(),
            asking: Mutex::default(),
            asked: Mutex::default(),
            sending: Mutex::default(),
            told: Mutex::default(),
            looking: Mutex::default(),
            watching: Mutex::default(),
            teaching: Mutex::default(),
            testing: Mutex::default(),
            roles: Mutex::default(),
            taken: Mutex::default(),
            programs: Programs::default(),
            only: Mutex::new(Some(only)),
            models: Servers::default(),
            model_port: free_port()?,
            data: data.into(),
            timing,
            exam: Mutex::default(),
            planning: Mutex::default(),
            phone: phone::Phone::default(),
            voice: voice::Voice::default(),
            studio: studio::Studio::default(),
            plan: plan::Plans::default(),
            push: push::Push::default(),
            machine: machine::Before::default(),
            look: disk::Look::default(),
            sink,
        });
        // of messages that were never sent
        let _ = std::fs::remove_dir_all(runtime.uploads());
        // left by a Slave that was closed in the middle of a turn, or of an exam
        lock(&runtime.store).close_unfinished()?;
        lock(&runtime.store).close_sends()?;
        runtime.clear_exams(true);
        runtime.close_runs()?;
        // looked up now, before there are new ones; it may be many files
        let left: Vec<PathBuf> =
            [false, true].iter().flat_map(|o| copy::left(&runtime.copies_in(*o))).collect();
        std::thread::spawn(move || {
            for home in left {
                let _ = std::fs::remove_dir_all(home);
            }
        });
        Ok(runtime)
    }

    pub fn config(&self) -> Arc<Config> {
        lock(&self.config).clone()
    }

    pub async fn agents(&self) -> Vec<(Agent, bool)> {
        let path = self.path().await;
        let there = |a: &Agent| {
            let model = || a.model.as_deref().and_then(model::folder).is_some();
            match a.kind {
                AgentKind::Service => true,
                AgentKind::Local => find(&a.program, path).is_some() && model(),
                _ => find(&a.program, path).is_some(),
            }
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
    /// `offline`: it works in an offline folder. Else those are closed to local agents too: what
    /// they read is in their chat, which another agent may go on with.
    fn closed_to(&self, kind: AgentKind, offline: bool) -> Result<Vec<PathBuf>, String> {
        let mut closed: Vec<PathBuf> = self.config().closed().collect();
        let own = ["config.json", "slave.db", "slave.db-wal", "slave.db-shm"];
        closed.extend(own.map(|name| self.data.join(name)));
        closed.push(self.data.join(BEFORE));
        closed.push(self.pictures());
        closed.push(self.uploads());
        closed.push(self.conduit_key());
        closed.push(self.keys());
        // it names what is in every folder
        closed.push(self.disk_file());
        if !offline {
            closed.extend(lock(&self.store).offline_folders()?.iter().map(PathBuf::from));
        }
        if kind != AgentKind::Local {
            closed.push(self.data.join("local"));
            if kind != AgentKind::Service {
                closed.push(self.data.join("served"));
            }
            // what models learn from may be of an offline folder
            closed.push(self.data.join("studio"));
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

    /// Where Slave's own agent keeps a chat as its model sees it. What was said to a local one may
    /// be of an offline folder, so one that answers from elsewhere has a place of its own.
    fn history(&self, kind: AgentKind, chat: &str) -> PathBuf {
        let place = if kind == AgentKind::Service { "served" } else { "local" };
        self.data.join(place).join(format!("{chat}.json"))
    }

    /// A chat, its items, and whether its agent is at work.
    pub fn open(&self, id: &str) -> Result<(Chat, Vec<Item>, bool), String> {
        let Snapshot { chat, items, running, .. } = self.snapshot(id)?;
        Ok((chat, items, running))
    }

    /// The same with its number. That is taken first, together with the unfinished answer: a piece
    /// of text must not be told a second time, while an item or `running` may be.
    pub fn snapshot(&self, id: &str) -> Result<Snapshot, String> {
        let (n, partial) = {
            let partial = lock(&self.partial);
            (*lock(&self.told_last), partial.get(id).cloned())
        };
        let running = self.busy(&lock(&self.live), id);
        let store = lock(&self.store);
        let mut items = store.items(id)?;
        items.extend(partial.filter(|p| items.iter().all(|i| i.id != p.id)));
        Ok(Snapshot { n, chat: store.chat(id)?, items, running })
    }

    pub fn delete(self: &Arc<Self>, id: &str) -> Result<(), String> {
        self.clear_chat(id)?;
        self.let_files_go(id);
        Ok(())
    }

    /// One that was given no files, too.
    fn clear_chat(&self, id: &str) -> Result<(), String> {
        self.forget_changes(id);
        let mut all = lock(&self.store).members(id)?;
        all.push(id.into());
        for id in &all {
            if let Some(live) = lock(&self.live).remove(id) {
                end(live.pid);
            }
            lock(&self.ends).remove(id);
            self.end_talk(id);
            for kind in [AgentKind::Local, AgentKind::Service] {
                let _ = std::fs::remove_file(self.history(kind, id));
            }
            let _ = std::fs::remove_dir_all(self.pictures().join(id));
        }
        lock(&self.allowed).retain(|(chat, _)| !all.contains(chat));
        if let Some(waiting) = lock(&self.unsettled).as_mut() {
            waiting.retain(|(chat, _)| !all.contains(chat));
        }
        lock(&self.store).delete_chat(id)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<(), String> {
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || title.chars().count() > 120 {
            return Err("a name has 1 to 120 characters".into());
        }
        lock(&self.store).rename(id, &title)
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
        self.send_what(id, text, "", &[], &[])
    }

    /// With files, which Conduit reads for it.
    pub async fn send_all(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        pictures: &[String],
        files: &[i64],
    ) -> Result<(), String> {
        let (files, about) = self.with_files(id, text, files, false).await?;
        self.send_what(id, text, &about, pictures, &files)
    }

    fn send_what(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        about: &str,
        pictures: &[String],
        files: &[ChatFile],
    ) -> Result<(), String> {
        if lock(&self.store).chat(id)?.parent.is_some() {
            return Err("write to the one it helps".into());
        }
        let told = &format!("{about}{text}");
        let ask =
            Ask { shown: Some(text), told, pictures, files, look: false, talk: None, again: None };
        self.begin(id, &ask)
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
        if empty && ask.again.is_none() && ask.pictures.is_empty() && ask.files.is_empty() {
            return Err("nothing to send".into());
        }
        pictures::check(ask.pictures)?;
        let chat = lock(&self.store).chat(id)?;
        // looked at again on every message: the folder or the settings may have changed
        let project = self.config().project(&chat.project)?;
        let mut live = lock(&self.live);
        if let Some(again) = &ask.again {
            // deleted, or stopped and gone on with, in the meantime
            if !live.get(id).is_some_and(|l| l.running && Arc::ptr_eq(&l.worker, &again.worker)) {
                return Ok(());
            }
            live.remove(id);
        }
        // looked up with `live` held, as set_offline does
        let mut agent = self.agent_for(&chat.agent, &chat.project)?;
        if let Some(role) = lock(&self.roles).get(id) {
            agent.role.clone_from(role);
        }
        if live.get(id).is_some_and(|l| l.running) || (ask.talk.is_none() && self.busy(&live, id)) {
            return Err("the agent is still working".into());
        }
        let (own, sees) = (agent.kind.own(), self.sees(&agent));
        if !sees && !ask.pictures.is_empty() {
            return Err(format!("{} cannot see pictures; pick another agent", agent.name));
        }
        let room = Self::room_for_pictures(&agent);
        if ask.pictures.len() > room {
            return Err(format!("{} takes {room} pictures at a time", agent.name));
        }
        self.plan_left(&agent)?;
        // stopped or deleted in the meantime
        if ask.talk.is_some() && lock(&self.talks).get(id).copied() != ask.talk {
            return Err("stopped".into());
        }
        let mut place = lock(&self.store).place(id, &chat.agent)?;
        // a local one's conversation is a file here: without that one it knows nothing. What is
        // kept of the place is replaced once there is a new one
        if ask.again.is_some() || (own && !self.history(agent.kind, id).exists()) {
            place = Place::default();
        }
        let mut missed = lock(&self.store).items_after(id, &place)?;
        let mut seen = missed.clone();
        if ask.again.as_ref().is_some_and(|again| again.shown) {
            missed.truncate(missed.iter().rposition(|i| i.kind == ItemKind::User).unwrap_or(0));
        }
        // before the message is kept: one that is refused must not stand in the chat
        let eyes = if own {
            let mut all = lock(&self.store).items(id)?;
            let mut this = Item::text(String::new(), ItemKind::User, "");
            this.pictures = ask.pictures.iter().map(|_| String::new()).collect();
            all.push(this);
            self.eyes_for(&agent, &all)
        } else {
            None
        };
        let blind = eyes.is_some() && self.models.sees() == Some(false);
        // the same model, with another program around it: it is loaded anew, for all
        if blind && live.iter().any(|(chat, l)| l.local && l.running && chat != id) {
            return Err("another chat is using the local model without its eyes; send this again when that is done".into());
        }
        if let Some(text) = ask.shown.map(str::trim) {
            let mut item = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::User, text);
            item.pictures = self.keep_pictures(id, ask.pictures)?;
            item.files = ask.files.to_vec();
            lock(&self.store).touch(id, &title(text, ask.files), now())?;
            self.show(id, item.clone());
            seen.push(item);
        }

        if blind {
            live.retain(|_, l| !l.local);
            self.models.end();
        }

        let copy = lock(&self.copies).get(id).cloned();
        let exam = copy.is_some() || self.is_exam(&chat.project);
        let project = copy.unwrap_or(project);
        let closed = self.closed_to(agent.kind, self.offline(&chat.project)?)?;
        // what is said in an offline folder must not reach the others by way of a note
        let hands = !exam && !agent.kind.own() && !self.offline(&chat.project)?;
        let conduit = hands
            && self.config().conduit.on
            && self.conduit_key().exists()
            && chat.parent.is_none();
        let today = lock(&self.store).now()?.day;
        let (notes, web) = if agent.kind.own() {
            (self.notes_open(), self.web_open(&chat.project)?)
        } else {
            (false, false)
        };
        let entry = live.entry(id.into()).or_insert_with(|| {
            let (orders, inbox) = mpsc::unbounded_channel();
            let token = Arc::new(());
            let secret = uuid::Uuid::new_v4().to_string();
            let options = Options {
                project: project.clone(),
                history: self.history(agent.kind, id),
                resume: place.session.is_some(),
                port: self.model_port,
                name: agent.model.clone().unwrap_or_default(),
                context: agent.context,
                thinking: agent.thinking,
                role: agent.role.clone(),
                web: !exam && web,
                notes: !exam && notes,
                today: today.clone(),
                service: agent.kind == AgentKind::Service,
                pass: String::new(),
                served: String::new(),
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
                opened: false,
                stopping: false,
                first: None,
                agent: agent.clone(),
                server: None,
                eyes: eyes.clone(),
                relay: None,
                resume: place.session,
                runtime: self.clone(),
                chat: id.into(),
                project,
                open: HashMap::new(),
                look,
                exam,
                secret: secret.clone(),
                works_with: !exam
                    && (!chat.team.is_empty()
                        || self.colleagues(&chat).is_ok_and(|all| !all.is_empty())),
                conduit,
                hands: hands && !agent.uses.is_empty(),
                extras: if hands { self.config().tools_on() } else { vec![] },
                settings: false,
            };
            tokio::spawn(worker.run(inbox));
            Live {
                worker: token,
                orders,
                running: false,
                turn: 0,
                stopped: false,
                token: secret,
                pid: None,
                local: agent.kind == AgentKind::Local,
            }
        });
        entry.running = true;
        entry.turn += 1;
        entry.stopped = false;
        self.end_talk(id);
        let mut pictures = if sees { self.pictures_of(id, &seen) } else { vec![] };
        pictures.drain(..pictures.len().saturating_sub(room));
        let text = handover::message(&missed, told);
        let first = First {
            told: told.into(),
            shown: ask.shown.is_some() || ask.again.as_ref().is_some_and(|again| again.shown),
        };
        let sent = entry.orders.send(Order::Send { text, look, pictures, first });
        drop(live);
        self.tell(id, Event::Running { running: true });
        sent.map_err(|_| "the agent just ended; send it again".into())
    }

    pub fn decide(&self, id: &str, approval: &str, allow: bool, remember: bool) {
        if let Some((_, waiting)) = lock(&self.sending).remove(approval) {
            let _ = waiting.send(allow);
            return;
        }
        self.order(id, Order::Decide { approval: approval.into(), allow, remember });
    }

    pub fn stop(&self, id: &str) {
        // an agent takes a moment to stop: no yes counts any more from here on, and no new call
        if let Some(live) = lock(&self.live).get_mut(id) {
            live.stopped = true;
        }
        let helpers = self.members(id).unwrap_or_default();
        lock(&self.sending).retain(|_, (chat, _)| chat != id && !helpers.contains(chat));
        if self.end_talk(id) {
            self.stop_members(id);
            let note = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Note, "Stopped");
            self.show(id, note);
            self.tell(id, Event::Running { running: false });
        }
        self.order(id, Order::Stop);
    }

    /// What would be cut off if Slave closed now, each in the user's words.
    pub fn goes_on(&self) -> Result<Vec<String>, String> {
        let mut all: Vec<String> = vec![];
        for id in self.at_work()?.running {
            let title = lock(&self.store).chat(&id)?.title;
            all.push(format!("An agent works in \u{201c}{title}\u{201d}"));
        }
        if let Some(exam) = self.exam() {
            all.push(format!("Agents are being tested ({} of {} done)", exam.done, exam.total));
        }
        all.extend(self.studio_goes_on()?);
        Ok(all)
    }

    /// Slave is closing: nothing it started may go on without it.
    pub fn shutdown(&self) {
        for (_, live) in lock(&self.live).drain() {
            end(live.pid);
        }
        self.models.end();
        self.programs.end();
        self.phone.close();
        self.hush();
        if let Some(only) = lock(&self.only).take() {
            use std::os::fd::AsRawFd;
            // closing it is not enough: a program that is just being started holds a copy
            // SAFETY: takes a descriptor that is open for as long as `only` lives
            unsafe { libc::flock(only.as_raw_fd(), libc::LOCK_UN) };
        }
    }

    fn order(&self, id: &str, order: Order) {
        if let Some(live) = lock(&self.live).get(id) {
            let _ = live.orders.send(order);
        }
    }

    fn tell(&self, chat: &str, event: Event) {
        let mut last = lock(&self.told_last);
        *last += 1;
        let notice = Notice { chat: chat.into(), n: *last, event };
        self.phone.hear(&notice);
        self.push.hear(&notice);
        (self.sink)(notice);
    }

    /// More of an answer that is not whole yet.
    fn add(&self, chat: &str, id: String, text: String) {
        // held until it is told: a snapshot has both the text and its number, or neither
        let mut partial = lock(&self.partial);
        match partial.get_mut(chat).filter(|p| p.id == id) {
            Some(item) => item.text.push_str(&text),
            None => {
                partial.insert(chat.into(), Item::text(id.clone(), ItemKind::Text, &text));
            }
        }
        self.tell(chat, Event::Delta { id, text });
    }

    /// Keeps an item and shows it. A failure to keep it is shown too: the user must not believe a
    /// history that is not there.
    fn show(&self, chat: &str, item: Item) {
        {
            let mut partial = lock(&self.partial);
            if partial.get(chat).is_some_and(|p| p.id == item.id) {
                partial.remove(chat);
            }
        }
        let kept = lock(&self.store).put_item(chat, &item);
        if let (Some(member), Some(all)) = (&item.member, lock(&self.unsettled).as_mut()) {
            all.retain(|(_, i)| i.id != item.id);
            if member.change.as_ref().is_some_and(|c| c.review == Review::Waiting) {
                all.push((chat.into(), item.clone()));
            }
        }
        if let Err(e) = self.log_step(chat, &item) {
            eprintln!("activity not written: {e}");
        }
        let waits = self.waits(chat, &item);
        self.tell(chat, Event::Item { item });
        if let Some(news) = waits {
            self.tell("", Event::Waits { news });
        }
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
fn title(text: &str, files: &[ChatFile]) -> String {
    let other = files.first().map_or("Picture", |file| &file.name);
    let line = text.lines().next().filter(|line| !line.is_empty()).unwrap_or(other);
    line.chars().take(60).collect()
}

/// Two on the same data would undo each other's work. The system lets go of it when Slave ends.
fn only_one(data: &Path) -> Result<std::fs::File, String> {
    use std::os::fd::AsRawFd;
    let path = data.join("lock");
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
    let file = file.map_err(|e| format!("{}: {e}", path.display()))?;
    // SAFETY: takes a descriptor that is open for as long as `file` lives
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        Ok(file)
    } else {
        Err("Slave is open already".into())
    }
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

/// What "for the rest of this chat" covers: this very command, or edits to files of the project.
fn scope(tool: &Tool) -> Option<String> {
    match tool.action {
        Action::Run => Some(format!("run:{}", tool.target)),
        Action::Edit => {
            let guarded = tool.target.split(", ").any(|p| guarded(Path::new(p)));
            (!guarded && in_project(tool)).then(|| "edit".into())
        }
        Action::Read | Action::Send | Action::Other => None,
    }
}

fn in_project(tool: &Tool) -> bool {
    tool.target.split(", ").all(|p| {
        let path = Path::new(p);
        path.is_relative() && !path.components().any(|c| c.as_os_str() == "..")
    })
}

/// Files that decide what an agent or git runs: asked for each time.
fn guarded(path: &Path) -> bool {
    path.components().any(|part| {
        // as the Mac's file system compares names; both ways, for letters like ſ
        let name = part.as_os_str().to_string_lossy().to_uppercase().to_lowercase();
        [".claude", ".codex", ".git", ".mcp.json"].contains(&name.as_str())
    })
}

struct Worker {
    /// What it may not read.
    closed: Vec<PathBuf>,
    token: Arc<()>,
    /// Its conversation is open: before that, nothing it says is an answer.
    opened: bool,
    /// The user wants it to stop.
    stopping: bool,
    /// The first message, until its conversation is open.
    first: Option<First>,
    adapter: Box<dyn Adapter>,
    agent: Agent,
    /// The local model, there for as long as someone holds it.
    server: Option<Arc<Server>>,
    /// What shows it pictures, in a chat that has some.
    eyes: Option<PathBuf>,
    /// The way to the service that answers for it, open for as long.
    relay: Option<relay::Relay>,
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
    /// It has others to give work to, or to ask.
    works_with: bool,
    /// It has Conduit's tools.
    conduit: bool,
    /// It has what the user gave this agent to use.
    hands: bool,
    /// The ids of the tools the user added.
    extras: Vec<String>,
    /// It reads the settings of the project, which are looked at for as long as it lives.
    settings: bool,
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
            Ok((process, stdin)) => {
                let error = self.serve(process, stdin, &mut inbox).await;
                while let Ok(order) = inbox.try_recv() {
                    self.stopping |= matches!(order, Order::Stop);
                }
                // it could not take its conversation up again: agents clear away old ones
                if error.is_some()
                    && !self.stopping
                    && self.resume.is_some()
                    && let Some(first) = self.first.take()
                {
                    return self.begin_anew(&first);
                }
                error
            }
            Err(e) => Some(e),
        };
        let was_running = self.leave().is_some_and(|l| l.running);
        if was_running {
            let error = error.unwrap_or_else(|| "the agent ended".into());
            self.finish_turn((!self.stopping).then_some(error));
        }
    }

    /// The same message to a new conversation, with the record of what was said in the chat.
    fn begin_anew(&mut self, first: &First) {
        let ask = Ask {
            shown: None,
            told: &first.told,
            pictures: &[],
            files: &[],
            look: self.look,
            talk: None,
            again: Some(Again { worker: self.token.clone(), shown: first.shown }),
        };
        if let Err(e) = self.runtime.begin(&self.chat, &ask) {
            self.leave();
            self.finish_turn(Some(e));
        }
    }

    /// Slave's own agent, off the network, with the model it talks to already starting.
    async fn locked(&mut self, server: Option<&Path>) -> Result<Command, String> {
        let port = match server {
            Some(server) => self.model_here(server).await?,
            None => self.model_elsewhere().await?,
        };
        let runtime = &self.runtime;
        let folder = self.runtime.history(self.agent.kind, "");
        let folder = folder.parent().ok_or("no folder for its conversations")?.to_path_buf();
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let port = port.to_string();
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

    /// The port of the relay to the service it answers with.
    async fn model_elsewhere(&mut self) -> Result<u16, String> {
        // the settings are a file that anyone may have written
        let address = relay::address(&self.agent.address)?;
        let key = self.runtime.agent_key(&self.agent.id);
        if relay::key_for(&address, &key).is_none() && address.starts_with("https:") {
            return Err(format!("{} has no key yet (Team, Agents)", self.agent.name));
        }
        let relay = relay::Relay::open(&address, key).await?;
        self.adapter.reach(relay.port, &relay.pass, &self.agent.model.clone().unwrap_or_default());
        Ok(self.relay.insert(relay).port)
    }

    /// The port of the model on this Mac, which is started if it is not there.
    async fn model_here(&mut self, server: &Path) -> Result<u16, String> {
        let runtime = &self.runtime;
        let model = self.agent.model.as_deref().and_then(model::folder);
        let model = model.ok_or("the model is not downloaded, or not whole")?;
        let log = runtime.data.join("model.log");
        // what the last one held comes back a moment after its end
        for _ in 0..20 {
            if runtime.models.loaded().is_some() || model::room_for(&model).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let port = runtime.model_port;
        let server = runtime.models.get(&model::Wanted {
            program: server,
            model: &model,
            port,
            log: &log,
            ours: runtime.made_here(&model),
            eyes: self.eyes.as_deref(),
        })?;
        // the one that sees would load another when it is not told which
        let served = if server.pass.is_empty() { "".into() } else { model.to_string_lossy() };
        self.adapter.reach(port, &server.pass, &served);
        self.server = Some(server);
        Ok(port)
    }

    async fn start(&mut self) -> Result<(Process, ChildStdin), String> {
        let path = self.runtime.path().await.clone();
        let program = match self.agent.kind {
            AgentKind::Service => None,
            _ => Some(find(&self.agent.program, &path).ok_or_else(|| {
                format!("{} is not installed (not found on PATH)", self.agent.program)
            })?),
        };
        let mut command = if self.agent.kind.own() {
            self.locked(program.as_deref()).await?
        } else if self.agent.kind == AgentKind::ClaudeCli && !self.exam {
            let mut command = Command::new(offline_lock::PROGRAM);
            command
                .arg("-p")
                .arg(offline_lock::open_but(&self.closed)?)
                .arg(program.unwrap_or_default());
            command
        } else {
            // it has a lock of its own, told of the same; one in another is not possible
            Command::new(program.unwrap_or_default())
        };
        let mut servers = vec![];
        if self.works_with {
            servers.push(team::SERVER);
        }
        if self.conduit {
            servers.push(conduit::SERVER);
        }
        if self.hands {
            servers.push(hands::SERVER);
        }
        let extras: Vec<String> =
            self.extras.iter().map(|id| format!("{}{id}", extras::PREFIX)).collect();
        servers.extend(extras.iter().map(String::as_str));
        let tools = self.runtime.tool_args(self.agent.kind, &self.secret, &servers).await?;
        let others = if self.agent.kind == AgentKind::CodexAppServer {
            codex::without_servers(&self.agent.program, &path, &self.project).await?
        } else {
            vec![]
        };
        self.look_at_settings();
        command
            .args(self.adapter.args(self.resume.as_deref()))
            .args(others)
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

    /// Claude reads the settings of the project only when nothing in them could harm.
    fn look_at_settings(&mut self) {
        if self.agent.kind != AgentKind::ClaudeCli || self.exam {
            return;
        }
        let refused = claude::settings_refused(&self.project);
        self.settings = refused.is_none();
        let Some(why) = refused else { return self.adapter.project(true, String::new()) };
        self.adapter.project(false, claude::instructions(&self.project, &self.closed));
        let text = format!(
            "This project's settings for Claude (.claude/settings.json) were left out: {why}. Such settings could run a program or send the conversation elsewhere without asking you. Claude still knows the project's CLAUDE.md."
        );
        // it starts again after every silence; once is enough
        let said = |items: Vec<Item>| items.iter().any(|i| i.text == text);
        if !lock(&self.runtime.store).items(&self.chat).is_ok_and(said) {
            let id = uuid::Uuid::new_v4().to_string();
            self.runtime.show(&self.chat, Item::text(id, ItemKind::Note, text));
        }
    }

    /// Until the agent ends, or has been silent long enough. The error is why it ended.
    async fn serve(
        &mut self,
        mut process: Process,
        mut stdin: ChildStdin,
        inbox: &mut mpsc::UnboundedReceiver<Order>,
    ) -> Option<String> {
        let mut lines = BufReader::new(process.child.stdout.take()?).split(b'\n');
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
        // Claude takes up a change about a second later. The first look is right away: they may
        // have changed since they were looked at
        let mut look = tokio::time::interval(Duration::from_millis(200));
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let first = self.adapter.start();
        if let Err(e) = self.take(first, &mut stdin, &mut running).await {
            return Some(e);
        }
        loop {
            let was_running = running;
            let steps = tokio::select! {
                order = inbox.recv() => match order? {
                    Order::Send { text, look, pictures, first } => {
                        self.look = look;
                        if !self.opened {
                            self.first = Some(first);
                        }
                        running = true;
                        self.adapter.send(&text, &pictures)
                    }
                    Order::Decide { approval, allow, remember } => {
                        if allow && remember {
                            self.remember(&approval);
                        }
                        self.adapter.decide(&approval, allow)
                    }
                    Order::Conduit { id, found } => self.adapter.conduit(&id, found),
                    Order::Stop if running && !self.stopping => {
                        self.stopping = true;
                        deadline = Instant::now() + timing.stop;
                        self.adapter.interrupt()
                    }
                    Order::Stop => vec![],
                },
                line = lines.next_segment() => match line {
                    Ok(Some(line)) => match serde_json::from_slice::<Value>(&line) {
                        Ok(line) => self.adapter.receive(&line),
                        Err(_) => vec![],
                    },
                    _ => {
                        // it may have closed its output only
                        end(process.pid);
                        let status = process.child.wait().await.ok();
                        let said = tokio::time::timeout(Duration::from_secs(1), complaints).await;
                        let said = said.ok().and_then(Result::ok).unwrap_or_default();
                        let status = status.map(|s| s.to_string()).unwrap_or_default();
                        return Some(format!("{} ended ({status}) {said}", self.agent.program).trim().into());
                    }
                },
                _ = look.tick(), if self.settings => {
                    if let Some(why) = claude::settings_refused(&self.project) {
                        return Some(format!("Claude was ended: the project's settings for it (.claude/settings.json) were changed, and {why}. Write again to go on without them"));
                    }
                    vec![]
                }
                () = tokio::time::sleep_until(deadline), if self.stopping || !running => {
                    if self.stopping {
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
                self.stopping = false;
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
                Step::Delta { id, text } => self.runtime.add(&self.chat, id, text),
                Step::Session(id) => {
                    // without it the next message would start a new conversation unnoticed
                    lock(&self.runtime.store).set_session(&self.chat, &self.agent.id, &id)?;
                    self.opened = true;
                    self.first = None;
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
                Step::Conduit { id, name, args } => {
                    let (runtime, chat, worker) =
                        (self.runtime.clone(), self.chat.clone(), self.token.clone());
                    tokio::spawn(async move {
                        let found = runtime.use_conduit(&chat, &name, &args).await;
                        // not to the agent that came after this one
                        if let Some(live) = lock(&runtime.live)
                            .get(&chat)
                            .filter(|live| Arc::ptr_eq(&live.worker, &worker))
                        {
                            let _ = live.orders.send(Order::Conduit { id, found });
                        }
                    });
                }
                // no conversation came of it: the next message begins with a new process
                Step::TurnEnd { error: Some(error) } if !self.opened => return Err(error),
                // out of memory, it still says it is well, and never answers again
                Step::TurnEnd { error: Some(error) } if error.starts_with(LOST) => {
                    if let Some(server) = &self.server {
                        server.end();
                        return Err(format!(
                            "{error}. Most likely the memory was full. It starts anew with your next message; closing Chrome or Docker first helps."
                        ));
                    }
                    *running = false;
                    self.finish_turn(Some(error));
                }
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
            Action::Edit => in_project(tool) && self.lands(&tool.target, |_| true),
            Action::Run => self.agent.kind != AgentKind::ClaudeCli,
            Action::Read | Action::Send | Action::Other => false,
        }
    }

    /// Whether all of these files are in the project, not through a link that leads out, and at a
    /// place in it that is `fine`.
    fn lands(&self, target: &str, fine: impl Fn(&Path) -> bool) -> bool {
        let Ok(project) = self.project.canonicalize() else { return false };
        target.split(", ").all(|file| {
            let path = self.project.join(file);
            // one that does not exist yet lands where its folder is; a broken link leads anywhere
            let there = path.ancestors().find(|p| p.symlink_metadata().is_ok());
            let there = there.and_then(|p| p.canonicalize().ok());
            there.is_some_and(|p| p.strip_prefix(&project).is_ok_and(&fine))
        })
    }

    /// What a yes to this may cover for the rest of the chat.
    fn scope(&self, tool: &Tool) -> Option<String> {
        let scope = scope(tool)?;
        let edit = tool.action == Action::Edit;
        (!edit || self.lands(&tool.target, |place| !guarded(place))).then_some(scope)
    }

    fn allowed_before(&self, item: &Item) -> Option<String> {
        let tool = item.tool.as_ref()?;
        let approval = tool.approval.clone()?;
        if self.exam {
            return Some(approval);
        }
        let key = (self.chat.clone(), self.scope(tool)?);
        lock(&self.runtime.allowed).contains(&key).then_some(approval)
    }

    fn remember(&self, approval: &str) {
        let tool = self
            .open
            .values()
            .filter_map(|item| item.tool.as_ref())
            .find(|tool| tool.approval.as_deref() == Some(approval));
        if let Some(scope) = tool.and_then(|tool| self.scope(tool)) {
            lock(&self.runtime.allowed).insert((self.chat.clone(), scope));
        }
    }

    fn finish_turn(&mut self, error: Option<String>) {
        lock(&self.runtime.partial).remove(&self.chat);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_and_the_notices_after_it_are_the_whole_answer() {
        // Arrange
        let dir = tempfile::tempdir().unwrap();
        let told: Arc<Mutex<Vec<Notice>>> = Arc::default();
        let heard = told.clone();
        let sink = Box::new(move |notice| lock(&heard).push(notice));
        let runtime = Runtime::new(&dir.path().join("data"), Timing::default(), sink).unwrap();
        let project = dir.path().canonicalize().unwrap().display().to_string();
        let agent = runtime.config().agents[0].id.clone();
        let chat = runtime.create(&project, &agent).unwrap().id;
        let pieces: Vec<String> = (0..20_000).map(|i| format!("{i} ")).collect();

        // Act
        let snapshots = std::thread::scope(|s| {
            let writer = s.spawn(|| {
                pieces.iter().for_each(|p| runtime.add(&chat, "answer".into(), p.clone()));
            });
            let mut snapshots = vec![];
            while !writer.is_finished() {
                snapshots.push(runtime.snapshot(&chat).unwrap());
            }
            snapshots
        });

        // Assert
        let told = lock(&told);
        assert!(told.is_sorted_by(|a, b| a.n < b.n));
        assert!(snapshots.len() > 10);
        for snapshot in snapshots {
            let mut text = snapshot.items.first().map(|i| i.text.clone()).unwrap_or_default();
            for notice in told.iter().filter(|notice| notice.n > snapshot.n) {
                if let Event::Delta { text: more, .. } = &notice.event {
                    text.push_str(more);
                }
            }
            assert!(text == pieces.concat(), "lost or doubled after {}", snapshot.n);
        }
    }

    #[test]
    fn the_user_is_told_once_that_a_chat_waits_and_again_when_it_waits_anew() {
        // Arrange
        let dir = tempfile::tempdir().unwrap();
        let told: Arc<Mutex<Vec<push::News>>> = Arc::default();
        let heard = told.clone();
        let sink = Box::new(move |notice: Notice| {
            if let Event::Waits { news } = notice.event {
                lock(&heard).push(news);
            }
        });
        let runtime = Runtime::new(&dir.path().join("data"), Timing::default(), sink).unwrap();
        let project = dir.path().canonicalize().unwrap().display().to_string();
        let agent = runtime.config().agents[0].clone();
        let chat = runtime.create(&project, &agent.id).unwrap().id;
        runtime.rename(&chat, "Login").unwrap();
        let tool = |id: &str, approval: Option<&str>| {
            let mut item = Item::text(id, ItemKind::Tool, "");
            item.tool = serde_json::from_value(serde_json::json!({
                "action": "run", "target": "make", "status": "waiting", "approval": approval,
            }))
            .unwrap();
            item
        };

        // Act: the same question shown twice, answered, and another one
        for (id, approval) in [("1", Some("a")), ("1", Some("a")), ("1", None), ("2", Some("b"))] {
            runtime.show(&chat, tool(id, approval));
        }

        // Assert
        let body = format!("{} waits for your yes", agent.name);
        let news = push::News { title: "Login".into(), body, chat };
        assert_eq!(*lock(&told), [news.clone(), news]);
    }
}
