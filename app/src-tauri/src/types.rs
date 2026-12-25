use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One entry of a conversation, the same whichever agent wrote it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: ItemKind,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<Tool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<Member>,
    /// Their names; the pictures themselves are files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
    /// The files themselves are in Conduit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ChatFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatFile {
    /// Conduit's number of it: 3 is F3 there.
    pub id: i64,
    pub name: String,
    pub pages: i64,
    /// The user put it into their knowledge.
    #[serde(default)]
    pub kept: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    User,
    Text,
    Tool,
    Error,
    /// Slave's own remark: another agent took over.
    Note,
    /// A part of the work given to another agent; the text is its answer.
    Member,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    /// Its own chat, where its steps are.
    pub chat: String,
    /// Which of the lead's questions to it this is, from 1.
    #[serde(default = "first")]
    pub turn: usize,
    /// The agent's name.
    pub agent: String,
    pub task: String,
    /// What it does for whom, when that is not simply the lead's task.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Word for word what it was told: its task, and what it was given to know.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub given: String,
    /// Its chat is one of the user's own, not a helper's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    /// It may change files.
    pub changes: bool,
    pub status: ToolStatus,
    #[serde(default)]
    pub spent: Spent,
    /// What it changed in a copy of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
}

/// Work done in a copy of the folder. It is not in the folder unless the user took it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub id: String,
    pub files: Vec<String>,
    pub diff: String,
    /// Git's names for the folder before and after.
    pub base: String,
    pub result: String,
    pub review: Review,
    /// Why it could not be taken: files that were changed in the same places since.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clash: Vec<String>,
    /// While it can be taken out of the folder again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Trees>,
    /// It was in the folder, and the user took it out again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
}

impl Change {
    /// The change itself, or the way back from it.
    pub fn turned(&self, back: bool) -> Self {
        let mut change = self.clone();
        if let Some(Trees { before, after }) = self.undo.clone().filter(|_| back) {
            (change.base, change.result) = (after, before);
        }
        change
    }
}

/// Git's names for the folder right before a change came in, and right after.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trees {
    pub before: String,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Review {
    Waiting,
    Taken,
    Left,
}

fn first() -> usize {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub action: Action,
    /// The command, the file, or what else it acts on.
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    pub status: ToolStatus,
    /// Set while the agent waits for the user: what the answer is addressed to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Edit,
    Run,
    Read,
    /// Something goes out to a connection of the user's.
    Send,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Running,
    Waiting,
    Done,
    Failed,
    Denied,
}

impl Item {
    pub fn text(id: impl Into<String>, kind: ItemKind, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            text: text.into(),
            tool: None,
            member: None,
            pictures: vec![],
            files: vec![],
        }
    }

    pub fn tool(id: impl Into<String>, tool: Tool) -> Self {
        Self {
            id: id.into(),
            kind: ItemKind::Tool,
            text: String::new(),
            tool: Some(tool),
            member: None,
            pictures: vec![],
            files: vec![],
        }
    }

    pub fn member(member: Member) -> Self {
        let id = uuid::Uuid::new_v4().to_string();
        Self {
            id,
            kind: ItemKind::Member,
            text: String::new(),
            tool: None,
            member: Some(member),
            pictures: vec![],
            files: vec![],
        }
    }

    /// A tool the agent will not finish any more: its turn ended or its process is gone.
    pub fn close_unfinished(&mut self) -> bool {
        if let Some(member) = &mut self.member {
            let open = member.status == ToolStatus::Running;
            if open {
                member.status = ToolStatus::Failed;
            }
            return open;
        }
        let Some(tool) = &mut self.tool else { return false };
        tool.approval = None;
        if tool.action == Action::Send && tool.status == ToolStatus::Running {
            tool.output = Some(crate::runtime::UNKNOWN.into());
        }
        tool.status = match tool.status {
            ToolStatus::Waiting => ToolStatus::Denied,
            ToolStatus::Running => ToolStatus::Failed,
            _ => return false,
        };
        true
    }
}

/// Tokens really used. An agent sends the whole conversation again with every step, so this grows
/// much faster than its context.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spent {
    /// Read for the first time.
    pub fresh: u64,
    /// Read again from the provider's cache, at a small part of the price.
    pub cached: u64,
    /// Written, thinking included: the most expensive.
    pub written: u64,
}

impl std::ops::Add for Spent {
    type Output = Self;
    fn add(self, more: Self) -> Self {
        Self {
            fresh: self.fresh + more.fresh,
            cached: self.cached + more.cached,
            written: self.written + more.written,
        }
    }
}

impl std::ops::Sub for Spent {
    type Output = Self;
    fn sub(self, less: Self) -> Self {
        Self {
            fresh: self.fresh.saturating_sub(less.fresh),
            cached: self.cached.saturating_sub(less.cached),
            written: self.written.saturating_sub(less.written),
        }
    }
}

/// How full the context is and how much of the plan is used, as the agent itself reports it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub model: Option<String>,
    pub context_used: Option<u64>,
    pub context_window: Option<u64>,
    #[serde(default)]
    pub limits: Vec<Limit>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub label: String,
    pub used_percent: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

/// What an adapter asks for, after a line from its agent or an action of the user.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// one at a time, and most are the large one
#[allow(clippy::large_enum_variant)]
pub enum Step {
    /// Send this line to the agent.
    Write(Value),
    /// Add the item, or replace the one with the same id.
    Item(Item),
    /// More text for an item being written.
    Delta {
        id: String,
        text: String,
    },
    /// The agent's own id for the conversation, to resume it later.
    Session(String),
    Usage(Usage),
    /// Used since the last such step.
    Spent(Spent),
    /// A local agent has no network: Slave uses this tool of Conduit for it.
    Conduit {
        id: String,
        name: String,
        args: Value,
    },
    /// What it is busy with, for as long as nothing else comes.
    Status(String),
    TurnEnd {
        error: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_that_was_cut_off_is_not_said_to_have_failed() {
        let mut item = Item::tool(
            "1",
            Tool {
                action: Action::Send,
                target: "x".into(),
                diff: None,
                output: None,
                status: ToolStatus::Running,
                approval: None,
            },
        );
        assert!(item.close_unfinished());
        assert!(item.tool.unwrap().output.unwrap().contains("NOT KNOWN"));
    }
}
