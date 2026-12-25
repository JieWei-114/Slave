//! One adapter per way of talking to an agent. An adapter does no I/O: it is given the lines the
//! agent wrote and the user's actions, and answers with the steps to take. The runtime takes them.

pub mod claude;
pub mod codex;
mod local;

pub use codex::plan_limits as codex_limits;

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::{Agent, AgentKind};
use crate::local::Options;
use crate::types::Step;

/// Base64, and what it is: `image/png` or `image/jpeg`.
pub struct Picture {
    pub kind: String,
    pub data: String,
}

pub trait Adapter: Send {
    /// The program's arguments; `resume` is the agent's id of a conversation to go on with.
    fn args(&self, resume: Option<&str>) -> Vec<String>;
    /// The process has started.
    fn start(&mut self) -> Vec<Step>;
    fn send(&mut self, text: &str, pictures: &[Picture]) -> Vec<Step>;
    fn receive(&mut self, line: &Value) -> Vec<Step>;
    /// The user's answer. An approval that is no longer waiting gives no steps.
    fn decide(&mut self, approval: &str, allow: bool) -> Vec<Step>;
    fn interrupt(&mut self) -> Vec<Step>;
    /// Whether it may read the settings of the project; if not, the project's instructions.
    fn project(&mut self, _settings: bool, _instructions: String) {}
    /// Where its model answers, and what it has to show there.
    fn reach(&mut self, _port: u16, _pass: &str, _model: &str) {}
    /// What came of a `Step::Conduit`.
    fn conduit(&mut self, _id: &str, _found: Result<String, String>) -> Vec<Step> {
        vec![]
    }
}

/// `options` are for Slave's own agent only. In an `exam` nobody answers: the agent runs commands by
/// itself, in a lock without network that lets it write in the project only.
pub fn adapter(
    agent: &Agent,
    project: &Path,
    resume: Option<&str>,
    options: Options,
    exam: bool,
    closed: &[PathBuf],
) -> Box<dyn Adapter> {
    let project: PathBuf = project.into();
    match agent.kind {
        AgentKind::ClaudeCli => {
            let role = agent.role.clone();
            Box::new(claude::Claude::new(agent.model.clone(), role, project, exam, closed.into()))
        }
        AgentKind::Local | AgentKind::Service => Box::new(local::Local(options)),
        AgentKind::CodexAppServer => Box::new(codex::Codex::new(
            agent.model.clone(),
            agent.role.clone(),
            project,
            resume.map(Into::into),
            exam,
            closed.into(),
        )),
    }
}

/// The most of a tool's output that is kept: its end, where the errors are.
const MAX_OUTPUT: usize = 20_000;

pub fn tail(output: &str) -> String {
    if output.len() <= MAX_OUTPUT {
        return output.into();
    }
    let mut from = output.len() - MAX_OUTPUT;
    while !output.is_char_boundary(from) {
        from += 1;
    }
    format!("… {from} bytes left out\n{}", &output[from..])
}

/// The path as seen from the project, when it lies in it.
fn relative(path: &str, project: &Path) -> String {
    Path::new(path).strip_prefix(project).map_or_else(|_| path.into(), |p| p.display().to_string())
}

fn str_at<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_output_keeps_its_end_and_never_splits_a_character() {
        let output = format!("{}错误", "字".repeat(MAX_OUTPUT));

        assert!(tail(&output).ends_with("错误"));
    }
}
