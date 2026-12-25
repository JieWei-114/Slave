//! What fills the disk: every folder is looked through once, and what lies in it is put under
//! what it is, so that all that is in use is accounted for. Only names and sizes are read.

use std::collections::HashSet;
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use serde::{Deserialize, Serialize};

use super::{Runtime, lock};

/// Where macOS keeps all that is not macOS itself.
const DATA: &str = "/System/Volumes/Data";
/// What is smaller is only counted.
const SHOWN: u64 = 100 << 20;
const WORKERS: usize = 6;
/// Its content is with a cloud service, and would be fetched by looking.
const ELSEWHERE: u32 = 0x4000_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Files,
    Built,
    Caches,
    Docker,
    Models,
    Apps,
    AppData,
    Shared,
    Swap,
    Macos,
    /// In use, and not to be seen: closed folders, snapshots.
    Unseen,
}

const FOUND: [What; 8] = [
    What::Files,
    What::Built,
    What::Caches,
    What::Docker,
    What::Models,
    What::Apps,
    What::AppData,
    What::Shared,
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub parts: Vec<Place>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub what: What,
    pub size: u64,
    pub places: Vec<Place>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Looked {
    /// Seconds since 1970.
    pub at: u64,
    /// Counted more than once: copies that macOS keeps as one until they differ.
    #[serde(default)]
    pub copies: u64,
    pub shares: Vec<Share>,
}

#[derive(Default)]
pub(super) struct Look {
    on: AtomicBool,
    seen: Arc<AtomicU64>,
    /// Why the last look came to nothing.
    failed: Mutex<Option<String>>,
}

#[derive(Serialize)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
    pub looked: Option<Looked>,
    /// Bytes found so far, while it looks.
    pub looking: Option<u64>,
    pub failed: Option<String>,
}

/// A folder, or a file large enough to be named.
struct Node {
    parent: usize,
    name: String,
    what: What,
    size: u64,
}

/// What a folder is, by where it lies; else it is what the folder around it is.
fn what(path: &Path, home: &Path, around: What) -> What {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if let Ok(inside) = path.strip_prefix(home) {
        let known = match inside.to_str().unwrap_or_default() {
            "" => Some(What::Files),
            "Library" => Some(What::AppData),
            "Applications" | ".rustup" | ".nvm" | ".local" | ".cargo" | ".bun" => Some(What::Apps),
            "Library/Caches" | ".cache" | ".npm" | ".m2" | ".gradle" | ".cargo/registry"
            | ".cargo/git" | "Library/pnpm/store" | "go/pkg/mod" => Some(What::Caches),
            "Library/Containers/com.docker.docker" => Some(What::Docker),
            ".cache/huggingface" | ".ollama" | ".lmstudio" => Some(What::Models),
            _ => None,
        };
        if let Some(what) = known {
            return what;
        }
        // settings and records of programs
        if inside.components().count() == 1 && name.starts_with('.') {
            return What::AppData;
        }
    }
    let beside = |file: &str| path.with_file_name(file).exists();
    let built = match &*name {
        "node_modules" | ".next" | "DerivedData" | ".venv" => true,
        "target" => path.join("CACHEDIR.TAG").exists() || beside("Cargo.toml") || beside("pom.xml"),
        _ => false,
    };
    if built && around == What::Files {
        return What::Built;
    }
    match path.to_str() {
        Some("/Applications" | "/opt" | "/usr/local") => What::Apps,
        Some("/Library/Caches" | "/private/var/folders") => What::Caches,
        _ => around,
    }
}

struct Walk<'a> {
    /// Taken off each path: the same folders have a shorter name without it.
    root: &'a Path,
    home: &'a Path,
    nodes: Mutex<Vec<Node>>,
    /// Files with several names count once.
    twice: Mutex<HashSet<u64>>,
    /// The folders still to be looked into, and how many workers may yet find more.
    open: Mutex<(Vec<(PathBuf, usize)>, usize)>,
    more: Condvar,
    seen: &'a AtomicU64,
}

