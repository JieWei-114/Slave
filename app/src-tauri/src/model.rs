//! The local model's server (mlx-lm): one for all chats, there only while a chat uses it.

use std::fs::File;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use serde_json::Value;

use crate::lock;

pub struct Server {
    child: Mutex<Child>,
    program: PathBuf,
    model: PathBuf,
    /// What it answers to. Empty: it takes no pages of a browser, and so needs none.
    pub pass: String,
}

/// What a server is started with.
pub struct Wanted<'a> {
    pub program: &'a Path,
    pub model: &'a Path,
    pub port: u16,
    pub log: &'a Path,
    /// With code beside it, which Slave put there itself.
    pub ours: bool,
    /// The program that shows it pictures too (mlx-vlm's). Slower to go on with a chat, so only
    /// where there are pictures: what was read is kept at fewer places.
    pub eyes: Option<&'a Path>,
}

/// The most of a picture that is looked at, in dots: about 1,600 tokens.
const DOTS: &str = "1600000";

impl Server {
    pub fn end(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(child.try_wait(), Ok(None)) {
            if let Ok(pid) = i32::try_from(child.id()) {
                // SAFETY: killpg takes no pointer; the process is ours and not yet waited for
                unsafe { libc::killpg(pid, libc::SIGKILL) };
            }
            let _ = child.wait();
        }
    }

    fn alive(&self) -> bool {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        matches!(child.try_wait(), Ok(None))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.end();
    }
}

/// Ends the server when Slave is gone, however it went: its end of this pipe closes with it. The
/// model must not stay behind and hold its memory.
const GUARD: &str = r#"exec 3<&0
"$@" 3<&- &
server=$!
(cat <&3 >/dev/null; kill -9 "$server" 2>/dev/null) &
wait "$server""#;

#[derive(Default)]
pub struct Servers(Mutex<Weak<Server>>);

impl Servers {
    /// The server, started if it is not there. It is ready once its port answers.
    pub fn get(&self, wanted: &Wanted) -> Result<Arc<Server>, String> {
        let Wanted { program, model, port, log, ours, eyes } = *wanted;
        let mut current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(server) = current.upgrade().filter(|s| s.alive()) {
            // one that sees does for a chat without pictures too
            let same = eyes.map_or(server.program == program || !server.pass.is_empty(), |e| {
                server.program == e
            });
            if server.model == model && same {
                return Ok(server);
            }
            return Err("another local model is in use; one fits in memory at a time".into());
        }
        room_for(model)?;
        let out = File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let pass = eyes.map(|_| uuid::Uuid::new_v4().to_string()).unwrap_or_default();
        let program = eyes.unwrap_or(program);
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", GUARD, "sh", lock::PROGRAM, "-p", &lock::closed()])
            .arg(program)
            .args(eyes.map(|_| ["-m", "mlx_vlm.server"]).into_iter().flatten())
            .arg("--model")
            .arg(model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()]);
        if eyes.is_some() {
            command
                .args(["--max-num-seqs", "1", "--max-pixels", DOTS])
                // any page open in a browser could call it otherwise
                .env("MLX_VLM_SERVER_API_KEY", &pass)
                // it would write what was said to the disk; and its own guess of what fits is
                // too small for a model of 20 GB on 32: it refused the second message
                .envs([("APC_ENABLED", "1"), ("APC_DISK_ENABLED", "0")])
                .envs([("APC_MEMORY_MAX_GB", "2"), ("APC_MEMORY_RESERVE_GB", "1")])
                // a mark every 8192 had it read up to that much again: 12 seconds, now 4
                .env("APC_CHECKPOINT_INTERVAL_TOKENS", "1024");
        } else {
            command
                // any page open in a browser could call it otherwise
                .args(["--allowed-origins", "none"])
                // it drops what was just said before it drops how a chat began: with 2, a chat read
                // itself anew at every step
                .args(["--prompt-cache-size", "6", "--prompt-cache-bytes", "2000000000"])
                .args(ours.then_some("--trust-remote-code"));
        }
        let child = command
            // the graphics processor may use 27 of 32 GB. Read 2048 at a time, a model of 20 GB
            // took 2.5 more, and died of it in a long chat; with 512 it takes 1, and is as fast
            .args(["--prefill-step-size", "512"])
            .env("HF_HUB_OFFLINE", "1")
            .stdin(Stdio::piped())
            .process_group(0)
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|e| format!("{} did not start: {e}", program.display()))?;
        let server = Arc::new(Server {
            child: Mutex::new(child),
            program: program.into(),
            model: model.into(),
            pass,
        });
        *current = Arc::downgrade(&server);
        Ok(server)
    }

    /// Whether the one in memory takes pictures; none if there is none.
    pub fn sees(&self) -> Option<bool> {
        let server = self.0.lock().unwrap_or_else(PoisonError::into_inner).upgrade()?;
        server.alive().then_some(!server.pass.is_empty())
    }

    /// How many bytes the model in memory takes; none if there is none.
    pub fn loaded(&self) -> Option<u64> {
        let server = self.0.lock().unwrap_or_else(PoisonError::into_inner).upgrade()?;
        server.alive().then(|| size(&server.model).unwrap_or(0))
    }

    /// The server's first process, and the model's name.
    pub fn process(&self) -> Option<(i32, String)> {
        let server = self.0.lock().unwrap_or_else(PoisonError::into_inner).upgrade()?;
        if !server.alive() {
            return None;
        }
        let pid = server.child.lock().unwrap_or_else(PoisonError::into_inner).id();
        // …/models--who--what/snapshots/<commit>
        let folder = server.model.ancestors().nth(2)?.file_name()?.to_string_lossy().into_owned();
        let name = folder.rsplit("--").next().unwrap_or(&folder).to_owned();
        Some((i32::try_from(pid).ok()?, name))
    }

    pub fn end(&self) {
        let current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(server) = current.upgrade() {
            server.end();
        }
    }
}

