//! Agents do the exercises: each one in a fresh copy of its files. Nobody sits there to approve, so
//! what an agent runs is off the network and can write in that copy only; anything else is refused.
//! The check runs in such a lock too: it runs what the agent wrote.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

use super::{Ask, Event, Programs, Runtime, end, lock, now};
use crate::config::AgentKind;
use crate::exercises::{self, Check, Exercise};
use crate::lock as offline_lock;
use crate::store::Chat;
use crate::types::{ItemKind, Spent, Usage};

const TIME: Duration = Duration::from_secs(600);
const CHECK_TIME: Duration = Duration::from_secs(60);
const MOST_FILES: usize = 5_000;
const MOST_BYTES: u64 = 100 << 20;

const RULES: &str = "Work alone, without asking back: nobody answers. You can read and change the \
files of this folder and run commands in it, without network and without writing anywhere else. \
Tests you do not see run afterwards.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Passed,
    Failed,
    /// It could not be tried, or broke off: says nothing about how good the agent is.
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub exercise: String,
    pub agent: String,
    pub model: Option<String>,
    pub at: i64,
    pub mark: Mark,
    /// The agent's last message.
    pub answer: String,
    /// What the check said, or why there was none.
    pub detail: String,
    pub ms: u64,
    pub spent: Spent,
}

pub(super) struct Exam {
    pub stop: AtomicBool,
    pub done: AtomicUsize,
    pub total: usize,
}

#[derive(Serialize)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

fn tail(text: &str, most: usize) -> String {
    let skip = text.chars().count().saturating_sub(most);
    text.chars().skip(skip).collect()
}

impl Runtime {
    /// The folder of the copies: a chat in it belongs to an exam.
    pub(super) fn exams(&self) -> PathBuf {
        self.data.join("exams")
    }

    pub(super) fn is_exam(&self, project: &str) -> bool {
        Path::new(project).starts_with(self.exams())
    }

    pub fn exercises(&self) -> Result<Vec<Exercise>, String> {
        Ok(lock(&self.store).setting("exercises")?.unwrap_or_else(exercises::default))
    }

    pub fn set_exercises(&self, exercises: Vec<Exercise>) -> Result<Vec<Exercise>, String> {
        let exercises = exercises::checked(exercises)?;
        let old = self.exercises()?;
        let store = lock(&self.store);
        store.set_setting("exercises", &exercises)?;
        // marks of an exercise that is another one now
        for gone in old.iter().filter(|e| !exercises.contains(e)) {
            store.forget_attempts("exercise", &gone.id)?;
        }
        Ok(exercises)
    }

    pub fn attempts(&self) -> Result<Vec<Attempt>, String> {
        lock(&self.store).attempts()
    }

    pub fn exam(&self) -> Option<Progress> {
        let exam = lock(&self.exam).clone()?;
        Some(Progress { done: exam.done.load(Ordering::Relaxed), total: exam.total })
    }

    pub async fn start_exam(
        self: &Arc<Self>,
        exercises: &[String],
        agents: &[String],
    ) -> Result<(), String> {
        let mut chosen = self.exercises()?;
        chosen.retain(|e| exercises.contains(&e.id));
        let there = self.agents().await;
        let mut takers = vec![];
        for id in agents {
            let agent = there.iter().find(|(a, _)| a.id == *id);
            match agent {
                Some((agent, true)) => takers.push(agent.clone()),
                _ => return Err(format!("{id} is not installed")),
            }
        }
        if chosen.is_empty() || takers.is_empty() {
            return Err("pick at least one test and one agent".into());
        }
        let exam = Arc::new(Exam {
            stop: AtomicBool::new(false),
            done: AtomicUsize::new(0),
            total: chosen.len() * takers.len(),
        });
        {
            let mut current = lock(&self.exam);
            if current.is_some() {
                return Err("the agents are still at their tests".into());
            }
            *current = Some(exam.clone());
        }
        self.tell("", Event::Exam);
        let runtime = self.clone();
        tokio::spawn(async move {
            // agents side by side, each with one exercise at a time
            let mut working = vec![];
            for agent in takers {
                let (runtime, exam, chosen) = (runtime.clone(), exam.clone(), chosen.clone());
                working.push(tokio::spawn(async move {
                    for exercise in &chosen {
                        if exam.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let attempt =
                            runtime.sit(&exam, exercise, &agent.id, agent.kind, None).await;
                        if exam.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let kept = lock(&runtime.store).add_attempt(&attempt);
                        if let Err(e) = kept {
                            let what = format!("the result of \"{}\" was not kept", exercise.name);
                            let _ = runtime.log(&agent.name, "", "", &what, &e);
                        }
                        exam.done.fetch_add(1, Ordering::Relaxed);
                        runtime.tell("", Event::Exam);
                    }
                }));
            }
            for work in working {
                let _ = work.await;
            }
            *lock(&runtime.exam) = None;
            runtime.tell("", Event::Exam);
        });
        Ok(())
    }

