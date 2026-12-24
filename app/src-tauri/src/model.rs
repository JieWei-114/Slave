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
}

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
    pub fn get(
        &self,
        program: &Path,
        model: &Path,
        port: u16,
        log: &Path,
    ) -> Result<Arc<Server>, String> {
        let mut current = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(server) = current.upgrade().filter(|s| s.alive()) {
            if server.model == model && server.program == program {
                return Ok(server);
            }
            return Err("another local model is in use; one fits in memory at a time".into());
        }
        room_for(model)?;
        let out = File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let child = Command::new("/bin/sh")
            .args(["-c", GUARD, "sh", lock::PROGRAM, "-p", &lock::closed()])
            .arg(program)
            .arg("--model")
            .arg(model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            // any page open in a browser could call it otherwise
            .args(["--allowed-origins", "none"])
            .args(["--prompt-cache-size", "2", "--prompt-cache-bytes", "3000000000"])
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
        });
        *current = Arc::downgrade(&server);
        Ok(server)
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

/// Refuses a model that would push the machine into swapping: everything on it would crawl.
pub fn room_for(model: &Path) -> Result<(), String> {
    let size = size(model)?;
    let (Some(total), Some(level)) = (sysctl("hw.memsize"), sysctl("kern.memorystatus_level"))
    else {
        return Ok(());
    };
    let free = total / 100 * level;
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
