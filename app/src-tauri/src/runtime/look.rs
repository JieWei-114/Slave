//! Looks at the watches when they are due, keeps what is new, tells the user, and gives it to an
//! agent.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use super::connect::{whole, without_key};
use super::hands::as_data;
use super::push::News;
use super::{Event, Runtime, lock, now};
use crate::store::Saw;
use crate::watch::{self, Entry, Offer, Read, State, Watch};

const PATIENCE: Duration = Duration::from_secs(20);
const MOST_READ: usize = 10 << 20;
/// Given to an agent at one time, and kept for it until then.
const MOST_GIVEN: usize = 30;
const MOST_WAITING: usize = 500;

type States = HashMap<String, State>;

/// A watch with how it goes.
#[derive(Serialize)]
pub struct Watched {
    watch: Watch,
    looked: i64,
    error: String,
    problem: String,
    last: Option<f64>,
    waiting: usize,
    chat: String,
}

impl Runtime {
    pub fn watches(&self) -> Result<Vec<Watch>, String> {
        Ok(lock(&self.store).setting("watches")?.unwrap_or_default())
    }

    fn states(&self) -> Result<States, String> {
        Ok(lock(&self.store).setting("watch_states")?.unwrap_or_default())
    }

    pub fn watched(&self) -> Result<Vec<Watched>, String> {
        let mut states = self.states()?;
        let one = |watch: Watch| {
            let state = states.remove(&watch.id).filter(|s| s.of == watch.of()).unwrap_or_default();
            Watched {
                looked: state.looked,
                error: state.error,
                problem: state.problem,
                last: state.last,
                waiting: state.waiting.len(),
                chat: state.chat,
                watch,
            }
        };
        Ok(self.watches()?.into_iter().map(one).collect())
    }

    pub fn set_watches(&self, watches: Vec<Watch>) -> Result<(), String> {
        let _one = lock(&self.watching);
        let (old, teams) = (self.watches()?, self.teams()?);
        let connections: Vec<_> = self.connections()?.into_iter().map(|c| c.id).collect();
        let watches = watch::checked(watches, &old, &self.config(), &teams, &connections)?;
        let mut states = self.states()?;
        let store = lock(&self.store);
        for gone in old.iter().filter(|o| watches.iter().all(|w| w.id != o.id)) {
            states.remove(&gone.id);
            store.forget_found(&gone.id)?;
            store.forget_setting(&page_of(&gone.id))?;
        }
        store.set_setting("watch_states", &states)?;
        store.set_setting("watches", &watches)
    }

    pub fn found(&self, watch: &str, words: &str) -> Result<Vec<Saw>, String> {
        lock(&self.store).found(watch, words.trim(), 0, 200)
    }

    /// What can be read at an address, before the user decides.
    pub async fn try_watch(&self, url: &str, connection: &str) -> Result<Vec<Offer>, String> {
        let offers = watch::offers(&self.fetch(url.trim(), connection).await?);
        if offers.is_empty() { Err("there is nothing to read there".into()) } else { Ok(offers) }
    }

    async fn fetch(&self, url: &str, connection: &str) -> Result<String, String> {
        let all = self.connections()?;
        let (url, headers) = match all.iter().find(|c| c.id == connection) {
            Some(to) => (to.address(url)?, self.signed(to)?),
            None if !connection.is_empty() => {
                return Err("its connection is not there any more".into());
            }
            None => (reqwest::Url::parse(url).map_err(|e| e.to_string())?, vec![]),
        };
        // a key goes to its own address only
        let from_outside = !near(&url);
        let policy = if headers.is_empty() {
            reqwest::redirect::Policy::custom(move |next| {
                if next.previous().len() > 5 {
                    next.error("it leads on and on")
                } else if from_outside && near(next.url()) {
                    next.error("it leads into this machine or network")
                } else {
                    next.follow()
                }
            })
        } else {
            reqwest::redirect::Policy::none()
        };
        let http = reqwest::Client::builder().redirect(policy).timeout(PATIENCE);
        let http = http.user_agent("Slave").build().map_err(|e| e.to_string())?;
        let mut request = http.get(url);
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        let answer = request.send().await.map_err(|e| e.without_url().to_string())?;
        let status = answer.status();
        if !status.is_success() {
            return Err(format!("the address answered {status}"));
        }
        Ok(without_key(&whole(answer, MOST_READ).await?, &headers))
    }