    pub fn stop_exam(&self) {
        if let Some(exam) = &*lock(&self.exam) {
            exam.stop.store(true, Ordering::Relaxed);
        }
        self.clear_exams(false);
    }

    /// Ends what is left of exams; `files` too when none can be running.
    pub(super) fn clear_exams(&self, files: bool) {
        let chats = lock(&self.store).chats().unwrap_or_default();
        for chat in chats.iter().filter(|c| self.is_exam(&c.project)) {
            let _ = self.clear_chat(&chat.id);
        }
        if files {
            let _ = std::fs::remove_dir_all(self.exams());
        }
    }

    /// `role`: in place of the agent's own.
    pub(super) async fn sit(
        self: &Arc<Self>,
        exam: &Exam,
        exercise: &Exercise,
        agent: &str,
        kind: AgentKind,
        role: Option<&str>,
    ) -> Attempt {
        let mut attempt = Attempt {
            exercise: exercise.id.clone(),
            agent: agent.into(),
            model: None,
            at: now(),
            mark: Mark::Error,
            answer: String::new(),
            detail: String::new(),
            ms: 0,
            spent: Spent::default(),
        };
        let folder = self.exams().join(uuid::Uuid::new_v4().to_string());
        let done = self.try_it(exam, exercise, kind, role, &folder, &mut attempt).await;
        match done {
            Ok(passed) => attempt.mark = if passed { Mark::Passed } else { Mark::Failed },
            Err(e) => attempt.detail = e,
        }
        let _ = tokio::fs::remove_dir_all(&folder).await;
        attempt
    }

    async fn try_it(
        self: &Arc<Self>,
        exam: &Exam,
        exercise: &Exercise,
        kind: AgentKind,
        role: Option<&str>,
        folder: &Path,
        attempt: &mut Attempt,
    ) -> Result<bool, String> {
        let hidden = self.lay_out(exercise, kind, folder).await?;
        let _place = self.places.acquire().await.map_err(|e| e.to_string())?;
        let chat = Chat {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            project: folder.display().to_string(),
            agent: attempt.agent.clone(),
            updated_at: now(),
            usage: Usage::default(),
            spent: Spent::default(),
            parent: None,
            team: vec![],
        };
        lock(&self.store).add_chat(&chat)?;
        if let Some(role) = role {
            lock(&self.roles).insert(chat.id.clone(), role.into());
        }
        let (sender, ended) = oneshot::channel();
        lock(&self.ends).insert(chat.id.clone(), sender);
        let told = format!("{RULES}\n\n{}", exercise.task);
        let ask = Ask {
            shown: Some(&exercise.name),
            told: &told,
            pictures: &[],
            files: &[],
            look: !exercise.changes(),
            talk: None,
            again: None,
        };
        let begun = Instant::now();
        let ended = match self.begin(&chat.id, &ask) {
            // stopped before there was a chat to end
            Ok(()) if exam.stop.load(Ordering::Relaxed) => Err("stopped".into()),
            Ok(()) => match tokio::time::timeout(TIME, ended).await {
                Ok(Ok(())) => Ok(true),
                Ok(Err(_)) => Err("stopped".into()),
                Err(_) => Ok(false),
            },
            Err(e) => Err(e),
        };
        attempt.ms = u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX);
        let items = lock(&self.store).items(&chat.id).unwrap_or_default();
        if let Ok(chat) = lock(&self.store).chat(&chat.id) {
            attempt.spent = chat.spent;
            attempt.model = chat.usage.model;
        }
        if let Some(live) = lock(&self.live).remove(&chat.id) {
            end(live.pid);
        }
        let _ = self.clear_chat(&chat.id);
        lock(&self.roles).remove(&chat.id);