impl Walk<'_> {
    fn work(&self, device: u64) {
        loop {
            let (folder, at) = {
                let mut open = lock(&self.open);
                loop {
                    if let Some(next) = open.0.pop() {
                        open.1 += 1;
                        break next;
                    }
                    if open.1 == 0 {
                        return;
                    }
                    open = self.more.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            let found = self.folder(&folder, at, device);
            let mut open = lock(&self.open);
            open.0.extend(found);
            open.1 -= 1;
            self.more.notify_all();
        }
    }

    fn folder(&self, folder: &Path, at: usize, device: u64) -> Vec<(PathBuf, usize)> {
        let around = lock(&self.nodes)[at].what;
        let (mut own, mut nodes, mut folders) = (0, vec![], vec![]);
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(about) = entry.metadata() else { continue };
            if about.dev() != device || about.st_flags() & ELSEWHERE != 0 {
                continue;
            }
            let size = about.blocks() * 512;
            let name = || entry.file_name().to_string_lossy().into_owned();
            if about.is_dir() {
                let path = entry.path();
                let seen = Path::new("/").join(path.strip_prefix(self.root).unwrap_or(&path));
                let what = what(&seen, self.home, around);
                folders.push((path, nodes.len()));
                nodes.push(Node { parent: at, name: name(), what, size });
            } else if about.nlink() > 1 && !lock(&self.twice).insert(about.ino()) {
            } else if size >= SHOWN {
                nodes.push(Node { parent: at, name: name(), what: around, size });
            } else {
                own += size;
            }
        }
        let sum = own + nodes.iter().map(|n| n.size).sum::<u64>();
        self.seen.fetch_add(sum, Ordering::Relaxed);
        let mut all = lock(&self.nodes);
        all[at].size += own;
        let first = all.len();
        all.extend(nodes);
        folders.into_iter().map(|(path, n)| (path, first + n)).collect()
    }
}

/// Everything below `root` on its disk, under what it is.
fn look(root: &Path, home: &Path, seen: &AtomicU64) -> Result<Vec<Share>, String> {
    let device = std::fs::metadata(root).map_err(|e| format!("{}: {e}", root.display()))?.dev();
    let top = Node { parent: 0, name: String::new(), what: What::Shared, size: 0 };
    let walk = Walk {
        root,
        home,
        nodes: Mutex::new(vec![top]),
        twice: Mutex::default(),
        open: Mutex::new((vec![(root.to_owned(), 0)], 0)),
        more: Condvar::new(),
        seen,
    };
    std::thread::scope(|all| {
        for _ in 0..WORKERS {
            all.spawn(|| walk.work(device));
        }
    });
    let nodes = walk.nodes.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    Ok(shares(&nodes))
}

fn shares(nodes: &[Node]) -> Vec<Share> {
    // a folder comes before what is in it; what is something else is counted there
    let begins = |n: usize| n == 0 || nodes[n].what != nodes[nodes[n].parent].what;
    let mut sizes: Vec<u64> = nodes.iter().map(|n| n.size).collect();
    for n in (1..nodes.len()).rev() {
        if !begins(n) {
            sizes[nodes[n].parent] += sizes[n];
        }
    }
    let mut within: Vec<Vec<usize>> = vec![vec![]; nodes.len()];
    for n in (1..nodes.len()).filter(|n| !begins(*n) && sizes[*n] >= SHOWN) {
        within[nodes[n].parent].push(n);
    }
    let tree = Tree { nodes, sizes: &sizes, within: &within };
    FOUND
        .iter()
        .map(|&what| {
            let all = (0..nodes.len()).filter(|n| nodes[*n].what == what && begins(*n));
            let size = all.clone().map(|n| sizes[n]).sum();
            let mut places: Vec<Place> =
                all.filter(|n| sizes[*n] >= SHOWN).map(|n| tree.place(n, tree.path(n))).collect();
            // the home folder says nothing: what is in it does
            while matches!(what, What::Files | What::Shared)
                && let [only] = &*places
                && !only.parts.is_empty()
            {
                places = places.remove(0).parts;
            }
            places.sort_by_key(|p| std::cmp::Reverse(p.size));
            Share { what, size, places }
        })
        .collect()
}

