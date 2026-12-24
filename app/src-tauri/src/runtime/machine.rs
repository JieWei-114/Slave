//! What uses this Mac's memory, processor and disk: every process, under what it belongs to, with
//! everything that runs AI apart. Memory is counted as Activity Monitor does: with what was moved
//! out to disk, and with what a model holds for the graphics processor.

use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;

use super::{Runtime, end, lock};

/// Programs that are an AI agent or run a model, by the name of their file.
const AGENTS: [(&str, &str); 12] = [
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("cursor-agent", "Cursor agent"),
    ("gemini", "Gemini"),
    ("opencode", "OpenCode"),
    ("goose", "Goose"),
    ("aider", "Aider"),
    ("ollama", "Ollama"),
    ("llama-server", "llama.cpp"),
    ("mlx_lm.server", "MLX model"),
    ("vllm", "vLLM"),
    ("LM Studio", "LM Studio"),
];
/// They run others' programs: what they are is in their arguments.
const RUNNERS: [&str; 5] = ["python", "Python", "node", "bun", "deno"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Ai,
    App,
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Part {
    pub name: String,
    pub memory: u64,
    /// Percent of one core.
    pub cpu: f64,
    pub processes: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub name: String,
    pub kind: Kind,
    pub memory: u64,
    pub cpu: f64,
    pub parts: Vec<Part>,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Memory {
    pub total: u64,
    /// What cannot be given to another program at once.
    pub used: u64,
    pub swap: u64,
    pub swap_total: u64,
}

#[derive(Serialize)]
pub struct Machine {
    pub memory: Memory,
    pub cores: usize,
    pub groups: Vec<Group>,
}

#[derive(Serialize)]
pub struct Stored {
    pub name: String,
    pub size: u64,
}

#[derive(Serialize)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
    /// Models, and what the agents keep.
    pub stored: Vec<Stored>,
}

/// When it was looked at last, and the processor time of each process then.
#[derive(Default)]
pub(super) struct Before(Mutex<Option<(Instant, HashMap<i32, f64>)>>);

#[derive(Clone, Debug)]
struct Process {
    pid: i32,
    parent: i32,
    memory: u64,
    /// Seconds of processor time so far.
    time: f64,
    cpu: f64,
    path: String,
}

fn seconds(time: &str) -> f64 {
    let (days, rest) = time.split_once('-').unwrap_or(("0", time));
    let part = |total: f64, part: &str| total * 60.0 + part.parse::<f64>().unwrap_or(0.0);
    days.parse::<f64>().unwrap_or(0.0) * 86_400.0 + rest.split(':').fold(0.0, part)
}

/// A line of `ps -o pid=,ppid=,rss=,%cpu=,time=,comm=`.
fn read(line: &str) -> Option<Process> {
    let mut rest = line;
    let mut next = || {
        let text = rest.trim_start();
        let (word, after) = text.split_once(' ')?;
        rest = after;
        Some(word)
    };
    let (pid, parent) = (next()?.parse().ok()?, next()?.parse().ok()?);
    let memory = next()?.parse::<u64>().ok()? * 1024;
    let (cpu, time) = (next()?.parse().ok()?, seconds(next()?));
    Some(Process { pid, parent, memory, time, cpu, path: rest.trim().into() })
}

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output();
    let out = out.map_err(|e| format!("{program}: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// As Activity Monitor counts it; only the user's own processes tell.
fn footprint(pid: i32) -> Option<u64> {
    // SAFETY: all of it is numbers, for which zero is a value
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: flavor 2 fills exactly this struct
    let failed = unsafe {
        libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, std::ptr::from_mut(&mut usage).cast())
    };
    (failed == 0).then_some(usage.ri_phys_footprint)
}

/// The folder a process works in.
fn folder(pid: i32) -> Option<PathBuf> {
    // SAFETY: all of it is numbers, for which zero is a value
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(size_of_val(&info)).ok()?;
    let to = std::ptr::from_mut(&mut info).cast();
    // SAFETY: no more than `size` bytes are written, which is what it has
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, to, size) };
    if got != size {
        return None;
    }
    // SAFETY: the kernel ends the path with a zero, inside the array
    let path = unsafe { CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast()) };
    Some(PathBuf::from(path.to_str().ok()?)).filter(|p| p.components().count() > 1)
}

