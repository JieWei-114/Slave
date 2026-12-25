//! What the local agent can do. Looking inside the project is free; every change and every command
//! asks first.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use crate::agent::tail;
use crate::diff;
use crate::types::{Action, Tool, ToolStatus};

const MAX_FILE: u64 = 2 * 1024 * 1024;
const MAX_LINES: usize = 400;
/// What the model is given of any result.
const MAX_TOLD: usize = 16_000;
const COMMAND_TIME: Duration = Duration::from_secs(600);

pub fn definitions(web: bool, notes: bool) -> Value {
    let tool = |name: &str, what: &str, fields: Value, required: &[&str]| {
        json!({ "type": "function", "function": { "name": name, "description": what,
            "parameters": { "type": "object", "properties": fields, "required": required } } })
    };
    let text = |what: &str| json!({ "type": "string", "description": what });
    let path = text("Path, relative to the project");
    let mut all = json!([
        tool(
            "list_files",
            "List the project's files (ignored ones left out).",
            json!({ "path": text("Folder to list, the whole project if left out"),
                    "contains": text("Only paths that contain this text") }),
            &[]
        ),
        tool(
            "search",
            "Find a regular expression in the project's files.",
            json!({ "pattern": text("Regular expression"), "path": text("Folder or file to search in") }),
            &["pattern"]
        ),
        tool(
            "read_file",
            "Read a text file, 400 lines at a time.",
            json!({ "path": path, "from_line": { "type": "integer", "description": "First line, from 1" } }),
            &["path"]
        ),
        tool(
            "edit_file",
            "Replace a piece of a file. `old` must be exactly what the file has, and occur once.",
            json!({ "path": path, "old": text("The text to replace"), "new": text("The text in its place") }),
            &["path", "old", "new"]
        ),
        tool(
            "write_file",
            "Create a file, or replace a whole one.",
            json!({ "path": path, "content": text("The whole content") }),
            &["path", "content"]
        ),
        tool(
            "run",
            "Run a shell command in the project folder: tests, builds, git.",
            json!({ "command": text("The command") }),
            &["command"]
        ),
    ]);
    if let (true, Some(all)) = (notes, all.as_array_mut()) {
        all.push(tool(
            "note_list",
            "Find what the user wrote down in Conduit: knowledge, lessons, decisions, open questions. Gives numbers and titles; read one with get.",
            json!({ "q": text("One or two key words; try others when nothing comes") }),
            &["q"],
        ));
        all.push(tool(
            "get",
            "Read a note or a task of the user by its number.",
            json!({ "id": text("As N12 or T34") }),
            &["id"],
        ));
    }
    if let (true, Some(all)) = (web, all.as_array_mut()) {
        let list = |what: &str| json!({ "type": "array", "items": { "type": "string" }, "description": what });
        all.push(tool(
            "web_search",
            "Search the web, in several places at once. Gives titles, addresses and a line about each; that line is no evidence, open the page.",
            json!({ "queries": list("1 to 4 searches of a few key words each, put differently"),
                    "places": list("Any of: web, news, wikipedia, papers, code, questions, talk. Left out: web and wikipedia"),
                    "recent": text("Only what is new: day, week, month or year") }),
            &["queries"],
        ));
        all.push(tool(
            "web_read",
            "Read a page or a PDF that a search or another page named: the parts that bear on `q`.",
            json!({ "url": text("Its address"), "q": text("What you want to know from it") }),
            &["url", "q"],
        ));
    }
    all
}

struct Place {
    real: PathBuf,
    /// As shown: relative to the project when it is inside.
    shown: String,
    inside: bool,
}

pub enum Plan {
    List { place: Placed, contains: String },
    Search { place: Placed, pattern: String },
    Read { place: Placed, from: usize },
    Edit { place: Placed, old: String, new: String },
    Write { place: Placed, content: String },
    Run { command: String },
}

pub struct Placed(Place);

pub struct Done {
    pub ok: bool,
    /// For the model.
    pub told: String,
    /// For the user, when there is more to see than the step itself.
    pub shown: Option<String>,
}

