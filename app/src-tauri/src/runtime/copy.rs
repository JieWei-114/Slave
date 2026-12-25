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

use crate::types::{Change, Review, Trees};

/// The most of a change that is shown.
const MAX_DIFF: usize = 1 << 20;
/// There once a copy has become a change that waits for the user.
const KEPT: &str = "kept";
/// In the folder of a change since it was taken: what git needs to undo it is kept so long.
const TAKEN: &str = "taken";
pub const UNDO_DAYS: u64 = 14;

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

/// What came of the work in a copy.
pub struct Finished {
    pub change: Option<Change>,
    /// Git repositories of their own in it, which no change can hold. They stay where they are,
    /// until the change is settled.
    pub left: Vec<PathBuf>,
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

    /// The files as they are now, committed or not. What git ignores is left out. What `paths`
    /// leaves out is as in the tree `from`, or as the user's own index has it.
    fn tree(
        &self,
        files: &Path,
        home: &Path,
        paths: &[String],
        from: Option<&str>,
    ) -> Result<String, String> {
        let index = home.join("index");
        let _ = std::fs::remove_file(&index);
        let own = self.git.join("index");
        if let Some(tree) = from {
            said(self.on(files, home).args(["read-tree", tree]).output())?;
        } else if own.exists() {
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

/// `git merge-tree` takes trees that are no commits since 2.45. `version`: what git says of itself.
fn can_merge(version: &str) -> bool {
    let number = version.split_whitespace().nth(2).unwrap_or_default();
    let mut parts = number.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    (parts.next(), parts.next()) >= (Some(2), Some(45))
}

/// The folders in a copy that are repositories of their own, from the top of the repository.
fn nested(files: &Path, project: &Path) -> Vec<String> {
    let mut walk = ignore::WalkBuilder::new(project);
    walk.hidden(false).ignore(false).require_git(false);
    // git does not look into them either
    walk.filter_entry(|e| e.depth() < 2 || !is_repository(e.path().parent()));
    let found = walk.build().flatten().filter(|e| e.depth() > 0 && is_repository(Some(e.path())));
    let paths = found.filter_map(|e| Some(e.path().strip_prefix(files).ok()?.to_str()?.to_owned()));
    paths.collect()
}

fn is_repository(folder: Option<&Path>) -> bool {
    folder.is_some_and(|folder| {
        // not every `.git` is one: git then takes the folder above
        folder.join(".git").exists()
            && said(git().arg("-C").arg(folder).args(["rev-parse", "--show-cdup"]).output())
                .is_ok_and(|up| up.trim().is_empty())
    })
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
        let version = said(git().arg("version").output())?;
        if !can_merge(&version) {
            return Err(format!("copies need git 2.45 or later, this is {}", version.trim()));
        }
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
        copy.base = copy.repo.tree(&files, &copy.home, &copy.paths, None)?;
        Ok(copy)
    }

    /// What was changed in it, if anything. The files go; the change stays until it is settled.
    /// When it fails, all of it stays, and the error says where.
    pub fn finish(mut self) -> Result<Finished, String> {
        let finished = self.change();
        let left = finished.as_ref().is_ok_and(|f| !f.left.is_empty());
        if finished.is_err() || left {
            // on a full disk without the mark: then it is there until Slave starts again
            let _ = std::fs::write(self.home.join(KEPT), "");
            self.kept = true;
        }
        finished.map_err(|e| format!("{e}. Its files are kept in {}", self.project.display()))
    }

    fn change(&mut self) -> Result<Finished, String> {
        let files = self.home.join("files");
        let left = nested(&files, &self.project);
        let mut paths = self.paths.clone();
        paths.extend(left.iter().map(|path| format!(":(top,exclude,literal){path}")));
        let from = (!left.is_empty()).then_some(self.base.as_str());
        let result = self.repo.tree(&files, &self.home, &paths, from)?;
        let left: Vec<PathBuf> = left.iter().map(|path| files.join(path)).collect();
        if result == self.base {
            return Ok(Finished { change: None, left });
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
        if left.is_empty() {
            let _ = std::fs::remove_dir_all(files);
        }
        let change = Change {
            id,
            files: names.split('\0').filter(|n| !n.is_empty()).map(Into::into).collect(),
            diff: shown,
            base: self.base.clone(),
            result,
            review: Review::Waiting,
            clash: vec![],
            undo: None,
            undone: false,
        };
        Ok(Finished { change: Some(change), left })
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
    /// With what it takes to undo it; none if all of it was there already.
    Yes(Option<Trees>),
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
    let now = repo.tree(&repo.root, &home, &paths, None)?;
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
    if io(std::fs::metadata(&patch))?.len() == 0 {
        return Ok(Taken::Yes(None));
    }
    // looks at every part first, and writes nothing if one does not fit
    let mut apply = repo.on(&repo.root, &home);
    said(apply.args(["apply", "--whitespace=nowarn"]).arg(&patch).output())?;
    // it is in the folder: without the mark it can be undone until Slave starts again
    let _ = std::fs::write(home.join(TAKEN), "");
    Ok(Taken::Yes(Some(Trees { before: now, after: merged.trim().into() })))
}

pub fn forget(copies: &Path, id: &str) {
    let _ = std::fs::remove_dir_all(copies.join(id));
}

/// What a Slave that was closed in the middle of the work left behind.
pub fn left(copies: &Path) -> Vec<PathBuf> {
    let homes = std::fs::read_dir(copies).into_iter().flatten().flatten().map(|home| home.path());
    let old = |home: &Path| {
        let taken = std::fs::metadata(home.join(TAKEN)).and_then(|m| m.modified());
        taken.is_ok_and(|at| at.elapsed().is_ok_and(|a| a.as_secs() > UNDO_DAYS * 24 * 3600))
    };
    homes.filter(|home| !home.join(KEPT).exists() || old(home)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(folder: &Path, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        said(git().arg("-C").arg(folder).args(who).args(args).output()).unwrap();
    }

    /// A repository with `sub/a` in it, and where its copies go.
    fn repository() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("project");
        std::fs::create_dir_all(project.join("sub")).unwrap();
        std::fs::write(project.join("sub/a"), "a").unwrap();
        run(&project, &["init", "-q"]);
        run(&project, &["add", "-A"]);
        run(&project, &["commit", "-qm", "one"]);
        (dir, project, root.join("copies"))
    }

    #[test]
    fn a_repository_in_a_copy_is_left_out_and_the_rest_of_the_work_is_not_lost() {
        let (_dir, project, copies) = repository();
        // not committed: what is left out must not go back to what git has
        std::fs::write(project.join("sub/a"), "b").unwrap();
        let copy = Copy::make(&copies, &project, &[]).unwrap();
        let work = copy.project.clone();
        std::fs::write(work.join("new"), "work").unwrap();
        for inner in ["sub", "empty"] {
            std::fs::create_dir_all(work.join(inner)).unwrap();
            run(&work.join(inner), &["init", "-q"]);
        }
        run(&work.join("sub"), &["add", "-A"]);
        run(&work.join("sub"), &["commit", "-qm", "inner"]);

        let finished = copy.finish().unwrap();

        assert_eq!(finished.change.unwrap().files, ["new"]);
        let mut left = finished.left;
        left.sort();
        assert_eq!(left, [work.join("empty"), work.join("sub")]);
        assert!(work.join("sub/.git").exists(), "it is still there to be looked at");
    }

    #[test]
    fn a_copy_that_cannot_become_a_change_is_kept_and_said_where() {
        let (_dir, project, copies) = repository();
        let copy = Copy::make(&copies, &project, &[]).unwrap();
        let work = copy.project.clone();
        std::fs::write(work.join("new"), "work").unwrap();
        // as when the disk is full: git cannot write
        std::fs::remove_dir_all(copy.home.join("objects")).unwrap();
        std::fs::write(copy.home.join("objects"), "").unwrap();

        let error = copy.finish().err().unwrap();

        assert!(error.contains(&work.display().to_string()), "{error}");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(std::fs::read_to_string(work.join("new")).unwrap(), "work");
        assert!(left(&copies).is_empty(), "the next start would clear it away");
    }

    #[test]
    fn an_older_git_makes_no_copies() {
        assert!(can_merge("git version 2.50.1 (Apple Git-155)") && can_merge("git version 3.0.0"));
        assert!(!can_merge("git version 2.39.5 (Apple Git-154)") && !can_merge(""));
    }

    #[test]
    fn what_it_takes_to_undo_is_cleared_after_its_days_and_a_waiting_change_never() {
        let dir = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now()
            - std::time::Duration::from_secs((UNDO_DAYS + 1) * 24 * 3600);
        for (name, marks) in
            [("waits", &[KEPT][..]), ("taken", &[KEPT, TAKEN]), ("over", &[KEPT, TAKEN])]
        {
            let home = dir.path().join(name);
            std::fs::create_dir(&home).unwrap();
            for mark in marks {
                let file = std::fs::File::create(home.join(mark)).unwrap();
                if name != "taken" {
                    file.set_modified(old).unwrap();
                }
            }
        }

        assert_eq!(left(dir.path()), [dir.path().join("over")]);
    }
}