/// The app macOS holds answerable for a process: Docker for its virtual machine.
fn answerable(pid: i32) -> Option<i32> {
    type Ask = unsafe extern "C" fn(i32) -> i32;
    static ASK: std::sync::OnceLock<Option<Ask>> = std::sync::OnceLock::new();
    let ask = (*ASK.get_or_init(|| {
        let name = c"responsibility_get_pid_responsible_for_pid";
        // SAFETY: looks a name up; it is not in any header, so it may be gone one day
        let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        // SAFETY: this is what the function takes and gives
        (!found.is_null()).then(|| unsafe { std::mem::transmute::<*mut libc::c_void, Ask>(found) })
    }))?;
    // SAFETY: takes and gives a number
    Some(unsafe { ask(pid) }).filter(|to| *to > 0 && *to != pid)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn app(path: &str) -> Option<&str> {
    let (before, _) = path.split_once(".app/")?;
    Some(file_name(before))
}

fn system(path: &str) -> bool {
    ["/System/", "/usr/libexec/", "/usr/sbin/", "/sbin/", "/usr/bin/", "/bin/", "/Library/Apple/"]
        .iter()
        .any(|there| path.starts_with(there))
}

/// The app of the user a program is part of; those of macOS are macOS.
fn of_app(path: &str) -> Option<&str> {
    if system(path) { None } else { app(path) }
}

/// Which AI a process is, by its file or, for one that runs scripts, by its script.
fn agent(path: &str, args: Option<&String>) -> Option<&'static str> {
    let named = |name: &str| AGENTS.iter().find(|(file, _)| *file == name).map(|(_, name)| *name);
    let script = || args?.split(' ').skip(1).take(3).find_map(|word| named(file_name(word)));
    named(file_name(path)).or_else(|| app(path).and_then(named)).or_else(script)
}

/// What Slave knows of its own processes.
#[derive(Default)]
struct Own {
    slave: i32,
    /// The first process of each, and what to call it.
    known: HashMap<i32, String>,
}

struct Sorter<'a> {
    all: HashMap<i32, &'a Process>,
    args: HashMap<i32, String>,
    own: &'a Own,
    answerable: &'a dyn Fn(i32) -> Option<i32>,
    folder: &'a dyn Fn(i32) -> Option<PathBuf>,
}

impl Sorter<'_> {
    /// The process and those it was started by, itself first.
    fn line(&self, pid: i32) -> Vec<&Process> {
        let mut seen = HashSet::new();
        let up = |p: &&Process| self.all.get(&p.parent).copied();
        std::iter::successors(self.all.get(&pid).copied(), up)
            .take_while(|p| seen.insert(p.pid))
            .collect()
    }

    /// The group a process belongs to, and its part of it.
    fn place(&self, p: &Process) -> (Kind, String, String) {
        let line = self.line(p.pid);
        if let Some(name) = line.iter().find_map(|p| self.own.known.get(&p.pid)) {
            return (Kind::Ai, "Slave's agents".into(), name.clone());
        }
        if line.iter().any(|p| p.pid == self.own.slave) {
            return (Kind::App, "Slave".into(), file_name(&p.path).into());
        }
        // the outermost: what an agent starts belongs to it, another agent included
        let first = line.iter().rev().find_map(|p| {
            let name = agent(&p.path, self.args.get(&p.pid))?;
            Some((p.pid, name))
        });
        if let Some((pid, name)) = first {
            let place = (self.folder)(pid);
            let place = place.as_deref().and_then(Path::file_name);
            let place = place.map_or(name.into(), |n| n.to_string_lossy().into_owned());
            return (Kind::Ai, name.into(), format!("{place} ({pid})"));
        }
        let part = file_name(&p.path).to_owned();
        let behind = || (self.answerable)(p.pid).and_then(|to| of_app(&self.all.get(&to)?.path));
        if let Some(name) = of_app(&p.path).or_else(behind) {
            return (Kind::App, name.into(), part);
        }
        if system(&p.path) || p.pid <= 1 {
            return (Kind::System, "macOS".into(), part);
        }
        (Kind::App, part.clone(), part)
    }
}