struct Tree<'a> {
    nodes: &'a [Node],
    sizes: &'a [u64],
    within: &'a [Vec<usize>],
}

impl Tree<'_> {
    fn path(&self, n: usize) -> String {
        let up = |n: &usize| (*n != 0).then(|| self.nodes[*n].parent);
        let mut names: Vec<&str> =
            std::iter::successors(Some(n), up).map(|n| &*self.nodes[n].name).collect();
        names.reverse();
        if names.len() == 1 { "/".into() } else { names.join("/") }
    }

    fn place(&self, mut n: usize, mut name: String) -> Place {
        let size = self.sizes[n];
        // a folder with one thing in it is one line
        while let [only] = &*self.within[n]
            && self.sizes[*only] >= size / 20 * 19
        {
            n = *only;
            name = format!("{}/{}", name.trim_end_matches('/'), self.nodes[n].name);
        }
        let mut parts: Vec<Place> =
            self.within[n].iter().map(|&p| self.place(p, self.nodes[p].name.clone())).collect();
        parts.sort_by_key(|p| std::cmp::Reverse(p.size));
        Place { name, path: self.path(n), size, parts }
    }
}

/// The models of Hugging Face by name: their files lie together under names that say nothing.
fn models(hub: &Path) -> Vec<Place> {
    let read = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten();
    let place = |entry: std::fs::DirEntry| {
        let name = entry.file_name().into_string().ok()?;
        let name = name.strip_prefix("models--")?.replace("--", "/");
        let versions = read(&entry.path().join("snapshots"));
        let files = versions.flat_map(|version| read(&version.path()));
        let real: HashSet<PathBuf> = files.filter_map(|f| f.path().canonicalize().ok()).collect();
        let size = real.iter().filter_map(|f| std::fs::metadata(f).ok());
        let size = size.filter(|about| about.is_file()).map(|about| about.blocks() * 512).sum();
        Some(Place { name, path: entry.path().display().to_string(), size, parts: vec![] })
    };
    let mut found: Vec<Place> =
        read(hub).filter_map(place).filter(|p: &Place| p.size >= SHOWN).collect();
    found.sort_by_key(|p| std::cmp::Reverse(p.size));
    found
}

/// What the volume holds, from `df -kP`.
fn used(volume: &str) -> Option<u64> {
    let out = Command::new("/bin/df").args(["-kP", volume]).env("LC_ALL", "C").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = text.lines().nth(1)?;
    Some(line.split_whitespace().nth(2)?.parse::<u64>().ok()? * 1024)
}

fn room() -> Result<(u64, u64), String> {
    let path = std::ffi::CString::new(DATA).map_err(|e| e.to_string())?;
    // SAFETY: all of it is numbers, for which zero is a value
    let mut about: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: a text that ends with a zero, and the struct it fills
    if unsafe { libc::statfs(path.as_ptr(), &raw mut about) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let block = u64::from(about.f_bsize);
    Ok((about.f_blocks * block, about.f_bavail * block))
}

fn whole_disk(seen: &AtomicU64) -> Result<Looked, String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("no home folder")?);
    let mut shares = look(Path::new(DATA), &home, seen)?;
    let hub = home.join(".cache/huggingface/hub");
    for share in shares.iter_mut().filter(|s| s.what == What::Models) {
        for place in share.places.iter_mut().filter(|p| Path::new(&p.path).starts_with(&hub)) {
            place.name = "Hugging Face".into();
            place.path = hub.display().to_string();
            place.parts = models(&hub);
        }
        if let [only] = &*share.places
            && !only.parts.is_empty()
        {
            share.places = share.places.remove(0).parts;
        }
    }
    let (total, free) = room()?;
    let found: u64 = shares.iter().map(|s| s.size).sum();
    let data = used(DATA).ok_or("this Mac did not say how much is in use")?;
    let swap = used("/System/Volumes/VM").unwrap_or(0);
    let macos = total.saturating_sub(free + data + swap);
    for (what, size) in
        [(What::Swap, swap), (What::Macos, macos), (What::Unseen, data.saturating_sub(found))]
    {
        shares.push(Share { what, size, places: vec![] });
    }
    shares.retain(|s| s.size > 0);
    shares.sort_by_key(|s| std::cmp::Reverse(s.size));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    Ok(Looked {
        at: now.map_err(|e| e.to_string())?.as_secs(),
        copies: found.saturating_sub(data),
        shares,
    })
}

