//! Teams the user put together once, to begin a chat or planned work with.

use serde::{Deserialize, Serialize};

use crate::config::Config;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Team {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    /// The agent the user talks to. It gives work to the others.
    pub lead: String,
    pub members: Vec<String>,
}

const MOST: usize = 30;

impl Team {
    pub fn has(&self, agent: &str) -> bool {
        self.lead == agent || self.members.iter().any(|m| m == agent)
    }
}

pub fn checked(teams: Vec<Team>, config: &Config) -> Result<Vec<Team>, String> {
    if teams.len() > MOST {
        return Err(format!("at most {MOST} teams"));
    }
    let mut done: Vec<Team> = vec![];
    for mut team in teams {
        team.name = team.name.trim().into();
        team.about = team.about.trim().into();
        let name = team.name.clone();
        if name.is_empty() {
            return Err("a team needs a name".into());
        }
        if done.iter().any(|other| other.name == name) {
            return Err(format!("\"{name}\" is there twice"));
        }
        if team.members.is_empty() {
            return Err(format!("\"{name}\" needs at least one agent besides the one in charge"));
        }
        let mut all = team.members.iter().chain(std::iter::once(&team.lead));
        let unknown = all.any(|id| config.agent(id).is_none());
        drop(all);
        if unknown {
            return Err(format!("\"{name}\": one of its agents is not in the list"));
        }
        if team.id.is_empty() {
            team.id = uuid::Uuid::new_v4().to_string();
        }
        done.push(team);
    }
    Ok(done)
}