fn grouped(processes: &[Process], sorter: &Sorter) -> Vec<Group> {
    let mut groups: HashMap<(Kind, String), HashMap<String, Part>> = HashMap::new();
    for p in processes {
        let (kind, group, name) = sorter.place(p);
        let parts = groups.entry((kind, group)).or_default();
        let part =
            parts.entry(name.clone()).or_insert(Part { name, memory: 0, cpu: 0.0, processes: 0 });
        part.memory += p.memory;
        part.cpu += p.cpu;
        part.processes += 1;
    }
    groups
        .into_iter()
        .map(|((kind, name), parts)| {
            let mut parts: Vec<Part> = parts.into_values().collect();
            parts.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.name.cmp(&b.name)));
            let memory = parts.iter().map(|p| p.memory).sum();
            let cpu = parts.iter().map(|p| p.cpu).sum();
            Group { name, kind, memory, cpu, parts }
        })
        .collect()
}

/// From `vm_stat`, `sysctl hw.memsize` and `sysctl vm.swapusage`.
fn memory(pages: &str, total: &str, swap: &str) -> Option<Memory> {
    let size: u64 = pages.split_once("page size of ")?.1.split(' ').next()?.parse().ok()?;
    let count = |name: &str| -> Option<u64> {
        let line = pages.lines().find(|line| line.starts_with(name))?;
        line.rsplit(' ').next()?.trim_end_matches('.').parse().ok()
    };
    let used = count("Anonymous pages")?.saturating_sub(count("Pages purgeable")?)
        + count("Pages wired down")?
        + count("Pages occupied by compressor")?;
    let megabytes = |name: &str| -> Option<u64> {
        let text = swap.split_once(&format!("{name} = "))?.1.split('M').next()?;
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some((text.parse::<f64>().ok()? * 1_048_576.0) as u64)
    };
    Some(Memory {
        total: total.trim().parse().ok()?,
        used: used * size,
        swap: megabytes("used")?,
        swap_total: megabytes("total")?,
    })
}

pub fn memory_now() -> Result<Memory, String> {
    let memory = memory(
        &output("/usr/bin/vm_stat", &[])?,
        &output("/usr/sbin/sysctl", &["-n", "hw.memsize"])?,
        &output("/usr/sbin/sysctl", &["-n", "vm.swapusage"])?,
    );
    memory.ok_or_else(|| "this Mac did not say how much memory is used".into())
}

/// What the files below take on the disk; links are not followed.
fn taken(folder: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let mut sum = 0;
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(about) = entry.metadata() else { continue };
            if about.is_dir() {
                open.push(entry.path());
            } else {
                sum += about.blocks() * 512;
            }
        }
    }
    sum
}

/// What a model's versions take: its folder has links, the files lie together with all others'.
fn linked(versions: &Path) -> u64 {
    let folders = std::fs::read_dir(versions).into_iter().flatten().flatten();
    let files = folders.filter_map(|f| std::fs::read_dir(f.path()).ok()).flatten().flatten();
    let real: HashSet<PathBuf> = files.filter_map(|f| f.path().canonicalize().ok()).collect();
    real.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|about| about.len()).sum()
}

impl Runtime {
    fn own_processes(&self) -> Own {
        let slave = i32::try_from(std::process::id()).unwrap_or_default();
        let running: Vec<(i32, String)> = {
            let live = lock(&self.live);
            live.iter().filter_map(|(chat, l)| Some((l.pid?, chat.clone()))).collect()
        };
        let mut known = HashMap::new();
        for (pid, id) in running {
            let Ok(chat) = lock(&self.store).chat(&id) else { continue };
            let agent = self.config().agent(&chat.agent).map(|a| a.name.clone());
            let title = if chat.title.is_empty() { "New chat" } else { &chat.title };
            known.insert(pid, format!("{}: {title}", agent.unwrap_or(chat.agent)));
        }
        if let Some((pid, name)) = self.models.process() {
            known.insert(pid, format!("Local model: {name}"));
        }
        if let Some(pid) = self.voice.process() {
            known.insert(pid, "Speech to text".into());
        }
        Own { slave, known }
    }

