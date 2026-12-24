//! A folder's copy for one helper to change alone, and the way back: what it changed is shown to
//! the user, who takes it into the folder or not.
//!
//! The copy is an APFS clone: made at once, takes no space until it is changed, and has what git
//! ignores (installed packages) too. The user's repository is only read: what git writes here goes
//! to an index and an object store of our own.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::types::{Change, Review};

/// The most of a change that is shown.
const MAX_DIFF: usize = 1 << 20;
/// There once a copy has become a change that waits for the user.
const KEPT: &str = "kept";

/// The repository a folder is in, as git sees it.
struct Repo {
    git: PathBuf,
    objects: PathBuf,
    root: PathBuf,
}

pub struct Copy {
    /// Ours: the files, the index and the objects.
    home: PathBuf,
    /// Where the agent works.
    pub project: PathBuf,
    repo: Repo,
    /// The part of the repository that is the project, and what in it is closed.
    paths: Vec<String>,
    base: String,
    kept: bool,
}

fn git() -> Command {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(|n| n.starts_with("GIT_")) {
            git.env_remove(name);
        }
    }
    // no program the repository's settings name may run by our doing
    git.args(["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    git
}

fn said(output: std::io::Result<std::process::Output>) -> Result<String, String> {
    let output = output.map_err(|e| format!("git: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().chars().take(500).collect());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn io<T>(done: std::io::Result<T>) -> Result<T, String> {
    done.map_err(|e| e.to_string())
}

impl Repo {
    fn of(project: &Path) -> Result<Self, String> {
        let ask = ["--show-toplevel", "--absolute-git-dir", "--git-path", "objects"];
        let found = git().arg("-C").arg(project).arg("rev-parse").args(ask).output();
        let found = said(found).map_err(|_| "the folder is not in git")?;
        let mut lines = found.lines();
        let mut next = || lines.next().map(|l| project.join(l)).ok_or("the folder is not in git");
        let (root, git, objects) = (next()?, next()?, next()?);
        Ok(Self { root: io(root.canonicalize())?, git, objects: io(objects.canonicalize())? })
    }

    /// Git on these files, with everything it writes in `home`.
    fn on(&self, files: &Path, home: &Path) -> Command {
        let mut git = git();
        git.arg("--git-dir")
            .arg(&self.git)
            .arg("--work-tree")
            .arg(files)
            .current_dir(files)
            .env("GIT_INDEX_FILE", home.join("index"))
            .env("GIT_OBJECT_DIRECTORY", home.join("objects"))
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.objects);
        git
    }

    /// The files as they are now, committed or not. What git ignores is left out.
    fn tree(&self, files: &Path, home: &Path, paths: &[String]) -> Result<String, String> {
        let index = home.join("index");
        let _ = std::fs::remove_file(&index);
        let own = self.git.join("index");
        if own.exists() {
            io(std::fs::copy(own, &index))?;
        }
        said(self.on(files, home).args(["add", "--all", "--"]).args(paths).output())?;
        let listed =
            said(self.on(files, home).args(["ls-files", "--stage", "--"]).args(paths).output())?;
        if listed.lines().any(|l| l.starts_with("160000 ")) {
            return Err("there is another git repository in the folder".into());
        }
        Ok(said(self.on(files, home).arg("write-tree").output())?.trim().into())
    }
}

/// Git's words for the project in its repository, without the closed folders.
fn paths(repo: &Repo, project: &Path, closed: &[PathBuf]) -> Result<Vec<String>, String> {
    let within = |path: &Path| {
        let path = path.strip_prefix(&repo.root).ok()?.to_str()?;
        Some(path.to_owned())
    };
    let inside = within(project).ok_or("the folder is not in git")?;
    let mut paths = vec![format!(":(top,literal){inside}")];
    for closed in closed.iter().filter(|c| c.starts_with(project)) {
        let closed = within(closed).ok_or("a closed folder has a name git cannot take")?;
        paths.push(format!(":(top,exclude,literal){closed}"));
    }
    Ok(paths)
}

/// From <sys/clonefile.h>: a link is copied as a link.
const CLONE_NOFOLLOW: u32 = 1;

fn clone(from: &Path, to: &Path) -> Result<(), String> {
    let text = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (from, to) = (text(from)?, text(to)?);
    // SAFETY: both are C strings that outlive the call
    match unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), CLONE_NOFOLLOW) } {
        0 => Ok(()),
        _ => Err(format!("the folder could not be copied: {}", std::io::Error::last_os_error())),
    }
}

