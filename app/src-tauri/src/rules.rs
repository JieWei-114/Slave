//! Who does what, as the user decided it. Slave itself keeps to it: which agent is asked first,
//! who takes over when that one fails, and who checks the result.

use serde::{Deserialize, Serialize};

use crate::config::Config;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// The kind of work, in the user's words. The lead matches tasks to it.
    pub work: String,
    /// The first is asked; the next only when the one before failed or may not be used.
    pub agents: Vec<String>,
    pub check: Option<String>,
}

const MOST: usize = 20;

pub fn default() -> Vec<Rule> {
    let rule = |work: &str, agents: &[&str], check: Option<&str>| Rule {
        work: work.into(),
        agents: agents.iter().map(|a| (*a).into()).collect(),
        check: check.map(Into::into),
    };
    vec![
        rule("Reading many files, finding things", &["claude-haiku", "claude"], None),
        rule("Translating and tidying text", &["claude-haiku", "qwen"], None),
        rule("Simple edits in many places", &["claude-haiku", "codex"], Some("codex")),
        rule("Design, hard bugs, risky changes", &["claude", "codex"], Some("codex")),
    ]
}

/// The rules, tidied, or what is wrong with them.
pub fn checked(rules: Vec<Rule>, config: &Config) -> Result<Vec<Rule>, String> {
    if rules.len() > MOST {
        return Err(format!("at most {MOST} kinds of work"));
    }
    let mut done: Vec<Rule> = vec![];
    for mut rule in rules {
        rule.work = rule.work.split_whitespace().collect::<Vec<_>>().join(" ");
        let work = &rule.work;
        if work.is_empty() || work.chars().count() > 100 {
            return Err("a kind of work needs a name of up to 100 characters".into());
        }
        if done.iter().any(|other| other.work == *work) {
            return Err(format!("\"{work}\" is there twice"));
        }
        if rule.agents.is_empty() {
            return Err(format!("\"{work}\" needs an agent"));
        }
        if let Some(id) = rule.agents.iter().chain(&rule.check).find(|a| config.agent(a).is_none())
        {
            return Err(format!("\"{work}\": `{id}` is not in the list of agents"));
        }
        if rule.check.as_ref() == rule.agents.first() {
            return Err(format!("\"{work}\": an agent cannot check its own work"));
        }
        done.push(rule);
    }
    Ok(done)
}
