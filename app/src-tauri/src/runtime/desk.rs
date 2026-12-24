//! What the pages beside the chats need: settings, commands, usage, search, and planned work.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::{Event, Runtime, end, lock};
use crate::commands::{self, Command};
use serde::{Deserialize, Serialize};

use crate::config::{AgentKind, Config, real, settled};
use crate::schedule::{self, Plan};
use crate::store::{Chat, Did, Found, Overview};
use crate::types::{Action, Item, ToolStatus};

/// Who may see a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    All,
    /// Agents on this machine, without internet.
    Local,
    None,
}

#[derive(Debug, Serialize)]
pub struct Folder {
    pub path: String,
    pub access: Access,
    /// The folder above that decides it.
    pub by: Option<String>,
}

impl Runtime {
    pub fn commands(&self) -> Result<Vec<Command>, String> {
        Ok(lock(&self.store).setting("commands")?.unwrap_or_else(commands::default))
    }

    pub fn set_commands(&self, commands: Vec<Command>) -> Result<Vec<Command>, String> {
        let commands = commands::checked(commands)?;
        lock(&self.store).set_setting("commands", &commands)?;
        Ok(commands)
    }

    pub fn overview(&self, days: u32) -> Result<Overview, String> {
        let overview = lock(&self.store).overview(days)?;
        Ok(Overview { local: self.models.loaded(), problems: self.plan_problems(), ..overview })
    }

    pub fn search(&self, words: &str) -> Result<Vec<Found>, String> {
        let words = words.trim();
        if words.chars().count() < 2 {
            return Ok(vec![]);
        }
        lock(&self.store).search(words)
    }

    /// Takes the new settings into use, and writes them to config.json.
    pub fn set_config(&self, config: Config) -> Result<Arc<Config>, String> {
        let old = self.config();
        let config = config.checked(&old)?;
        let rules = self.rules()?;
        let plans = self.plans()?;
        let used = |id: &String| {
            rules.iter().any(|r| r.agents.contains(id) || r.check.as_ref() == Some(id))
                || plans.iter().any(|p| p.agent == *id)
        };
        let removed = old.agents.iter().find(|a| config.agent(&a.id).is_none() && used(&a.id));
        if let Some(agent) = removed {
            return Err(format!(
                "{} is still named in \"Who does what\" or \"Schedule\"; change that first",
                agent.name
            ));
        }
        // held throughout, so none starts with the old settings in the meantime
        let mut live = lock(&self.live);
        let store = lock(&self.store);
        let mut outdated = vec![];
        for chat in store.chats()? {
            let (before, after) = (old.agent(&chat.agent), config.agent(&chat.agent));
            let local = before.is_some_and(|a| a.kind == AgentKind::Local);
            let same = before == after
                // what each may not read is part of its lock
                && config.blocked == old.blocked
                && (local || config.conduit == old.conduit)
                && (!local || config.local_ports == old.local_ports);
            if !same {
                if self.busy(&live, &chat.id) {
                    return Err("an agent this changes is still working; stop it first".into());
                }
                outdated.push(chat.id);
            }
        }
        config.save(&self.data)?;
        for live in outdated.iter().filter_map(|id| live.remove(id)) {
            end(live.pid);
        }
        // its marks were earned with another model
        for agent in &old.agents {
            let model = |c: &Config| c.agent(&agent.id).map(|a| (a.model.clone(), a.thinking));
            if model(&config) != model(&old) {
                store.forget_attempts("agent", &agent.id)?;
            }
        }
        let config = Arc::new(config);
        *lock(&self.config) = config.clone();
        self.set_places(old.limits.helpers_at_once, config.limits.helpers_at_once);
        Ok(config)
    }

    /// Fewer: a place is taken away as soon as no helper sits in it.
    fn set_places(&self, old: usize, new: usize) {
        self.places.add_permits(new.saturating_sub(old));
        let fewer = u32::try_from(old.saturating_sub(new)).unwrap_or(0);
        if fewer > 0 {
            let places = self.places.clone();
            tokio::spawn(async move {
                for _ in 0..fewer {
                    if let Ok(place) = places.acquire().await {
                        place.forget();
                    }
                }
            });
        }
    }

    /// Who may see a folder, and the folder above that decides it, if it is not this one.
    pub fn access(&self, project: &str) -> Result<(Access, Option<String>), String> {
        let folder = settled(project);
        let config = self.config();
        let (access, by) = if let Some(by) = config.closed_by(&folder) {
            (Access::None, Some(settled(by).display().to_string()))
        } else {
            match lock(&self.store).offline(&folder.display().to_string())? {
                Some(by) => (Access::Local, Some(by)),
                None => (Access::All, None),
            }
        };
        Ok((access, by.filter(|by| Path::new(by) != folder)))
    }

    /// Every folder with a rule or a chat.
    pub fn folders(&self) -> Result<Vec<Folder>, String> {
        let mut paths: BTreeSet<String> =
            self.config().closed().map(|c| c.display().to_string()).collect();
        {
            let store = lock(&self.store);
            paths.extend(store.offline_folders()?);
            let projects = store.chats()?.into_iter().map(|c| c.project);
            paths.extend(projects.filter(|p| !self.is_exam(p)));
        }
        let folder = |path: String| {
            let (access, by) = self.access(&path)?;
            Ok(Folder { path, access, by })
        };
        paths.into_iter().map(folder).collect()
    }