    /// Takes some hundredths of a second, and waits for other programs: not for the main thread.
    pub fn machine(&self) -> Result<Machine, String> {
        let list = output("/bin/ps", &["-axo", "pid=,ppid=,rss=,%cpu=,time=,comm="])?;
        let mut processes: Vec<Process> = list.lines().filter_map(read).collect();
        let now = Instant::now();
        let times = processes.iter().map(|p| (p.pid, p.time)).collect();
        let before = lock(&self.machine.0).replace((now, times));
        for p in &mut processes {
            p.memory = footprint(p.pid).unwrap_or(p.memory);
            // since the last look, where there was one: what `ps` says is an average of a minute
            if let Some((at, times)) = &before
                && let Some(time) = times.get(&p.pid)
                // processor time is counted in hundredths: a moment says nothing
                && (1..60).contains(&(now - *at).as_secs())
            {
                let passed = (now - *at).as_secs_f64();
                p.cpu = ((p.time - time) / passed * 100.0).max(0.0);
            }
        }
        let runners = processes.iter().filter(|p| {
            let name = file_name(&p.path);
            RUNNERS.iter().any(|r| name.starts_with(r))
        });
        let runners: Vec<String> = runners.map(|p| p.pid.to_string()).collect();
        let args = if runners.is_empty() {
            String::new()
        } else {
            output("/bin/ps", &["-ww", "-o", "pid=,args=", "-p", &runners.join(",")])?
        };
        // looked through here and given to nobody: there may be a secret among them
        let args = args.lines().filter_map(|line| {
            let (pid, args) = line.trim_start().split_once(' ')?;
            Some((pid.parse().ok()?, args.to_owned()))
        });
        let own = self.own_processes();
        let sorter = Sorter {
            all: processes.iter().map(|p| (p.pid, p)).collect(),
            args: args.collect(),
            own: &own,
            answerable: &answerable,
            folder: &folder,
        };
        Ok(Machine {
            memory: memory_now()?,
            cores: std::thread::available_parallelism().map_or(1, Into::into),
            groups: grouped(&processes, &sorter),
        })
    }

