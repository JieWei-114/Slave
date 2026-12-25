use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// `config.json` in Slave's data folder. Everything in it is optional.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The agents to choose from: a new model is a line here, not a change of code.
    #[serde(default = "default_agents")]
    pub agents: Vec<Agent>,
    /// Folders no agent may work in or read.
    #[serde(default)]
    pub blocked: Vec<String>,
    /// Ports of this machine a local agent may reach besides its model: a test database, say.
    /// "*" is all of them, and then whatever on this machine passes traffic on is a way out.
    #[serde(default)]
    pub local_ports: Vec<String>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub voice: Voice,
    #[serde(default)]
    pub conduit: Conduit,
    /// Tools the user added for the agents.
    #[serde(default)]
    pub tools: Vec<Extra>,
}

/// A program that offers tools to agents (MCP).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Extra {
    pub id: String,
    pub name: String,
    pub about: String,
    /// How it is started; `{project}` is the chat's folder.
    pub command: String,
    pub on: bool,
    /// The user is asked before it does what may change something: also when nothing is said.
    #[serde(default = "yes")]
    pub ask: bool,
    /// It runs outside Slave's lock and can read closed folders: Chrome has a lock of its own and
    /// does not start in another.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unlocked: bool,
    /// What it takes of each conversation, as it was last seen.
    pub tokens: usize,
}

fn yes() -> bool {
    true
}

impl Extra {
    /// The ready-made browser always; one that was kept before this was a setting does not say so.
    pub fn own_lock(&self) -> bool {
        self.unlocked || self.id == "browser"
    }

    pub fn checked(mut self) -> Result<Self, String> {
        for text in [&mut self.id, &mut self.name, &mut self.about, &mut self.command] {
            *text = text.trim().to_owned();
        }
        if self.name.is_empty() {
            return Err("a tool needs a name".into());
        }
        if shlex::split(&self.command).is_none_or(|parts| parts.is_empty()) {
            return Err(format!("{}: its command is empty or has an open quote", self.name));
        }
        // agents know it by this
        if self.id.is_empty() {
            self.id = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        }
        if !self.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
            return Err(format!("{}: its id takes small letters and digits", self.name));
        }
        Ok(self)
    }
}

/// The user's notes, tasks and tools, in an app of its own on this Mac.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Conduit {
    pub on: bool,
    pub url: String,
    /// All its tools, and not only notes, tasks and skills.
    pub all: bool,
    /// The local model may look things up on the web through it, outside offline folders.
    pub web: bool,
}

impl Default for Conduit {
    fn default() -> Self {
        Self { on: false, url: "http://localhost:7788/mcp".into(), all: false, web: true }
    }
}

impl Conduit {
    /// Its key goes there: to this machine only.
    fn checked(mut self) -> Result<Self, String> {
        self.url = self.url.trim().into();
        let url = reqwest::Url::parse(&self.url).ok().filter(|url| {
            url.scheme() == "http"
                && url.username().is_empty()
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        });
        url.map(|_| self).ok_or_else(|| "Conduit's address is http://localhost:…/mcp".into())
    }
}

/// Speech to text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Voice {
    /// A Hugging Face name, or a folder.
    pub model: String,
    /// Names it would not know, and would write down as something that sounds alike.
    pub words: String,
    /// The voice of this Mac that reads aloud, and its words a minute.
    pub reader: String,
    pub pace: u16,
    /// Tells by itself when an agent is done, or waits for a yes.
    pub aloud: bool,
    /// Keys that work in every app, empty for none: they take down speech,
    pub keys_speak: String,
    /// read the selected text aloud,
    pub keys_read: String,
    /// and bring it into a new chat.
    pub keys_ask: String,
}

impl Voice {
    pub fn keys(&self) -> [&str; 3] {
        [&self.keys_speak, &self.keys_read, &self.keys_ask]
    }
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            model: "mlx-community/Qwen3-ASR-1.7B-8bit".into(),
            words: "Slave, Conduit, Claude, Codex, Qwen, commit, push, pull request, \
                    review, runtime"
                .into(),
            reader: "Tingting".into(),
            pace: 200,
            aloud: false,
            keys_speak: String::new(),
            keys_read: String::new(),
            keys_ask: String::new(),
        }
    }
}