/// The model's folder: a path, or a Hugging Face name already downloaded whole.
pub fn folder(model: &str) -> Option<PathBuf> {
    let whole = |dir: &Path| {
        let index = std::fs::read(dir.join("model.safetensors.index.json")).ok();
        let index = index.and_then(|text| serde_json::from_slice::<Value>(&text).ok());
        dir.join("config.json").exists()
            && match index.as_ref().and_then(|i| i["weight_map"].as_object()) {
                Some(files) => {
                    files.values().filter_map(Value::as_str).all(|f| dir.join(f).exists())
                }
                None => dir.join("model.safetensors").exists(),
            }
    };
    let path = Path::new(model);
    if path.is_absolute() {
        return whole(path).then(|| path.into());
    }
    let cache = std::env::var_os("HF_HOME").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache/huggingface"),
        PathBuf::from,
    );
    let snapshots =
        cache.join("hub").join(format!("models--{}", model.replace('/', "--"))).join("snapshots");
    std::fs::read_dir(snapshots).ok()?.flatten().map(|entry| entry.path()).find(|dir| whole(dir))
}

/// Whether a downloaded model came with what looks at pictures.
pub fn sees(model: &str) -> bool {
    let read = |file: PathBuf| serde_json::from_slice::<Value>(&std::fs::read(file).ok()?).ok();
    let Some(folder) = folder(model) else { return false };
    let says = read(folder.join("config.json")).is_some_and(|c| c["vision_config"].is_object());
    let index = says.then(|| read(folder.join("model.safetensors.index.json"))).flatten();
    index
        .as_ref()
        .and_then(|i| i["weight_map"].as_object())
        .is_some_and(|all| all.keys().any(|k| k.contains("vision_tower.") || k.contains("visual.")))
}

fn sysctl(name: &str) -> Option<u64> {
    let out = Command::new("/usr/sbin/sysctl").args(["-n", name]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// What its weights take, on the disk and in memory.
fn size(model: &Path) -> Result<u64, String> {
    Ok(std::fs::read_dir(model)
        .map_err(|e| format!("{}: {e}", model.display()))?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "safetensors"))
        .filter_map(|entry| std::fs::metadata(entry.path()).ok())
        .map(|file| file.len())
        .sum())
}

/// The memory of this machine, and what of it is free.
pub fn free() -> Option<(u64, u64)> {
    let total = sysctl("hw.memsize")?;
    Some((total, total / 100 * sysctl("kern.memorystatus_level")?))
}

/// Refuses a model that would push the machine into swapping: everything on it would crawl.
pub fn room_for(model: &Path) -> Result<(), String> {
    let size = size(model)?;
    let Some((_, free)) = free() else { return Ok(()) };
    if size <= free {
        return Ok(());
    }
    let gb = |bytes: u64| bytes.div_ceil(1 << 30);
    Err(format!(
        "The model needs about {} GB of memory and {} GB is free. Close Chrome or Docker, then send it again.",
        gb(size),
        free >> 30
    ))
}