    pub fn set_folder(&self, path: &str, access: Access) -> Result<(), String> {
        let folder = settled(path);
        let name = folder.display().to_string();
        let old = self.config();
        let mut config = Config::clone(&old);
        config.blocked.retain(|b| settled(b) != folder);
        if access == Access::None {
            real(path)?;
            config.blocked.push(name.clone());
        } else if let Some(above) = config.closed_by(&folder) {
            return Err(format!("it lies in {above}, which is closed; change that one"));
        }
        // before it is opened, so no other agent slips in between
        if access == Access::Local {
            lock(&self.store).set_offline(&name, true)?;
        }
        if config.blocked != old.blocked {
            self.set_config(config)?;
        }
        if access != Access::None && folder.is_dir() {
            self.set_offline(&name, access == Access::Local)?;
        }
        let who = match access {
            Access::All => "all agents",
            Access::Local => "agents on this Mac only",
            Access::None => "nobody",
        };
        self.log("You", "", &name, &format!("opened the folder to {who}"), "")
    }

    /// What an agent changed or ran, once it is over. Reading is not written down.
    pub(super) fn log_step(&self, chat: &str, item: &Item) -> Result<(), String> {
        let Some(tool) = &item.tool else { return Ok(()) };
        let what = match tool.action {
            Action::Edit => "changed",
            Action::Run => "ran",
            _ => return Ok(()),
        };
        let place = if lock(&self.copies).contains_key(chat) { "in its own copy, " } else { "" };
        let result = match tool.status {
            ToolStatus::Done => "done",
            ToolStatus::Failed => "failed",
            ToolStatus::Denied => "not allowed",
            _ => return Ok(()),
        };
        let store = lock(&self.store);
        let chat = store.chat(chat)?;
        if self.is_exam(&chat.project) {
            return Ok(());
        }
        let config = self.config();
        let who = config.agent(&chat.agent).map_or(&chat.agent, |a| &a.name);
        let top = chat.parent.as_ref().unwrap_or(&chat.id);
        store.log(
            who,
            top,
            &chat.project,
            &format!("{place}{what} {}", tool.target),
            result,
            super::now(),
        )?;
        drop(store);
        self.tell("", Event::Logged);
        Ok(())
    }

    /// Written down before it is done: what cannot be written down is not done.
    pub fn log(
        &self,
        who: &str,
        chat: &str,
        folder: &str,
        what: &str,
        result: &str,
    ) -> Result<(), String> {
        lock(&self.store).log(who, chat, folder, what, result, super::now())?;
        self.tell("", Event::Logged);
        Ok(())
    }

    pub fn activity(&self, words: &str) -> Result<Vec<Did>, String> {
        lock(&self.store).activity(words.trim())
    }

    /// The user's answer at the Mac.
    pub fn decide_here(
        &self,
        id: &str,
        approval: &str,
        allow: bool,
        remember: bool,
    ) -> Result<(), String> {
        let (chat, what) = self.asked(id, approval)?;
        let said = match (allow, remember) {
            (true, true) => "allowed for this chat",
            (true, false) => "allowed",
            _ => "did not allow",
        };
        self.log("You", id, &chat.project, &format!("{said}: {what}"), "")?;
        self.decide(id, approval, allow, remember);
        Ok(())
    }

    /// What waits under this name, in the words of the log.
    pub(super) fn asked(&self, id: &str, approval: &str) -> Result<(Chat, String), String> {
        let (chat, items, _) = self.open(id)?;
        let waiting =
            |i: &&Item| i.tool.as_ref().is_some_and(|t| t.approval.as_deref() == Some(approval));
        let tool = items.iter().rfind(waiting).and_then(|i| i.tool.as_ref());
        let tool = tool.ok_or("this was answered already")?;
        let what = if tool.action == Action::Edit { "change" } else { "run" };
        Ok((chat, format!("{what} {}", tool.target)))
    }

    pub fn plans(&self) -> Result<Vec<Plan>, String> {
        Ok(lock(&self.store).setting("plans")?.unwrap_or_default())
    }

    pub fn set_plans(&self, plans: Vec<Plan>) -> Result<Vec<Plan>, String> {
        let config = self.config();
        let _one = lock(&self.planning);
        let old = self.plans()?;
        let store = lock(&self.store);
        let plans = schedule::checked(plans, &old, &config, &store.now()?)?;
        store.set_setting("plans", &plans)?;
        Ok(plans)
    }

    /// Looks at the clock for as long as Slave runs.
    pub async fn keep_time(runtime: Weak<Self>) {
        while let Some(runtime) = runtime.upgrade() {
            if let Err(e) = runtime.begin_due() {
                eprintln!("planned work: {e}");
            }
            if let Err(e) = runtime.tell_phones() {
                eprintln!("phones not told: {e}");
            }
            drop(runtime);
            tokio::time::sleep(Duration::from_secs(20)).await;
        }
    }

    /// Begins what is due, each in a chat of its own. What it wants to change waits for the user.
    pub fn begin_due(self: &Arc<Self>) -> Result<(), String> {
        let _one = lock(&self.planning);
        let now = lock(&self.store).now()?;
        let mut plans = self.plans()?;
        let due: Vec<usize> = (0..plans.len()).filter(|n| plans[*n].due(&now)).collect();
        if due.is_empty() {
            return Ok(());
        }
        // written down first: one that breaks must not run again and again
        for n in &due {
            plans[*n].last.clone_from(&now.day);
            plans[*n].error.clear();
        }
        lock(&self.store).set_setting("plans", &plans)?;
        for n in &due {
            let plan = &mut plans[*n];
            let begun = self.create(&plan.project, &plan.agent).and_then(|chat| {
                let title = format!("{} · {}", plan.name, now.day);
                lock(&self.store).touch(&chat.id, &title, super::now())?;
                self.send(&chat.id, &plan.text)
            });
            plan.error = begun.err().unwrap_or_default();
        }
        lock(&self.store).set_setting("plans", &plans)?;
        self.tell("", Event::Planned);
        Ok(())
    }
}
