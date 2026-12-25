//! What the pages beside the chats need: settings, commands, usage, search, and planned work.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::{Event, Runtime, end, lock};
use crate::commands::{self, Command};
use serde::{Deserialize, Serialize};

use crate::config::{Config, real, settled};
use crate::schedule::{self, Plan};
use crate::store::{Chat, Did, Found, Overview};
use crate::teams::{self, Team};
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
        let teams = self.teams()?;
        let watches = self.watches()?;
        let used = |id: &String| {
            teams.iter().any(|t| t.has(id))
                || watches.iter().any(|w| w.work.as_ref().is_some_and(|work| work.agent == *id))
                || rules.iter().any(|r| r.agents.contains(id) || r.check.as_ref() == Some(id))
                || plans.iter().any(|p| p.agent == *id)
        };
        let removed = old.agents.iter().find(|a| config.agent(&a.id).is_none() && used(&a.id));
        if let Some(agent) = removed {
            return Err(format!(
                "{} is still named in a team, \"Who does what\", Schedule or Watch; change that first",
                agent.name
            ));
        }
        // held throughout, so none starts with the old settings in the meantime
        let mut live = lock(&self.live);
        let store = lock(&self.store);
        let mut outdated = vec![];
        for chat in store.chats()? {
            let (before, after) = (old.agent(&chat.agent), config.agent(&chat.agent));
            let local = before.is_some_and(|a| a.kind.own());
            let same = before == after
                // what each may not read is part of its lock
                && config.blocked == old.blocked
                && (local || config.conduit == old.conduit)
                && (local || config.tools_in_use() == old.tools_in_use())
                && (!local || config.local_ports == old.local_ports);
            if !same {
                if self.busy(&live, &chat.id) {
                    return Err("an agent this changes is still working; stop it first".into());
                }
                outdated.push(chat.id);
            }
        }
        config.save(&self.data)?;
        // a key is for the address it was given for
        let at = |c: &Config, id: &str| c.agent(id).map(|a| a.address.clone());
        for agent in old.agents.iter().filter(|a| at(&config, &a.id) != at(&old, &a.id)) {
            self.forget_agent_key(&agent.id);
        }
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
        let opened = config.blocked != old.blocked;
        // before it is opened, so no other agent slips in between
        let first = access == Access::Local && (opened || !folder.is_dir());
        let before = lock(&self.store).offline_folders()?.contains(&name);
        if first {
            lock(&self.store).set_offline(&name, true)?;
        }
        if opened && let Err(e) = self.set_config(config) {
            if first && !before {
                lock(&self.store).set_offline(&name, false)?;
            }
            return Err(e);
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

    fn is_extra(&self, target: &str) -> bool {
        let config = self.config();
        config
            .tools
            .iter()
            .any(|t| target.strip_prefix(&t.name).is_some_and(|r| r.starts_with(": ")))
    }

    /// What an agent changed or ran, once it is over. Reading is not written down.
    pub(super) fn log_step(&self, chat: &str, item: &Item) -> Result<(), String> {
        let Some(tool) = &item.tool else { return Ok(()) };
        let what = match tool.action {
            Action::Edit => "changed",
            Action::Run => "ran",
            Action::Send => "sent",
            // a tool the user added; what an agent's own do is seen in what they change
            Action::Other if self.is_extra(&tool.target) => "used",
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
        let what = match tool.action {
            Action::Edit => "change",
            Action::Send => "send",
            _ => "run",
        };
        Ok((chat, format!("{what} {}", tool.target)))
    }

    pub fn teams(&self) -> Result<Vec<Team>, String> {
        Ok(lock(&self.store).setting("teams")?.unwrap_or_default())
    }

    pub fn set_teams(&self, teams: Vec<Team>) -> Result<Vec<Team>, String> {
        let teams = teams::checked(teams, &self.config())?;
        let gone = |id: &str| !id.is_empty() && teams.iter().all(|t| t.id != id);
        let (plans, watches) = (self.plans()?, self.watches()?);
        let plan = plans.iter().find(|p| gone(&p.team)).map(|p| &p.name);
        let watch = watches.iter().find(|w| w.work.as_ref().is_some_and(|work| gone(&work.team)));
        if let Some(name) = plan.or(watch.map(|w| &w.name)) {
            return Err(format!("\"{name}\" is still done by this team; change that first"));
        }
        lock(&self.store).set_setting("teams", &teams)?;
        Ok(teams)
    }

    /// A chat with a saved team.
    pub fn create_with(&self, project: &str, team: &str) -> Result<Chat, String> {
        let team = self.teams()?.into_iter().find(|t| t.id == team);
        let team = team.ok_or("this team is not there any more")?;
        let project = self.config().project(project)?.display().to_string();
        // before there is a chat: all of them may work there
        for agent in &team.members {
            self.agent_for(agent, &project)?;
        }
        let chat = self.create(&project, &team.lead)?;
        self.set_team(&chat.id, &team.members)?;
        lock(&self.store).chat(&chat.id)
    }

    /// Work that comes back during a day goes on in the chat it began in, if that is still there
    /// and still with the same agent: what it saw before it need not read again.
    pub(super) fn chat_of_day(
        &self,
        old: &str,
        title: &str,
        project: &str,
        agent: &str,
        team: &str,
    ) -> Result<String, String> {
        let lead = self.teams()?.into_iter().find(|t| t.id == team).map(|t| t.lead);
        let agent = lead.as_deref().unwrap_or(agent);
        let before = lock(&self.store).chat(old).ok();
        if let Some(chat) = before.filter(|c| c.agent == agent && c.project == project) {
            return Ok(chat.id);
        }
        let chat = if lead.is_some() {
            self.create_with(project, team)?
        } else {
            self.create(project, agent)?
        };
        lock(&self.store).touch(&chat.id, title, super::now())?;
        Ok(chat.id)
    }

    pub fn plans(&self) -> Result<Vec<Plan>, String> {
        Ok(lock(&self.store).setting("plans")?.unwrap_or_default())
    }

    pub fn set_plans(&self, plans: Vec<Plan>) -> Result<Vec<Plan>, String> {
        let config = self.config();
        let _one = lock(&self.planning);
        let old = self.plans()?;
        let teams = self.teams()?;
        let store = lock(&self.store);
        let plans = schedule::checked(plans, &old, &config, &teams, &store.now()?)?;
        store.set_setting("plans", &plans)?;
        Ok(plans)
    }

    /// Looks at the clock for as long as Slave runs.
    pub async fn keep_time(runtime: Weak<Self>) {
        while let Some(runtime) = runtime.upgrade() {
            if let Err(e) = runtime.begin_due() {
                eprintln!("planned work: {e}");
            }
            if let Err(e) = runtime.begin_looks() {
                eprintln!("watches: {e}");
            }
            if let Err(e) = runtime.tell_phones() {
                eprintln!("phones not told: {e}");
            }
            // Conduit may be open by now; planned work does not wait for it
            tokio::spawn(async move { runtime.forget_files().await });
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
            if plans[*n].last != now.day {
                plans[*n].chat.clear();
            }
            plans[*n].last.clone_from(&now.day);
            plans[*n].round = plans[*n].round_at(&now);
            plans[*n].error.clear();
        }
        lock(&self.store).set_setting("plans", &plans)?;
        for n in &due {
            let plan = &mut plans[*n];
            // the time before is still at work: this one is left out
            if lock(&self.live).get(&plan.chat).is_some_and(|l| l.running) {
                continue;
            }
            let title = format!("{} · {}", plan.name, now.day);
            let chat = self.chat_of_day(&plan.chat, &title, &plan.project, &plan.agent, &plan.team);
            let begun = chat.and_then(|chat| {
                plan.chat = chat;
                self.send(&plan.chat, &plan.text)
            });
            plan.error = begun.err().unwrap_or_default();
        }
        lock(&self.store).set_setting("plans", &plans)?;
        self.tell("", Event::Planned);
        Ok(())
    }
}