fn ok(told: String) -> Done {
    Done { ok: true, told, shown: None }
}

fn failed(why: impl std::fmt::Display) -> Done {
    Done { ok: false, told: format!("Error: {why}"), shown: Some(why.to_string()) }
}

/// Where a path really leads, links followed, also for a file that is not there yet.
fn place(project: &Path, path: &str) -> Result<Placed, String> {
    let whole = project.join(path);
    let mut missing = Vec::new();
    let mut there = whole.as_path();
    let real = loop {
        match there.canonicalize() {
            Ok(real) => break real,
            // a link that leads nowhere: writing would create what it points to
            Err(_) if there.is_symlink() => return Err(format!("{path} is a broken link")),
            Err(e) => {
                missing.push(there.file_name().ok_or_else(|| format!("{path}: {e}"))?);
                there = there.parent().ok_or_else(|| format!("{path}: {e}"))?;
            }
        }
    };
    let real = missing.iter().rev().fold(real, |real, name| real.join(name));
    let inside = real.starts_with(project);
    let shown = real.strip_prefix(project).unwrap_or(&real).display().to_string();
    let shown = if shown.is_empty() { ".".into() } else { shown };
    Ok(Placed(Place { real, shown, inside }))
}

/// What a call would do. Nothing is done yet; an error is for the model to correct.
pub fn plan(project: &Path, name: &str, args: &Value) -> Result<Plan, String> {
    let optional = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
    let needed = |key: &str| {
        args[key].as_str().map(str::to_owned).ok_or_else(|| format!("`{key}` is missing"))
    };
    Ok(match name {
        "list_files" => {
            Plan::List { place: place(project, &optional("path"))?, contains: optional("contains") }
        }
        "search" => {
            Plan::Search { place: place(project, &optional("path"))?, pattern: needed("pattern")? }
        }
        "read_file" => {
            let from = args["from_line"].as_u64().unwrap_or(1).max(1);
            let from = usize::try_from(from).unwrap_or(usize::MAX);
            Plan::Read { place: place(project, &needed("path")?)?, from }
        }
        "edit_file" => {
            let plan = Plan::Edit {
                place: place(project, &needed("path")?)?,
                old: needed("old")?,
                new: needed("new")?,
            };
            // found out before the user is asked about an edit that cannot be made
            plan.edited()?;
            plan
        }
        "write_file" => {
            Plan::Write { place: place(project, &needed("path")?)?, content: needed("content")? }
        }
        "run" => Plan::Run { command: needed("command")? },
        _ => return Err(format!("there is no tool `{name}`")),
    })
}

impl Plan {
    pub fn asks(&self) -> bool {
        match self {
            Self::List { place, .. } | Self::Search { place, .. } | Self::Read { place, .. } => {
                !place.0.inside
            }
            Self::Edit { .. } | Self::Write { .. } | Self::Run { .. } => true,
        }
    }

    pub fn shown(&self) -> Tool {
        let (action, target, diff) = match self {
            Self::List { place, contains } => {
                (Action::Read, format!("{} {contains}", place.0.shown).trim().to_owned(), None)
            }
            Self::Search { place, pattern } => {
                (Action::Read, format!("{pattern} in {}", place.0.shown), None)
            }
            Self::Read { place, .. } => (Action::Read, place.0.shown.clone(), None),
            Self::Edit { place, old, new } => {
                let diff = diff::edit(&place.0.real, old, new, false);
                (Action::Edit, place.0.shown.clone(), Some(diff))
            }
            Self::Write { place, content } => {
                (Action::Edit, place.0.shown.clone(), Some(diff::write(&place.0.real, content)))
            }
            Self::Run { command } => (Action::Run, command.clone(), None),
        };
        Tool { action, target, diff, output: None, status: ToolStatus::Running, approval: None }
    }