        let last = |kind| items.iter().rfind(|i| i.kind == kind).map(|i| i.text.clone());
        let answer = last(ItemKind::Text).unwrap_or_default();
        attempt.answer = tail(&answer, 4_000);
        if !ended? {
            attempt.detail = format!("not done after {} minutes", TIME.as_secs() / 60);
            return Ok(false);
        }
        if let Some(error) = last(ItemKind::Error) {
            return Err(error);
        }
        match &exercise.check {
            Check::Answer { pattern } => {
                let pattern = regex::Regex::new(pattern).map_err(|e| e.to_string())?;
                let right = pattern.is_match(answer.trim());
                if !right {
                    attempt.detail = format!("The answer does not match {pattern}");
                }
                Ok(right)
            }
            Check::Command { command } => {
                for (path, body) in &hidden {
                    put(folder, path, body)?;
                }
                let (passed, said) =
                    check(command, folder, self.path().await, &self.programs).await?;
                attempt.detail = tail(said.trim(), 3_000);
                Ok(passed)
            }
        }
    }

    /// Makes the copy, and gives the files that were kept out of it.
    async fn lay_out(
        &self,
        exercise: &Exercise,
        kind: AgentKind,
        folder: &Path,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        if !exercise.folder.is_empty() {
            // the same doors are closed as for a chat there
            let from = self.config().whole(&exercise.folder)?;
            if kind != AgentKind::Local && self.offline(&from.display().to_string())? {
                return Err(format!(
                    "{} is offline: only a local agent may read it",
                    exercise.folder
                ));
            }
            let (at, to) = (exercise.at.clone(), folder.to_owned());
            tokio::task::spawn_blocking(move || copy(&from, &at, &to))
                .await
                .map_err(|e| e.to_string())??;
        }
        for (path, body) in &exercise.files {
            put(folder, path, body.as_bytes())?;
        }
        let mut hidden: Vec<(String, Vec<u8>)> =
            exercise.tests.iter().map(|(path, body)| (path.clone(), body.clone().into())).collect();
        for path in &exercise.hidden {
            let file = folder.join(path);
            hidden.push((path.clone(), std::fs::read(&file).map_err(|e| format!("{path}: {e}"))?));
            std::fs::remove_file(&file).map_err(|e| format!("{path}: {e}"))?;
        }
        Ok(hidden)
    }
}

/// Never through a link: the agent may have put one there that leads out of the copy.
fn put(folder: &Path, path: &str, body: &[u8]) -> Result<(), String> {
    let file = folder.join(path);
    let mut there = folder.to_owned();
    for part in Path::new(path) {
        there.push(part);
        if there.is_symlink() {
            std::fs::remove_file(&there).map_err(|e| format!("{path}: {e}"))?;
        }
    }
    let parent = file.parent().unwrap_or(folder);
    std::fs::create_dir_all(parent)
        .and_then(|()| std::fs::write(&file, body))
        .map_err(|e| format!("{path}: {e}"))
}