impl Copy {
    /// `closed` is not in the copy.
    pub fn make(copies: &Path, project: &Path, closed: &[PathBuf]) -> Result<Self, String> {
        let repo = Repo::of(project)?;
        let paths = paths(&repo, project, closed)?;
        let home = copies.join(uuid::Uuid::new_v4().to_string());
        let files = home.join("files");
        let inside = project.strip_prefix(&repo.root).map_err(|e| e.to_string())?;
        let mut copy = Self {
            project: if inside.as_os_str().is_empty() { files.clone() } else { files.join(inside) },
            home,
            repo,
            paths,
            base: String::new(),
            kept: false,
        };
        io(std::fs::create_dir_all(copy.home.join("objects")))?;
        io(std::fs::create_dir_all(copy.project.parent().unwrap_or(&files)))?;
        clone(project, &copy.project)?;
        for closed in closed.iter().filter_map(|c| c.strip_prefix(project).ok()) {
            let closed = copy.project.join(closed);
            if closed.exists() {
                io(std::fs::remove_dir_all(closed))?;
            }
        }
        // a file there points to the user's own repository
        let link = copy.project.join(".git");
        if link.is_file() {
            io(std::fs::remove_file(link))?;
        }
        // what the folders above say git is to ignore
        let mut above = PathBuf::new();
        for part in inside {
            let rules = copy.repo.root.join(&above).join(".gitignore");
            if rules.is_file() {
                io(std::fs::copy(rules, files.join(&above).join(".gitignore")))?;
            }
            above.push(part);
        }
        copy.base = copy.repo.tree(&files, &copy.home, &copy.paths)?;
        Ok(copy)
    }

    /// What was changed in it, if anything. The files go; the change stays until it is settled.
    pub fn finish(mut self) -> Result<Option<Change>, String> {
        let files = self.home.join("files");
        let result = self.repo.tree(&files, &self.home, &self.paths)?;
        if result == self.base {
            return Ok(None);
        }
        let diff = |how: &[&str]| {
            let mut git = self.repo.on(&files, &self.home);
            git.args(["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames"]);
            said(git.args(how).args([&self.base, &result]).output())
        };
        let names = diff(&["--name-only", "-z"])?;
        let mut shown = diff(&[])?;
        if shown.len() > MAX_DIFF {
            let end = shown.floor_char_boundary(MAX_DIFF);
            let left = shown[end..].lines().count();
            shown.truncate(end);
            shown.push_str(&format!("\n… {left} more lines are not shown"));
        }
        let id = self.home.file_name().unwrap_or_default().to_string_lossy().into_owned();
        io(std::fs::write(self.home.join(KEPT), ""))?;
        self.kept = true;
        let _ = std::fs::remove_dir_all(files);
        Ok(Some(Change {
            id,
            files: names.split('\0').filter(|n| !n.is_empty()).map(Into::into).collect(),
            diff: shown,
            base: self.base.clone(),
            result,
            review: Review::Waiting,
            clash: vec![],
        }))
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        if !self.kept {
            let home = self.home.clone();
            // may be many files
            std::thread::spawn(move || std::fs::remove_dir_all(home));
        }
    }
}

pub enum Taken {
    Yes,
    /// Nothing was written: these files were changed in the same places since.
    Clash(Vec<String>),
}

/// Puts a change into the project as it is now: all of it, or nothing.
pub fn take(
    copies: &Path,
    project: &Path,
    closed: &[PathBuf],
    change: &Change,
) -> Result<Taken, String> {
    let home = copies.join(&change.id);
    if !home.join(KEPT).exists() {
        return Err("this change is not there any more".into());
    }
    let repo = Repo::of(project)?;
    let paths = paths(&repo, project, closed)?;
    let now = repo.tree(&repo.root, &home, &paths)?;
    let merged = repo
        .on(&repo.root, &home)
        .args(["merge-tree", "--write-tree", "--name-only", "--no-messages"])
        .arg(format!("--merge-base={}", change.base))
        .args([&now, &change.result])
        .output();
    let merged = match merged {
        Ok(output) if output.status.code() == Some(1) => {
            let told = String::from_utf8_lossy(&output.stdout).into_owned();
            return Ok(Taken::Clash(told.lines().skip(1).map(Into::into).collect()));
        }
        other => said(other)?,
    };
    let patch = home.join("patch");
    let file = io(std::fs::File::create(&patch))?;
    let mut diff = repo.on(&repo.root, &home);
    diff.args(["diff", "--binary", "--full-index", "--no-color", "--no-ext-diff"]);
    diff.args(["--no-textconv", "--no-renames", &now, merged.trim()]);
    said(diff.stdout(file).stderr(Stdio::piped()).spawn().and_then(|c| c.wait_with_output()))?;
    if io(std::fs::metadata(&patch))?.len() > 0 {
        // looks at every part first, and writes nothing if one does not fit
        let mut apply = repo.on(&repo.root, &home);
        said(apply.args(["apply", "--whitespace=nowarn"]).arg(&patch).output())?;
    }
    Ok(Taken::Yes)
}

pub fn forget(copies: &Path, id: &str) {
    let _ = std::fs::remove_dir_all(copies.join(id));
}

/// What a Slave that was closed in the middle of the work left behind.
pub fn clear(copies: &Path) {
    for home in std::fs::read_dir(copies).into_iter().flatten().flatten() {
        if !home.path().join(KEPT).exists() {
            let _ = std::fs::remove_dir_all(home.path());
        }
    }
}