    pub fn disk(&self) -> Result<Disk, String> {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let path = std::ffi::CString::new(home.as_os_str().as_encoded_bytes());
        let path = path.map_err(|e| e.to_string())?;
        // SAFETY: all of it is numbers, for which zero is a value
        let mut about: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: a text that ends with a zero, and the struct it fills
        if unsafe { libc::statfs(path.as_ptr(), &raw mut about) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let block = u64::from(about.f_bsize);
        let models = home.join(".cache/huggingface/hub");
        let mut stored: Vec<Stored> = std::fs::read_dir(models)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let name = name.strip_prefix("models--")?.replace("--", "/");
                Some(Stored {
                    name: format!("Model: {name}"),
                    size: linked(&entry.path().join("snapshots")),
                })
            })
            .collect();
        for (name, folder) in [
            ("Ollama's models", home.join(".ollama/models")),
            ("LM Studio's models", home.join(".lmstudio/models")),
            ("Slave: chats, pictures, speech", self.data.clone()),
            ("Claude Code: its records", home.join(".claude")),
            ("Codex: its records", home.join(".codex")),
        ] {
            stored.push(Stored { name: name.into(), size: taken(&folder) });
        }
        stored.retain(|s| s.size > 1 << 20);
        stored.sort_by_key(|s| std::cmp::Reverse(s.size));
        Ok(Disk { total: about.f_blocks * block, free: about.f_bavail * block, stored })
    }

    /// Ends what Slave started and does not use now. A chat goes on with its next message.
    pub fn free_memory(&self) -> usize {
        let idle: Vec<_> = {
            let mut live = lock(&self.live);
            let ids: Vec<String> =
                live.keys().filter(|id| !self.busy(&live, id)).cloned().collect();
            ids.iter().filter_map(|id| live.remove(id)).collect()
        };
        for live in &idle {
            end(live.pid);
        }
        idle.len() + usize::from(self.voice.rest())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: &str = "/Applications/Google Chrome.app/Contents";

    fn process(pid: i32, parent: i32, memory: u64, path: &str) -> Process {
        Process { pid, parent, memory, time: 0.0, cpu: 1.0, path: path.into() }
    }

    #[test]
    fn a_line_with_spaces_in_its_path_is_read_whole() {
        let p =
            read("  123     1  2048   3.5 1-02:03:04.50 /Applications/A B.app/Contents/MacOS/A B");
        let p = p.unwrap();
        assert_eq!((p.pid, p.parent, p.memory, p.cpu), (123, 1, 2 << 20, 3.5));
        assert_eq!(p.path, "/Applications/A B.app/Contents/MacOS/A B");
        assert!((p.time - 93_784.5).abs() < 0.01);
    }

    #[test]
    fn everything_is_counted_once_under_what_it_belongs_to() {
        let vm = "/System/Library/Frameworks/Virtualization.framework/XPC/VirtualMachine";
        let helper = format!(
            "{CHROME}/Frameworks/X.framework/Helpers/Chrome Helper.app/Contents/MacOS/Chrome Helper"
        );
        let processes = [
            process(1, 0, 10, "/sbin/launchd"),
            process(20, 1, 100, &format!("{CHROME}/MacOS/Google Chrome")),
            process(21, 20, 50, &helper),
            process(30, 1, 7, "/Applications/Docker.app/Contents/MacOS/com.docker.backend"),
            process(31, 1, 3000, vm),
            // a terminal app, an agent in it, what that runs, and a second agent it started
            process(40, 1, 5, "/Applications/Orca.app/Contents/MacOS/Orca"),
            process(41, 40, 1, "/bin/zsh"),
            process(42, 41, 400, "claude"),
            process(43, 42, 30, "/opt/homebrew/bin/node"),
            process(44, 42, 60, "/opt/homebrew/bin/codex"),
            process(50, 1, 20_000, "/opt/homebrew/bin/python3.12"),
            process(60, 1, 90, "/Applications/Slave.app/Contents/MacOS/slave"),
            process(61, 60, 300, "/usr/bin/sandbox-exec"),
            process(62, 61, 200, "claude"),
            process(63, 60, 2, "/bin/ps"),
        ];
        let known = HashMap::from([(61, "Claude: Fix it".to_owned())]);
        let own = Own { slave: 60, known };
        let args = "/opt/homebrew/bin/python3.12 /opt/homebrew/bin/mlx_lm.server --model x";
        let sorter = Sorter {
            all: processes.iter().map(|p| (p.pid, p)).collect(),
            args: HashMap::from([(50, args.to_owned())]),
            own: &own,
            answerable: &|pid| (pid == 31).then_some(30),
            folder: &|pid| (pid == 42).then(|| "/Users/me/shop".into()),
        };

        let groups = grouped(&processes, &sorter);

        let of = |name: &str| {
            let group = groups.iter().find(|g| g.name == name).unwrap_or_else(|| panic!("{name}"));
            (group.kind, group.memory)
        };
        assert_eq!(of("Google Chrome"), (Kind::App, 150));
        assert_eq!(of("Docker"), (Kind::App, 3007));
        assert_eq!(of("Claude Code"), (Kind::Ai, 490));
        assert_eq!(of("MLX model"), (Kind::Ai, 20_000));
        assert_eq!(of("Slave's agents"), (Kind::Ai, 500));
        assert_eq!(of("Slave"), (Kind::App, 92));
        assert_eq!(of("Orca"), (Kind::App, 5));
        let sum = |all: u64, g: &Group| all + g.memory;
        let all: u64 = processes.iter().map(|p| p.memory).sum();
        assert_eq!(groups.iter().fold(0, sum), all);
        let claude = groups.iter().find(|g| g.name == "Claude Code").unwrap();
        assert_eq!((claude.parts[0].name.as_str(), claude.parts[0].processes), ("shop (42)", 3));
    }

    #[test]
    fn memory_is_read_as_the_mac_says_it() {
        let pages = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
            Pages wired down:                        100.\nPages purgeable:                 5.\n\
            Anonymous pages:                         205.\nPages occupied by compressor:   50.\n";
        let swap = "total = 2048.00M  used = 1024.50M  free = 1023.50M  (encrypted)";

        let memory = memory(pages, "34359738368\n", swap).unwrap();

        assert_eq!((memory.total, memory.used), (32 << 30, 350 * 16384));
        assert_eq!((memory.swap, memory.swap_total), (1_074_266_112, 2 << 30));
    }
}