/// The files git knows of, or a commit's. Links stay out: an edit through one would leave the copy.
fn copy(from: &Path, at: &str, to: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    if !at.is_empty() {
        let mut archive = Command::new("git")
            .arg("-C")
            .arg(from)
            .args(["archive", "--format=tar", at])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("git: {e}"))?;
        let tar = archive.stdout.take().ok_or("git gave nothing")?;
        let unpacked =
            Command::new("/usr/bin/tar").arg("-xf-").arg("-C").arg(to).stdin(tar).output();
        let archived = archive.wait_with_output().map_err(|e| e.to_string())?;
        if !archived.status.success() {
            return Err(String::from_utf8_lossy(&archived.stderr).trim().into());
        }
        let unpacked = unpacked.map_err(|e| format!("tar: {e}"))?;
        if !unpacked.status.success() {
            return Err(String::from_utf8_lossy(&unpacked.stderr).trim().into());
        }
        for entry in ignore::WalkBuilder::new(to).standard_filters(false).build().flatten() {
            if entry.path_is_symlink() {
                std::fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        return Ok(());
    }
    let (mut files, mut bytes) = (0, 0);
    let own = |entry: &ignore::DirEntry| entry.file_name() != ".git";
    for entry in ignore::WalkBuilder::new(from).hidden(false).filter_entry(own).build().flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        files += 1;
        bytes += entry.metadata().map_or(0, |m| m.len());
        if files > MOST_FILES || bytes > MOST_BYTES {
            return Err(format!("{} is too large: pick a smaller folder", from.display()));
        }
        let path = entry.path().strip_prefix(from).map_err(|e| e.to_string())?;
        let target = to.join(path);
        std::fs::create_dir_all(target.parent().unwrap_or(to))
            .and_then(|()| std::fs::copy(entry.path(), &target))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Whether the command ends well, and what it said.
pub async fn check(
    command: &str,
    folder: &Path,
    path: &std::ffi::OsStr,
    programs: &Programs,
) -> Result<(bool, String), String> {
    let folder = folder.canonicalize().map_err(|e| e.to_string())?;
    let mut child = Command::new(offline_lock::PROGRAM)
        .arg("-p")
        .arg(offline_lock::writing_only(&folder)?)
        .args(["/bin/sh", "-c"])
        .arg(format!("exec 2>&1; {command}"))
        .current_dir(&folder)
        .env("PATH", path)
        .env("TMPDIR", &folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("the check did not start: {e}"))?;
    let held = programs.hold(&child);
    let mut out = child.stdout.take().ok_or("no output")?;
    let mut said = Vec::new();
    let work = async {
        let mut buffer = [0; 8192];
        while let Ok(n @ 1..) = out.read(&mut buffer).await {
            said.extend_from_slice(&buffer[..n]);
            let extra = said.len().saturating_sub(100_000);
            said.drain(..extra);
        }
        child.wait().await
    };
    let status = tokio::time::timeout(CHECK_TIME, work).await;
    // whatever it left behind
    drop(held);
    let said = String::from_utf8_lossy(&said).into_owned();
    match status {
        Ok(status) => Ok((status.is_ok_and(|s| s.success()), said)),
        Err(_) => {
            Ok((false, format!("{said}\nThe check took over {} seconds.", CHECK_TIME.as_secs())))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_is_not_written_through_a_link_the_agent_left() {
        let dir = tempfile::tempdir().unwrap();
        let (copy, outside) = (dir.path().join("copy"), dir.path().join("outside"));
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("a.js"), "the user's").unwrap();
        std::os::unix::fs::symlink(&outside, copy.join("tests")).unwrap();
        std::os::unix::fs::symlink(outside.join("a.js"), copy.join("b.js")).unwrap();

        put(&copy, "tests/a.js", b"test").unwrap();
        put(&copy, "b.js", b"test").unwrap();

        assert_eq!(std::fs::read_to_string(outside.join("a.js")).unwrap(), "the user's");
        assert_eq!(std::fs::read_to_string(copy.join("tests/a.js")).unwrap(), "test");
        assert_eq!(std::fs::read_to_string(copy.join("b.js")).unwrap(), "test");
    }
}