    /// Begins what is due; each on its own, so a slow one holds nothing up.
    pub fn begin_looks(self: &Arc<Self>) -> Result<(), String> {
        let states = self.states()?;
        for watch in self.watches()? {
            let state = states.get(&watch.id);
            let gives =
                watch.on && state.is_some_and(|s| !s.waiting.is_empty() && s.of == watch.of());
            if gives && let Err(e) = self.hand_over(&watch) {
                eprintln!("{}: {e}", watch.name);
            }
            if watch.due(state, now()) {
                self.look_soon(watch);
            }
        }
        Ok(())
    }

    pub fn look_now(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let watch = self.watches()?.into_iter().find(|w| w.id == id);
        self.look_soon(watch.ok_or("it is not there any more")?);
        Ok(())
    }

    fn look_soon(self: &Arc<Self>, watch: Watch) {
        if !lock(&self.looking).insert(watch.id.clone()) {
            return;
        }
        let runtime = self.clone();
        tokio::spawn(async move {
            let text = runtime.fetch(&watch.url, &watch.connection).await;
            let read = text.and_then(|text| watch::read(&watch.read, &text));
            if let Err(e) = runtime.take_in(&watch, read) {
                eprintln!("{}: {e}", watch.name);
            }
            lock(&runtime.looking).remove(&watch.id);
            runtime.tell("", Event::Watched);
        });
    }

    /// Keeps what is new of a look, and tells it.
    fn take_in(
        self: &Arc<Self>,
        watch: &Watch,
        read: Result<Vec<Entry>, String>,
    ) -> Result<(), String> {
        let _one = lock(&self.watching);
        // changed or removed while it was being read
        if !self.watches()?.contains(watch) {
            return Ok(());
        }
        let mut states = self.states()?;
        let state = states.entry(watch.id.clone()).or_default();
        if state.of != watch.of() {
            *state = State { of: watch.of(), ..State::default() };
            let store = lock(&self.store);
            store.forget_found(&watch.id)?;
            store.forget_setting(&page_of(&watch.id))?;
        }
        let at = now();
        let told = match read {
            Ok(entries) => {
                let new = self.sort_out(watch, entries, state, at)?;
                (state.failed, state.error) = (0, String::new());
                if watch.work.is_some() {
                    state.waiting.extend(new.iter().map(|(id, _)| id));
                    let extra = state.waiting.len().saturating_sub(MOST_WAITING);
                    state.waiting.drain(..extra);
                }
                (watch.tell && !new.is_empty()).then(|| (watch.name.clone(), in_short(&new)))
            }
            Err(e) => {
                state.failed += 1;
                state.error.clone_from(&e);
                // once: a short failure is nothing, a long one would go unnoticed
                (state.failed == 3).then(|| (format!("{} cannot be read", watch.name), e))
            }
        };
        state.looked = at;
        lock(&self.store).set_setting("watch_states", &states)?;
        if let Some((title, body)) = told {
            self.tell_user(News { title, body, chat: String::new() });
        }
        Ok(())
    }