/// How far the agents may go by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// Helpers at work at the same time, over all chats: each is a process of some hundred MB.
    pub helpers_at_once: usize,
    /// Parts one message of the user may be divided into: a lead that goes round in circles must
    /// not empty the plan.
    pub parts_a_message: usize,
    /// Nothing new is begun with a plan that is used this much.
    pub plan_percent: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Self { helpers_at_once: 3, parts_a_message: 12, plan_percent: 100 }
    }
}

impl Limits {
    fn checked(self) -> Result<Self, String> {
        for (name, value, most) in [
            ("helpers at the same time", self.helpers_at_once, 8),
            ("parts of one message", self.parts_a_message, 50),
            ("percent of a plan", self.plan_percent.into(), 100),
        ] {
            if value < 1 || value > most {
                return Err(format!("{name}: 1 to {most}"));
            }
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: AgentKind,
    /// The program to start: a name found on PATH, or a full path. None for a service.
    #[serde(default)]
    pub program: String,
    /// What it is good for and what it costs: a lead picks its helpers by this.
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub model: Option<String>,
    /// Of a service: where it is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub address: String,
    /// Of a service: its model takes pictures. Of a local model Slave sees it by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sees: bool,
    /// Slave's own only: the most tokens a conversation may take. More needs more memory.
    #[serde(default = "default_context")]
    pub context: u64,
    /// Local only: think before each step. Better, and several times slower.
    #[serde(default)]
    pub thinking: bool,
    /// Who it is and how it works, in every chat: two agents of one model are told apart by it.
    #[serde(default)]
    pub role: String,
    /// What it may use besides its own tools: names of `runtime::hands`.
    #[serde(default)]
    pub uses: Vec<String>,
}

/// It goes along with every step of the agent, so its length is paid for each time.
pub const MOST_ROLE: usize = 12_000;

fn default_context() -> u64 {
    32_768
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    ClaudeCli,
    CodexAppServer,
    /// Slave's own agent with a model on this machine, kept off the network.
    Local,
    /// Slave's own agent with a model that someone else runs, at an address that speaks as
    /// OpenAI's does: Gemini, OpenRouter, Ollama and most others.
    Service,
}

impl AgentKind {
    /// Slave's own agent: its conversation is a file here, and it has no network of its own.
    pub fn own(self) -> bool {
        matches!(self, Self::Local | Self::Service)
    }
}

fn agent(
    id: &str,
    name: &str,
    kind: AgentKind,
    program: &str,
    model: Option<&str>,
    about: &str,
) -> Agent {
    Agent {
        id: id.into(),
        name: name.into(),
        kind,
        program: program.into(),
        about: about.into(),
        model: model.map(Into::into),
        address: String::new(),
        context: default_context(),
        thinking: false,
        role: String::new(),
        uses: vec![],
        sees: false,
    }
}

fn default_agents() -> Vec<Agent> {
    vec![
        agent(
            "claude",
            "Claude",
            AgentKind::ClaudeCli,
            "claude",
            None,
            "strong and expensive: design, hard bugs, review",
        ),
        agent(
            "claude-haiku",
            "Claude Haiku",
            AgentKind::ClaudeCli,
            "claude",
            Some("haiku"),
            "fast and cheap: searching, reading, simple edits",
        ),
        agent(
            "codex",
            "Codex",
            AgentKind::CodexAppServer,
            "codex",
            None,
            "strong at code, from another company: hard parts, a second opinion",
        ),
        agent(
            "qwen",
            "Qwen 3.6 (this Mac)",
            AgentKind::Local,
            "mlx_lm.server",
            Some("mlx-community/Qwen3.6-35B-A3B-4bit"),
            "free, runs on this machine, slow to read: one small task at a time",
        ),
    ]
}

impl Default for Config {
    fn default() -> Self {
        Self {
            agents: default_agents(),
            blocked: vec![],
            local_ports: vec![],
            limits: Limits::default(),
            voice: Voice::default(),
            conduit: Conduit::default(),
            tools: vec![],
        }
    }
}

impl Config {
    /// A file that cannot be read is an error, not the defaults: it may hold a blocked folder.
    pub fn load(data: &Path) -> Result<Self, String> {
        let path = data.join("config.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let config: Self =
                    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                // they become part of the lock's rules
                match config.local_ports.iter().find(|p| !is_port(p)) {
                    Some(port) => Err(format!("{}: not a port: {port}", path.display())),
                    None => Ok(config),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// As the user set them in the window; what is there already is not looked at again.
    /// Those that are on, as an agent has them.
    pub fn tools_in_use(&self) -> Vec<(&str, &str, bool, bool)> {
        let on = self.tools.iter().filter(|t| t.on);
        on.map(|t| (t.id.as_str(), t.command.as_str(), t.ask, t.unlocked)).collect()
    }

    pub fn tools_on(&self) -> Vec<String> {
        self.tools.iter().filter(|t| t.on).map(|t| t.id.clone()).collect()
    }

    pub fn checked(mut self, old: &Self) -> Result<Self, String> {
        for at in 0..self.agents.len() {
            let mut agent = self.agents[at].clone();
            for text in [&mut agent.name, &mut agent.program, &mut agent.about, &mut agent.role] {
                *text = text.trim().to_owned();
            }
            agent.model = agent.model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty());
            let wrong = |what: &str| Err(format!("{}: {what}", agent.name));
            let program = agent.kind == AgentKind::Service || !agent.program.is_empty();
            if agent.name.is_empty() || !program {
                return Err("an agent needs a name and a program".into());
            }
            if agent.kind.own() && agent.model.is_none() {
                return wrong("it needs the name of a model");
            }
            if agent.kind == AgentKind::Service {
                match crate::runtime::relay::address(&agent.address) {
                    Ok(address) => agent.address = address,
                    Err(e) => return wrong(&e),
                }
            }
            if agent.context < 4_096 {
                return wrong("a context under 4096 tokens is too small to work with");
            }
            if agent.role.chars().count() > MOST_ROLE {
                return wrong(&format!("a role of more than {MOST_ROLE} characters"));
            }
            // a chat's session belongs to the program that made it
            if old.agent(&agent.id).is_some_and(|o| o.kind != agent.kind) {
                return wrong("its kind cannot change; add a new agent");
            }
            if agent.id.is_empty() {
                agent.id = uuid::Uuid::new_v4().to_string();
            }
            let others = &self.agents[..at];
            if others.iter().any(|a| a.id == agent.id || a.name == agent.name) {
                return wrong("this name is there twice");
            }
            self.agents[at] = agent;
        }
        if self.agents.is_empty() {
            return Err("at least one agent is needed".into());
        }
        let tidy = |list: Vec<String>| -> Vec<String> {
            list.iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect()
        };
        self.limits = self.limits.checked()?;
        self.conduit = self.conduit.checked()?;
        self.tools = self.tools.into_iter().map(Extra::checked).collect::<Result<_, _>>()?;
        for (at, tool) in self.tools.iter().enumerate() {
            if self.tools[..at].iter().any(|t| t.id == tool.id || t.name == tool.name) {
                return Err(format!("{}: this tool is there twice", tool.name));
            }
        }
        self.voice.words = self.voice.words.trim().into();
        self.voice.model = self.voice.model.trim().into();
        if self.voice.model.is_empty() {
            self.voice.model = Voice::default().model;
        }
        if !(80..=500).contains(&self.voice.pace) {
            return Err("reading aloud: 80 to 500 words a minute".into());
        }
        let [a, b, c] = self.voice.keys();
        if (!a.is_empty() && (a == b || a == c)) || (!b.is_empty() && b == c) {
            return Err("the same keys are chosen for two things".into());
        }
        self.blocked = tidy(self.blocked);
        self.local_ports = tidy(self.local_ports);
        for folder in self.blocked.iter().filter(|b| !old.blocked.contains(b)) {
            // one mistyped would protect nothing
            if !expand(folder).is_absolute() || !expand(folder).is_dir() {
                return Err(format!("{folder} is not a folder on this machine"));
            }
        }
        match self.local_ports.iter().find(|p| !is_port(p)) {
            Some(port) => Err(format!("not a port: {port}")),
            None => Ok(self),
        }
    }

    /// The old file stays whole until the new one is.
    pub fn save(&self, data: &Path) -> Result<(), String> {
        let path = data.join("config.json");
        let new = data.join("config.json.new");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&new, text)
            .and_then(|()| std::fs::rename(&new, &path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn agent(&self, id: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.id == id)
    }

    /// The project's real path, refused when it lies in a closed folder. One that lies in the
    /// project is kept from the agent by a lock.
    pub fn project(&self, path: &str) -> Result<PathBuf, String> {
        let real = real(path)?;
        match self.closed_by(&real) {
            Some(folder) => Err(format!("{folder} is closed to all agents (Settings, Folders)")),
            None => Ok(real),
        }
    }

    /// As `project`, for what is copied whole: nothing in it may be closed either.
    pub fn whole(&self, path: &str) -> Result<PathBuf, String> {
        let project = self.project(path)?;
        match self.closed().find(|folder| folder.starts_with(&project)) {
            Some(folder) => Err(format!("{} lies in it, and is closed", folder.display())),
            None => Ok(project),
        }
    }

    /// The closed folder this one is, or lies in, as the user wrote it.
    pub fn closed_by(&self, real: &Path) -> Option<&str> {
        let here = |folder: &&String| real.starts_with(settled(folder));
        self.blocked.iter().find(here).map(String::as_str)
    }

    pub fn closed(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.blocked.iter().map(|folder| settled(folder))
    }
}

pub fn real(path: &str) -> Result<PathBuf, String> {
    let real = expand(path).canonicalize().map_err(|e| format!("{path}: {e}"))?;
    if real.is_dir() { Ok(real) } else { Err(format!("{path} is not a folder")) }
}

/// Without links, as the system's locks need it; as written if it is not there now.
pub fn settled(path: &str) -> PathBuf {
    let folder = expand(path);
    folder.canonicalize().unwrap_or(folder)
}

fn is_port(port: &str) -> bool {
    port == "*" || port.parse::<u16>().is_ok()
}

fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_folder_is_closed_from_above_from_inside_and_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("company/repo");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir(dir.path().join("mine")).unwrap();
        std::os::unix::fs::symlink(&inside, dir.path().join("link")).unwrap();
        let config = Config {
            agents: vec![],
            local_ports: vec![],
            limits: Limits::default(),
            voice: Voice::default(),
            conduit: Conduit::default(),
            tools: vec![],
            blocked: vec![dir.path().join("company").display().to_string()],
        };
        let open = |p: &str| config.project(&dir.path().join(p).display().to_string()).is_ok();

        assert!(open("mine"));
        assert!(!open("company"));
        assert!(!open("company/repo"));
        assert!(!open("link"));
        assert!(open(""), "the folder above is open, a lock keeps the blocked one closed");
        let above = dir.path().display().to_string();
        assert!(config.whole(&above).is_err(), "but it is not copied");
    }

    #[test]
    fn settings_from_the_window_are_checked_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let old = Config { blocked: vec!["/not/there/any/more".into()], ..Config::default() };
        let try_it = |change: fn(&mut Config)| {
            let mut new = old.clone();
            change(&mut new);
            new.checked(&old)
        };

        let new = try_it(|c| {
            c.agents.push(Agent { id: String::new(), name: " New ".into(), ..c.agents[0].clone() });
        });
        let new = new.unwrap();
        assert!(new.agents[4].name == "New" && !new.agents[4].id.is_empty());
        new.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()).unwrap(), new);

        assert!(try_it(|c| c.blocked.push("~/Desktp/typo".into())).is_err());
        assert!(try_it(|c| c.agents[0].kind = AgentKind::Local).is_err());
        assert!(try_it(|c| c.agents[1].name = "Claude".into()).is_err());
        let twice = |c: &mut Config| {
            c.voice.keys_read = "Alt+Space".into();
            c.voice.keys_ask = "Alt+Space".into();
        };
        assert!(try_it(twice).is_err());
        assert!(try_it(|c| c.local_ports.push("80\") (allow network*".into())).is_err());
    }

    #[test]
    fn a_broken_config_is_an_error_not_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.json"), "{\"blockd\": []}").unwrap();

        assert!(Config::load(dir.path()).is_err());
    }
}
