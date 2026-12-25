//! macOS's own sandbox, as the lock that keeps a local agent off the network. It holds for the
//! process and everything it starts, and cannot be left from inside.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const PROGRAM: &str = "/usr/bin/sandbox-exec";

/// `network-*` are named one by one: `(allow network* (local ip "localhost:*"))` looks the same and
/// lets everything out. Unix sockets stay closed: DNS and Docker, which has a network of its own.
/// Opening apps and scripting them is closed too: a browser is not in the lock.
const CLOSED: &str = "(version 1)(allow default)(deny network*)(deny appleevent-send)(deny lsopen)\
(allow network-bind (local ip \"localhost:*\"))(allow network-inbound (local ip \"localhost:*\"))";

/// Listens on this machine only, and reaches nothing.
pub fn closed() -> String {
    CLOSED.into()
}

/// As `closed`, and writes nothing outside this folder.
pub fn writing_only(folder: &Path) -> Result<String, String> {
    only(closed(), &[folder])
}

/// Takes from a lock the right to write anywhere but in these folders.
pub fn only(lock: String, folders: &[&Path]) -> Result<String, String> {
    let lock = format!("{lock}(deny file-write*)(allow file-write* (literal \"/dev/null\"))");
    folders.iter().try_fold(lock, |lock, folder| {
        let folder = folder.display().to_string();
        if folder.contains(['"', '\\']) {
            return Err(format!("{folder}: this path cannot be locked"));
        }
        Ok(format!("{lock}(allow file-write* (subpath \"{folder}\"))"))
    })
}

/// Adds to a lock that these can be neither read nor written, whatever it says before. The folders
/// around them stay where they are: under another name, what is in them would be open.
pub fn without(lock: String, closed: &[PathBuf]) -> Result<String, String> {
    let around: BTreeSet<&Path> = closed.iter().flat_map(|p| p.ancestors().skip(1)).collect();
    let lock = around.into_iter().try_fold(lock, |lock, folder| {
        let folder = folder.display().to_string();
        if folder.contains(['"', '\\']) {
            return Err(format!("{folder}: this path cannot be locked"));
        }
        Ok(format!("{lock}(deny file-write-unlink (literal \"{folder}\"))"))
    })?;
    closed.iter().try_fold(lock, |lock, path| {
        let path = path.display().to_string();
        if path.contains(['"', '\\']) {
            return Err(format!("{path}: this path cannot be locked"));
        }
        Ok(format!("{lock}(deny file-read* file-write* (subpath \"{path}\"))"))
    })
}

/// For an agent that needs the internet: everything but these.
pub fn open_but(closed: &[PathBuf]) -> Result<String, String> {
    without("(version 1)(allow default)".into(), closed)
}

/// Reaches these ports of this machine (`*` for all of them), nothing else.
pub fn reaching<'a>(ports: impl IntoIterator<Item = &'a str>) -> String {
    ports.into_iter().fold(closed(), |lock, port| {
        format!("{lock}(allow network-outbound (remote ip \"localhost:{port}\"))")
    })
}