    /// The file's content after an edit.
    fn edited(&self) -> Result<String, String> {
        let Self::Edit { place, old, new } = self else { return Err("not an edit".into()) };
        let text = read(&place.0.real)?;
        if old.is_empty() {
            return Err("`old` is empty; use write_file for a new file".into());
        }
        match text.matches(old.as_str()).count() {
            1 => Ok(text.replacen(old.as_str(), new, 1)),
            0 => {
                Err(format!("`old` is not in {}: read the file and copy it exactly", place.0.shown))
            }
            n => Err(format!("`old` occurs {n} times in {}: include more lines", place.0.shown)),
        }
    }

    pub async fn run(self, project: &Path) -> Done {
        if let Self::Run { command } = &self {
            return command_done(command, project).await;
        }
        let project = project.to_owned();
        tokio::task::spawn_blocking(move || self.run_file(&project)).await.unwrap_or_else(failed)
    }

    fn run_file(&self, project: &Path) -> Done {
        match self {
            Self::List { place, contains } => list(project, &place.0.real, contains),
            Self::Search { place, pattern } => search(project, &place.0.real, pattern),
            Self::Read { place, from } => match read(&place.0.real) {
                Ok(text) => ok(part(&text, *from)),
                Err(e) => failed(e),
            },
            // worked out again: the file may have changed while the user was deciding
            Self::Edit { place, .. } => match self.edited() {
                Ok(text) => write(&place.0.real, &text),
                Err(e) => failed(e),
            },
            Self::Write { place, content } => write(&place.0.real, content),
            Self::Run { .. } => failed("not a file"),
        }
    }
}