impl Runtime {
    pub(super) fn disk_file(&self) -> PathBuf {
        self.data.join("disk.json")
    }

    /// The room there is, and what the last look found.
    pub fn disk(&self) -> Result<Disk, String> {
        let (total, free) = room()?;
        // first: a look that ends in between has then written what is read here
        let looking = self.look.on.load(Ordering::Acquire);
        let looked = std::fs::read(self.disk_file()).ok();
        let looked = looked.and_then(|text| serde_json::from_slice(&text).ok());
        let looking = looking.then(|| self.look.seen.load(Ordering::Relaxed));
        Ok(Disk { total, free, looked, looking, failed: lock(&self.look.failed).clone() })
    }

    /// Looks through the whole disk, which takes a minute or so; `disk` says how far it is.
    pub fn look_at_disk(self: &Arc<Self>) {
        if self.look.on.swap(true, Ordering::AcqRel) {
            return;
        }
        self.look.seen.store(0, Ordering::Relaxed);
        *lock(&self.look.failed) = None;
        let runtime = self.clone();
        std::thread::spawn(move || {
            let done = whole_disk(&runtime.look.seen).and_then(|looked| {
                let text = serde_json::to_vec(&looked).map_err(|e| e.to_string())?;
                std::fs::write(runtime.disk_file(), text).map_err(|e| e.to_string())
            });
            *lock(&runtime.look.failed) = done.err();
            runtime.look.on.store(false, Ordering::Release);
        });
    }

    /// Shows a place in Finder.
    pub fn show_place(&self, path: &str) -> Result<(), String> {
        // `-R` only points at it: nothing is opened or run
        let path = Path::new(path);
        if !path.is_absolute() || !path.exists() {
            return Err("it is no longer there; look again".into());
        }
        let done = Command::new("/usr/bin/open").arg("-R").arg(path).status();
        done.map(|_| ()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_counted_once_under_what_it_is() {
        let node = |parent, name: &str, what, megabytes: u64| Node {
            parent,
            name: name.into(),
            what,
            size: megabytes << 20,
        };
        let nodes = [
            node(0, "", What::Shared, 1),
            node(0, "Users", What::Files, 0),
            node(1, "me", What::Files, 5),
            node(2, "code", What::Files, 0),
            node(3, "shop", What::Files, 300),
            node(4, "target", What::Built, 900),
            node(3, "old.zip", What::Files, 200),
            node(5, "debug", What::Built, 100),
        ];

        let shares = shares(&nodes);

        let of = |what| shares.iter().find(|s| s.what == what).unwrap();
        assert_eq!((of(What::Files).size, of(What::Built).size), (505 << 20, 1000 << 20));
        assert_eq!(shares.iter().map(|s| s.size).sum::<u64>(), 1506 << 20);
        let names = |what| of(what).places.iter().map(|p| &*p.name).collect::<Vec<_>>();
        assert_eq!(names(What::Files), ["shop", "old.zip"]);
        assert_eq!(of(What::Files).places[0].path, "/Users/me/code/shop");
        assert_eq!(names(What::Built), ["/Users/me/code/shop/target"]);
    }

    #[test]
    fn a_real_folder_adds_up_and_a_file_with_two_names_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let shop = root.join("me/shop");
        std::fs::create_dir_all(shop.join("node_modules/a")).unwrap();
        std::fs::write(shop.join("node_modules/a/x"), vec![1; 3 << 20]).unwrap();
        std::fs::hard_link(shop.join("node_modules/a/x"), shop.join("node_modules/y")).unwrap();
        std::fs::write(shop.join("mine"), vec![1; 1 << 20]).unwrap();

        let shares = look(&root, Path::new("/me"), &AtomicU64::new(0)).unwrap();

        let of = |what| shares.iter().find(|s| s.what == what).unwrap().size;
        assert_eq!((of(What::Built) >> 20, of(What::Files) >> 20), (3, 1));
    }
}