    /// What of this look the user wants to know, kept with its number.
    fn sort_out(
        &self,
        watch: &Watch,
        entries: Vec<Entry>,
        state: &mut State,
        at: i64,
    ) -> Result<Vec<(i64, Entry)>, String> {
        let store = lock(&self.store);
        let first = !std::mem::replace(&mut state.learned, true);
        let mut new = vec![];
        match watch.read {
            Read::Number { .. } => {
                for mut entry in entries {
                    let Some(number) = entry.number else { continue };
                    let same = state.last == Some(number);
                    let why = watch::crossed(&watch.when, number, state);
                    if let Some(why) = &why {
                        entry.title = format!("{number} ({why})");
                    }
                    entry.key = at.to_string();
                    if !same
                        && let Some(id) = store.add_found(&watch.id, &entry, at)?
                        && why.is_some()
                    {
                        new.push((id, entry));
                    }
                }
            }
            Read::Page => {
                let page = page_of(&watch.id);
                let before = store.setting::<String>(&page)?;
                for entry in entries {
                    if before.as_deref() == Some(entry.body.as_str()) {
                        continue;
                    }
                    store.set_setting(&page, &entry.body)?;
                    let Some(before) = &before else { continue };
                    let mut change = watch::changed(before, &entry);
                    // a page that goes back to what it was has changed all the same
                    change.key = format!("{at} {}", entry.key);
                    if let Some(id) = store.add_found(&watch.id, &change, at)?
                        && watch::holds(&watch.when, &change)
                    {
                        new.push((id, change));
                    }
                }
            }
            Read::List { .. } => {
                // the oldest first: feeds begin with the newest
                for entry in entries.into_iter().rev() {
                    if let Some(id) = store.add_found(&watch.id, &entry, at)?
                        && !first
                        && watch::holds(&watch.when, &entry)
                    {
                        new.push((id, entry));
                    }
                }
            }
        }
        store.trim_found(&watch.id)?;
        Ok(new)
    }

    /// Gives an agent what waits for it, when the user's pause since the last time is over.
    fn hand_over(self: &Arc<Self>, watch: &Watch) -> Result<(), String> {
        let Some(work) = &watch.work else { return Ok(()) };
        let _one = lock(&self.watching);
        let mut states = self.states()?;
        let Some(state) = states.get_mut(&watch.id) else { return Ok(()) };
        let at = now();
        if at - state.worked < i64::from(work.gap) * 60_000 || state.waiting.is_empty() {
            return Ok(());
        }
        let today = lock(&self.store).now()?.day;
        let old = if state.day == today { state.chat.clone() } else { String::new() };
        if lock(&self.live).get(&old).is_some_and(|l| l.running) {
            return Ok(());
        }
        let from = state.waiting.len().saturating_sub(MOST_GIVEN);
        let found = lock(&self.store).found_of(&state.waiting[from..])?;
        let mut text = String::new();
        for saw in &found {
            let entry = &saw.entry;
            let when = lock(&self.store).when(saw.at)?;
            text += &format!("[{when}] {}\n{}\n{}\n\n", entry.title, entry.body, entry.link);
        }
        let left =
            if from > 0 { format!("\n({from} older ones are left out.)") } else { String::new() };
        let told = format!(
            "{}\n\nWhat Slave found for \"{}\":\n{}{left}",
            work.text,
            watch.name,
            as_data(&watch.url, text.trim_end())
        );
        let title = format!("{} · {today}", watch.name);
        // written down first, so that it is not given twice should this break off
        let waiting = std::mem::take(&mut state.waiting);
        state.worked = at;
        lock(&self.store).set_setting("watch_states", &states)?;
        let Some(state) = states.get_mut(&watch.id) else { return Ok(()) };
        let chat = self.chat_of_day(&old, &title, &work.project, &work.agent, &work.team);
        let begun = chat.and_then(|chat| {
            // kept though it may not begin: the next time needs no other
            (state.chat, state.day) = (chat, today);
            self.send(&state.chat, &told)
        });
        let problem = begun.err().unwrap_or_default();
        if !problem.is_empty() {
            state.waiting = waiting;
        }
        let tell = !problem.is_empty() && state.problem != problem;
        state.problem.clone_from(&problem);
        lock(&self.store).set_setting("watch_states", &states)?;
        if tell {
            let title = format!("{}: the agent could not begin", watch.name);
            self.tell_user(News { title, body: problem, chat: String::new() });
        }
        self.tell("", Event::Watched);
        Ok(())
    }
}

/// On this machine or in the user's own network, as far as the address itself tells.
fn near(url: &reqwest::Url) -> bool {
    use std::net::IpAddr;
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    match host.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
        }
        Err(_) => host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local"),
    }
}

/// Where the text of a page is kept, to compare the next one with.
fn page_of(watch: &str) -> String {
    format!("page {watch}")
}

fn in_short(new: &[(i64, Entry)]) -> String {
    let latest = new.last().map(|(_, e)| e.title.clone()).unwrap_or_default();
    if new.len() > 1 { format!("{latest} (and {} more)", new.len() - 1) } else { latest }
}