fn read(path: &Path) -> Result<String, String> {
    let file = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !file.is_file() {
        return Err("this is not a file".into());
    }
    if file.len() > MAX_FILE {
        return Err("the file is too large; use search".into());
    }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

fn write(path: &Path, text: &str) -> Done {
    let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
    match folder.and_then(|()| std::fs::write(path, text)) {
        Ok(()) => ok("Done.".into()),
        Err(e) => failed(e),
    }
}

/// The start of a result, on a whole character.
fn head(text: &str) -> &str {
    match text.char_indices().nth(MAX_TOLD) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

fn part(text: &str, from: usize) -> String {
    let total = text.lines().count();
    let lines: Vec<&str> = text.lines().skip(from - 1).take(MAX_LINES).collect();
    let body = lines.join("\n");
    let told = head(&body);
    let last = from - 1 + told.lines().count();
    let more = if last < total { "; read on with from_line" } else { "" };
    format!("(lines {from}-{last} of {total}{more})\n{told}")
}

fn files(folder: &Path) -> impl Iterator<Item = PathBuf> {
    WalkBuilder::new(folder)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .sort_by_file_name(Ord::cmp)
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .map(ignore::DirEntry::into_path)
}

fn near(path: &Path, project: &Path) -> String {
    path.strip_prefix(project).unwrap_or(path).display().to_string()
}

fn capped(mut found: Vec<String>, max: usize) -> Done {
    if found.is_empty() {
        return ok("(nothing found)".into());
    }
    let more = found.len() > max;
    found.truncate(max);
    let text = found.join("\n");
    let told = head(&text);
    let cut = more || told.len() < text.len();
    ok(if cut { format!("{told}\n(there is more; narrow it down)") } else { told.into() })
}

fn list(project: &Path, folder: &Path, contains: &str) -> Done {
    const MAX: usize = 300;
    let found = files(folder).map(|f| near(&f, project)).filter(|f| f.contains(contains));
    capped(found.take(MAX + 1).collect(), MAX)
}

fn search(project: &Path, folder: &Path, pattern: &str) -> Done {
    const MAX: usize = 100;
    let regex = match RegexBuilder::new(pattern).size_limit(1 << 20).build() {
        Ok(regex) => regex,
        Err(e) => return failed(e),
    };
    let mut found = Vec::new();
    for file in files(folder) {
        let Ok(text) = read(&file) else { continue };
        for (n, line) in text.lines().enumerate().filter(|(_, line)| regex.is_match(line)) {
            let line: String = line.trim().chars().take(200).collect();
            found.push(format!("{}:{}: {line}", near(&file, project), n + 1));
        }
        if found.len() > MAX {
            break;
        }
    }
    capped(found, MAX)
}

async fn command_done(command: &str, project: &Path) -> Done {
    let child = tokio::process::Command::new("/bin/zsh")
        .args(["-c", &format!("exec 2>&1\n{command}")])
        .current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => return failed(e),
    };
    let Some(mut stdout) = child.stdout.take() else { return failed("no output") };
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    let mut status = None;
    let mut deadline = tokio::time::Instant::now() + COMMAND_TIME;
    loop {
        tokio::select! {
            read = stdout.read(&mut buffer) => match read {
                Ok(n @ 1..) => {
                    output.extend_from_slice(&buffer[..n]);
                    // only the end is used; a command that never stops printing must not fill memory
                    if output.len() > 1 << 20 {
                        output.drain(..output.len() - (1 << 19));
                    }
                }
                _ => break,
            },
            ended = child.wait(), if status.is_none() => {
                status = Some(ended);
                // something it left in the background may hold the output open
                deadline = tokio::time::Instant::now() + Duration::from_secs(1);
            }
            () = tokio::time::sleep_until(deadline) => break,
        }
    }
    if status.is_none() {
        let wait = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
        status = wait.ok();
    }
    let output = tail(String::from_utf8_lossy(&output).trim());
    let (good, code) = match status {
        Some(Ok(status)) => (status.success(), status.to_string()),
        Some(Err(e)) => (false, e.to_string()),
        None => {
            end_command();
            (false, format!("stopped after {} minutes", COMMAND_TIME.as_secs() / 60))
        }
    };
    let chars = output.chars().count();
    let told: String = output.chars().skip(chars.saturating_sub(MAX_TOLD)).collect();
    Done {
        ok: good,
        told: format!("({code})\n{told}"),
        shown: Some(output).filter(|o| !o.is_empty()),
    }
}

/// Ends what a command started: it runs in this process's own group, and this process does not
/// heed the signal.
pub fn end_command() {
    // SAFETY: kill takes no pointer; 0 is the caller's own process group
    unsafe { libc::kill(0, libc::SIGTERM) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().canonicalize().unwrap().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a.txt"), "one\ntwo\ntwo\n").unwrap();
        std::fs::write(dir.path().join("secret"), "s").unwrap();
        (dir, project)
    }

    #[test]
    fn looking_is_free_only_inside_the_project_links_followed() {
        let (dir, project) = project();
        std::os::unix::fs::symlink(dir.path(), project.join("out")).unwrap();
        let asks = |name: &str, args: Value| plan(&project, name, &args).unwrap().asks();

        assert!(!asks("read_file", json!({"path": "a.txt"})));
        assert!(!asks("list_files", json!({})));
        for path in ["../secret", "/etc/hosts", "out/secret", "nothing/../../secret"] {
            let plan = plan(&project, "read_file", &json!({ "path": path }));
            assert!(plan.map_or(true, |p| p.asks()), "{path}");
        }
        assert!(asks("search", json!({"path": "out", "pattern": "s"})));
        assert!(asks("write_file", json!({"path": "a.txt", "content": ""})));
        assert!(asks("run", json!({"command": "ls"})));
    }

    #[test]
    fn an_edit_that_is_not_clear_is_refused_before_the_user_is_asked() {
        let (_dir, project) = project();
        let edit = |old: &str| {
            plan(&project, "edit_file", &json!({"path": "a.txt", "old": old, "new": "x"}))
        };

        assert!(edit("one").is_ok());
        assert!(edit("two").is_err_and(|e| e.contains("2 times")));
        assert!(edit("three").is_err());
        assert!(edit("").is_err());
    }

    #[tokio::test]
    async fn a_command_left_in_the_background_does_not_hold_the_agent() {
        let (_dir, project) = project();
        let started = std::time::Instant::now();

        let done = command_done("sleep 8 & echo ready; exit 3", &project).await;

        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            !done.ok && done.told.contains("ready") && done.told.contains('3'),
            "{}",
            done.told
        );
    }
}
