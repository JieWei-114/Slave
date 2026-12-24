//! Pictures the user puts into a message. Each is kept as the interface made it, a data URL in a
//! file, so nothing here has to understand a picture.

use std::path::PathBuf;

use super::Runtime;
use crate::agent::Picture;
use crate::types::Item;

/// In one message, those of earlier ones the agent has not seen included.
pub const MOST: usize = 20;
const MAX_SIZE: usize = 3_500_000;
/// All of a message together: Claude takes 32 MB, the rest of the conversation included.
const MAX_ALL: usize = 24_000_000;

/// The kind of picture and its content, of `data:image/png;base64,…`.
fn read(url: &str) -> Option<Picture> {
    let (kind, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    let known = ["image/png", "image/jpeg"].contains(&kind);
    let whole = !data.is_empty()
        && data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    (known && whole).then(|| Picture { kind: kind.into(), data: data.into() })
}

pub fn check(urls: &[String]) -> Result<(), String> {
    if urls.len() > MOST {
        return Err(format!("at most {MOST} pictures in a message"));
    }
    if urls.iter().any(|url| url.len() > MAX_SIZE) {
        return Err("a picture is too large".into());
    }
    if urls.iter().map(String::len).sum::<usize>() > MAX_ALL {
        return Err("together these pictures are too large; send them in two messages".into());
    }
    if urls.iter().any(|url| read(url).is_none()) {
        return Err("this is not a picture an agent can read".into());
    }
    Ok(())
}

impl Runtime {
    pub(super) fn pictures(&self) -> PathBuf {
        self.data.join("pictures")
    }

    pub(super) fn keep_pictures(&self, chat: &str, urls: &[String]) -> Result<Vec<String>, String> {
        let folder = self.pictures().join(chat);
        if !urls.is_empty() {
            std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let keep = |url: &String| {
            let name = uuid::Uuid::new_v4().to_string();
            std::fs::write(folder.join(&name), url).map_err(|e| format!("the picture: {e}"))?;
            Ok(name)
        };
        urls.iter().map(keep).collect()
    }

    /// A picture of a chat, as a data URL.
    pub fn picture(&self, chat: &str, name: &str) -> Result<String, String> {
        // both become part of a path
        for part in [chat, name] {
            uuid::Uuid::parse_str(part).map_err(|_| "there is no such picture")?;
        }
        std::fs::read_to_string(self.pictures().join(chat).join(name))
            .map_err(|_| "this picture is not there any more".into())
    }

    /// The latest pictures of these items.
    pub(super) fn pictures_of(&self, chat: &str, items: &[Item]) -> Vec<Picture> {
        let names = items.iter().rev().flat_map(|item| item.pictures.iter().rev()).take(MOST);
        let mut room = MAX_ALL;
        let mut found: Vec<Picture> = names
            .filter_map(|name| read(&self.picture(chat, name).ok()?))
            .take_while(|picture| {
                let fits = picture.data.len() <= room;
                room = room.saturating_sub(picture.data.len());
                fits
            })
            .collect();
        found.reverse();
        found
    }
}
