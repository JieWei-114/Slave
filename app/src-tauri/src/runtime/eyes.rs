//! Local agents look at pictures with a program of their own (mlx-vlm), downloaded when the user
//! asks for it: the one that answers otherwise leaves out the part of a model that sees.

use std::path::PathBuf;

use tokio::process::Command;

use super::voice::run;
use super::{Runtime, find};
use crate::config::{Agent, AgentKind};
use crate::model;
use crate::types::Item;

/// Changing it sets it up again.
const PROGRAMS: &str = "mlx-vlm==0.8.6";
/// The tokens a picture takes at most.
const A_PICTURE: u64 = 1_600;

impl Runtime {
    fn eyes_home(&self) -> PathBuf {
        self.data.join("studio/eyes")
    }

    /// The program that shows a model pictures, once it is there.
    fn eyes(&self) -> Option<PathBuf> {
        let kept = std::fs::read_to_string(self.eyes_home().join("programs")).ok()?;
        let python = self.eyes_home().join("env/bin/python");
        (kept == PROGRAMS && python.exists()).then_some(python)
    }

    /// It can be given pictures.
    pub fn sees(&self, agent: &Agent) -> bool {
        match agent.kind {
            AgentKind::Local => self.eyes().is_some() && could_see(agent),
            AgentKind::Service => agent.sees,
            _ => true,
        }
    }

    /// How many pictures its conversation has room for: a quarter of it.
    pub(super) fn room_for_pictures(agent: &Agent) -> usize {
        if agent.kind.own() {
            usize::try_from(agent.context / 4 / A_PICTURE).unwrap_or(1).max(1)
        } else {
            super::pictures::MOST
        }
    }

    /// The program a local agent needs in a chat with these items, if they hold pictures.
    pub(super) fn eyes_for(&self, agent: &Agent, items: &[Item]) -> Option<PathBuf> {
        let any = agent.kind == AgentKind::Local && items.iter().any(|i| !i.pictures.is_empty());
        self.eyes().filter(|_| any && could_see(agent))
    }

    pub async fn set_up_eyes(&self) -> Result<(), String> {
        let _one = self.setting_up_eyes.lock().await;
        if self.eyes().is_some() {
            return Ok(());
        }
        let home = self.eyes_home();
        std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
        let uv = find("uv", self.path().await)
            .ok_or("uv is not installed. In a terminal: brew install uv")?;
        let mut make = Command::new(&uv);
        make.args(["venv", "--clear", "--python", "3.12"]).arg(home.join("env"));
        run(&self.programs, &mut make).await?;
        let mut fill = Command::new(&uv);
        fill.args(["pip", "install", PROGRAMS, "--python"]).arg(home.join("env/bin/python"));
        run(&self.programs, &mut fill).await?;
        std::fs::write(home.join("programs"), PROGRAMS).map_err(|e| e.to_string())
    }
}

/// Its model came with what looks at pictures.
pub fn could_see(agent: &Agent) -> bool {
    agent.kind == AgentKind::Local && agent.model.as_deref().is_some_and(model::sees)
}
