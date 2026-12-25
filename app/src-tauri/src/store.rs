use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::AgentKind;
use crate::runtime::exam::Attempt;
use crate::schedule::Now;
use crate::types::{Item, Limit, Spent, Usage};
use crate::watch::Entry;

/// The conversations, in one SQLite file.
pub struct Store(Connection);

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub project: String,
    pub agent: String,
    pub updated_at: i64,
    pub usage: Usage,
    /// By all agents of this chat, its helpers not counted.
    pub spent: Spent,
    /// The chat it helps in.
    pub parent: Option<String>,
    /// The agents that may help in it.
    pub team: Vec<String>,
}

/// Where one agent stands in a chat. Each agent that took part keeps its own.
#[derive(Debug, Default, PartialEq)]
pub struct Place {
    /// The agent's own id for the conversation: what resuming it needs.
    pub session: Option<String>,
    /// The last item it knows of.
    seen: i64,
}

/// What one agent used on one day.
#[derive(Debug, PartialEq, Serialize)]
pub struct Day {
    pub day: String,
    pub agent: String,
    pub spent: Spent,
}

#[derive(Debug, Serialize)]
pub struct PlanUse {
    pub name: &'static str,
    /// When it was last heard, in milliseconds.
    pub at: i64,
    pub limits: Vec<Limit>,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub spending: Vec<Day>,
    pub plans: Vec<PlanUse>,
    /// Why a plan could not be asked, by its name.
    pub problems: HashMap<&'static str, String>,
    pub today: String,
    /// Bytes of memory the local model takes now; none if it is not there.
    pub local: Option<u64>,
}

/// A phone that may take part.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Paired {
    pub id: String,
    pub name: String,
    pub added: i64,
    pub seen: i64,
}

/// Something that was found by a watch.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Saw {
    pub id: i64,
    pub at: i64,
    #[serde(flatten)]
    pub entry: Entry,
}

fn saw(row: &Row) -> rusqlite::Result<Saw> {
    let entry = serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or_default();
    Ok(Saw { id: row.get(0)?, at: row.get(1)?, entry })
}

/// Something an agent wanted to send to a connection.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Send {
    pub id: String,
    pub at: i64,
    pub connection: String,
    pub action: String,
    pub chat: String,
    pub who: String,
    pub given: serde_json::Value,
    pub state: Sent,
    pub answer: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sent {
    /// For practice, and not sent.
    Practised,
    Asked,
    Refused,
    /// On its way, or broken off there: it may have arrived.
    Sending,
    Unknown,
    Done,
    /// The other side said no.
    Failed,
}

impl Sent {
    const ALL: [(Self, &'static str); 7] = [
        (Self::Practised, "practised"),
        (Self::Asked, "asked"),
        (Self::Refused, "refused"),
        (Self::Sending, "sending"),
        (Self::Unknown, "unknown"),
        (Self::Done, "done"),
        (Self::Failed, "failed"),
    ];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(state, _)| *state == self).map_or("unknown", |(_, name)| name)
    }

    fn named(name: &str) -> Self {
        Self::ALL.iter().find(|(_, n)| *n == name).map_or(Self::Unknown, |(state, _)| *state)
    }

    /// It has taken, or may yet take, of what is allowed in a day.
    pub fn counts(self) -> bool {
        !matches!(self, Self::Refused | Self::Failed)
    }
}

/// What an agent or the user did.
#[derive(Debug, PartialEq, Serialize)]
pub struct Did {
    pub id: i64,
    pub at: i64,
    pub who: String,
    pub chat: String,
    pub folder: String,
    pub what: String,
    pub result: String,
}

/// The pattern that finds these words as they are.
fn like(words: &str) -> String {
    let escaped = |c| matches!(c, '%' | '_' | '\\').then_some('\\').into_iter().chain([c]);
    format!("%{}%", words.chars().flat_map(escaped).collect::<String>())
}

fn paired(row: &Row) -> rusqlite::Result<Paired> {
    Ok(Paired { id: row.get(0)?, name: row.get(1)?, added: row.get(2)?, seen: row.get(3)? })
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Found {
    pub chat: String,
    pub title: String,
    pub item: String,
    /// The words with a little of what stands around them.
    pub text: String,
}

fn count(row: &Row, at: usize) -> rusqlite::Result<u64> {
    row.get::<_, i64>(at).map(|n| u64::try_from(n).unwrap_or(0))
}

fn around(text: &str, words: &str) -> String {
    // LIKE knows no other case than ASCII's
    let at = text.to_ascii_lowercase().find(&words.to_ascii_lowercase()).unwrap_or(0);
    let start = text[..at].char_indices().rev().nth(30).map_or(0, |(i, _)| i);
    let part: String = text[start..].chars().take(120).collect();
    let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 { format!("…{part}") } else { part }
}

type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The last one `open` brings the data to.
const VERSION: i64 = 8;
/// The folder of the copies from before a change. No agent may read it, as `slave.db` itself.
pub const BEFORE: &str = "before";
/// How many of them are kept.
const COPIES: usize = 3;

/// The data as it is, beside it, before it is changed for a new version. It must be possible: what
/// goes wrong then could not be undone.
fn keep_copy(db: &Connection, path: &Path, version: i64) -> Result<()> {
    let failed =
        |e: String| format!("The data could not be copied before it is brought up to date: {e}");
    let folder = path.with_file_name(BEFORE);
    let mut private = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
    private.recursive(true).create(&folder).map_err(|e| failed(e.to_string()))?;
    let at = crate::runtime::now();
    let (part, kept) =
        (folder.join(format!("{at}.part")), folder.join(format!("{at}-v{version}.db")));
    let to = part.to_str().ok_or_else(|| failed("its folder has an odd name".into()))?;
    db.execute("VACUUM INTO ?1", [to]).map_err(|e| failed(text(e)))?;
    std::fs::rename(&part, &kept).map_err(|e| failed(e.to_string()))?;
    let there = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let (mut whole, half): (Vec<_>, Vec<_>) =
        there.partition(|p| p.extension().is_some_and(|e| e == "db"));
    // by the time in their names, which has one length
    whole.sort_unstable();
    whole.truncate(whole.len().saturating_sub(COPIES));
    for file in half.into_iter().chain(whole) {
        let _ = std::fs::remove_file(file);
    }
    Ok(())
}

const CHAT: &str =
    "SELECT id, title, project, agent, updated_at, usage, parent, team, spent FROM chats";

fn chat(row: &Row) -> rusqlite::Result<Chat> {
    let usage: String = row.get(5)?;
    let team: String = row.get(7)?;
    let spent: String = row.get(8)?;
    Ok(Chat {
        id: row.get(0)?,
        title: row.get(1)?,
        project: row.get(2)?,
        agent: row.get(3)?,
        updated_at: row.get(4)?,
        usage: serde_json::from_str(&usage).unwrap_or_default(),
        spent: serde_json::from_str(&spent).unwrap_or_default(),
        parent: row.get(6)?,
        team: serde_json::from_str(&team).unwrap_or_default(),
    })
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path).map_err(text)?;
        let before: i64 =
            db.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(text)?;
        if before > VERSION {
            return Err("Its data was written by a newer Slave, which this one cannot read. Open the newer one, or install it again.".into());
        }
        let used: bool = db
            .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_schema)", [], |row| row.get(0))
            .map_err(text)?;
        if used && before < VERSION {
            keep_copy(&db, path, before)?;
        }
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS chats (
               id TEXT PRIMARY KEY,
               title TEXT NOT NULL,
               project TEXT NOT NULL,
               agent TEXT NOT NULL,
               agent_session TEXT,
               updated_at INTEGER NOT NULL,
               usage TEXT NOT NULL DEFAULT '{}'
             );
             CREATE TABLE IF NOT EXISTS items (
               seq INTEGER PRIMARY KEY AUTOINCREMENT,
               chat TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
               id TEXT NOT NULL,
               body TEXT NOT NULL,
               UNIQUE (chat, id)
             );",
        )
        .map_err(text)?;
        let version: i64 =
            db.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(text)?;
        if version < 1 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE places (
                   chat TEXT NOT NULL REFERENCES chats(id) ON DELETE CASCADE,
                   agent TEXT NOT NULL,
                   session TEXT NOT NULL,
                   seen INTEGER NOT NULL DEFAULT 0,
                   PRIMARY KEY (chat, agent)
                 );
                 INSERT INTO places (chat, agent, session, seen)
                   SELECT id, agent, agent_session,
                          (SELECT COALESCE(MAX(seq), 0) FROM items WHERE chat = chats.id)
                   FROM chats WHERE agent_session IS NOT NULL;
                 ALTER TABLE chats DROP COLUMN agent_session;
                 PRAGMA user_version = 1;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 2 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE offline (folder TEXT PRIMARY KEY);
                 PRAGMA user_version = 2;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 3 {
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE chats ADD COLUMN parent TEXT REFERENCES chats(id) ON DELETE CASCADE;
                 ALTER TABLE chats ADD COLUMN team TEXT NOT NULL DEFAULT '[]';
                 PRAGMA user_version = 3;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 4 {
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE chats ADD COLUMN spent TEXT NOT NULL DEFAULT '{}';
                 PRAGMA user_version = 4;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 5 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE settings (name TEXT PRIMARY KEY, body TEXT NOT NULL);
                 PRAGMA user_version = 5;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 6 {
            // what was used before is put on the day its chat was last written to
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE spending (
                   day TEXT NOT NULL,
                   agent TEXT NOT NULL,
                   fresh INTEGER NOT NULL,
                   cached INTEGER NOT NULL,
                   written INTEGER NOT NULL,
                   PRIMARY KEY (day, agent)
                 ) WITHOUT ROWID;
                 INSERT INTO spending
                   SELECT date(updated_at / 1000, 'unixepoch', 'localtime'), agent,
                          SUM(json_extract(spent, '$.fresh')), SUM(json_extract(spent, '$.cached')),
                          SUM(json_extract(spent, '$.written'))
                   FROM chats WHERE spent != '{}' GROUP BY 1, 2;
                 CREATE TABLE attempts (
                   id INTEGER PRIMARY KEY,
                   exercise TEXT NOT NULL,
                   agent TEXT NOT NULL,
                   body TEXT NOT NULL
                 );
                 PRAGMA user_version = 6;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 7 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE phones (
                   id TEXT PRIMARY KEY,
                   name TEXT NOT NULL,
                   hash TEXT NOT NULL UNIQUE,
                   added INTEGER NOT NULL,
                   seen INTEGER NOT NULL
                 );
                 CREATE TABLE activity (
                   id INTEGER PRIMARY KEY,
                   at INTEGER NOT NULL,
                   who TEXT NOT NULL,
                   chat TEXT NOT NULL,
                   folder TEXT NOT NULL,
                   what TEXT NOT NULL,
                   result TEXT NOT NULL
                 );
                 PRAGMA user_version = 7;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        if version < 8 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE found (
                   id INTEGER PRIMARY KEY AUTOINCREMENT,
                   watch TEXT NOT NULL,
                   key TEXT NOT NULL,
                   at INTEGER NOT NULL,
                   body TEXT NOT NULL,
                   UNIQUE (watch, key)
                 );
                 CREATE TABLE sends (
                   id TEXT PRIMARY KEY,
                   at INTEGER NOT NULL,
                   connection TEXT NOT NULL,
                   action TEXT NOT NULL,
                   chat TEXT NOT NULL,
                   who TEXT NOT NULL,
                   given TEXT NOT NULL,
                   state TEXT NOT NULL,
                   answer TEXT NOT NULL DEFAULT ''
                 );
                 -- what was sent today counts against the limits; the page shows the latest
                 CREATE INDEX sends_by_connection ON sends (connection, at);
                 PRAGMA user_version = 8;
                 COMMIT;",
            )
            .map_err(text)?;
        }
        Ok(Self(db))
    }

    /// Its number, if this was not there before.
    pub fn add_found(&self, watch: &str, entry: &Entry, now: i64) -> Result<Option<i64>> {
        let body = serde_json::to_string(entry).map_err(text)?;
        let added = self
            .0
            .execute(
                "INSERT OR IGNORE INTO found (watch, key, at, body) VALUES (?1, ?2, ?3, ?4)",
                params![watch, entry.key, now, body],
            )
            .map_err(text)?;
        Ok((added > 0).then(|| self.0.last_insert_rowid()))
    }

    /// Keeps the newest of each.
    pub fn trim_found(&self, watch: &str) -> Result<()> {
        self.0
            .execute(
                "DELETE FROM found WHERE watch = ?1 AND id <= (SELECT id FROM found
                 WHERE watch = ?1 ORDER BY id DESC LIMIT 1 OFFSET 5000)",
                [watch],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn forget_found(&self, watch: &str) -> Result<()> {
        self.0.execute("DELETE FROM found WHERE watch = ?1", [watch]).map(drop).map_err(text)
    }

    /// The latest first; `words` anywhere in them.
    pub fn found(&self, watch: &str, words: &str, since: i64, most: usize) -> Result<Vec<Saw>> {
        let mut query = self
            .0
            .prepare(
                "SELECT id, at, body FROM found WHERE watch = ?1 AND at >= ?2
                 AND body LIKE ?3 ESCAPE '\\' ORDER BY id DESC LIMIT ?4",
            )
            .map_err(text)?;
        let rows = query.query_map(params![watch, since, like(words), most as i64], saw);
        rows.map_err(text)?.map(|row| row.map_err(text)).collect()
    }

    /// Those of these numbers that are still there, the oldest first.
    pub fn found_of(&self, ids: &[i64]) -> Result<Vec<Saw>> {
        let mut query =
            self.0.prepare("SELECT id, at, body FROM found WHERE id = ?1").map_err(text)?;
        let one = |id: &i64| query.query_row([id], saw).optional().map_err(text).transpose();
        ids.iter().filter_map(one).collect()
    }

    pub fn add_send(&self, send: &Send) -> Result<()> {
        self.0
            .execute(
                "INSERT INTO sends (id, at, connection, action, chat, who, given, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    send.id,
                    send.at,
                    send.connection,
                    send.action,
                    send.chat,
                    send.who,
                    send.given.to_string(),
                    send.state.name()
                ],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn set_send(&self, id: &str, state: Sent, answer: &str) -> Result<()> {
        self.0
            .execute(
                "UPDATE sends SET state = ?2, answer = ?3 WHERE id = ?1",
                params![id, state.name(), answer],
            )
            .map(drop)
            .map_err(text)
    }

    /// On its way from now on.
    pub fn sending(&self, id: &str, at: i64) -> Result<()> {
        self.0
            .execute("UPDATE sends SET state = 'sending', at = ?2 WHERE id = ?1", params![id, at])
            .map(drop)
            .map_err(text)
    }

    /// The latest first. `today`: only this day's, by this machine's clock.
    pub fn sends(&self, connection: &str, today: bool, most: usize) -> Result<Vec<Send>> {
        let mut query = self
            .0
            .prepare(
                "SELECT id, at, connection, action, chat, who, given, state, answer FROM sends
                 WHERE connection = ?1 AND (NOT ?2 OR at >=
                   CAST(strftime('%s', 'now', 'localtime', 'start of day', 'utc') AS INTEGER) * 1000)
                 ORDER BY at DESC LIMIT ?3",
            )
            .map_err(text)?;
        let rows = query.query_map(params![connection, today, most as i64], |row| {
            Ok(Send {
                id: row.get(0)?,
                at: row.get(1)?,
                connection: row.get(2)?,
                action: row.get(3)?,
                chat: row.get(4)?,
                who: row.get(5)?,
                given: serde_json::from_str(&row.get::<_, String>(6)?).unwrap_or_default(),
                state: Sent::named(&row.get::<_, String>(7)?),
                answer: row.get(8)?,
            })
        });
        rows.map_err(text)?.map(|row| row.map_err(text)).collect()
    }

    /// Slave was closed while these were on their way: whether they arrived is not known. Those
    /// that still waited for a yes were not sent.
    pub fn close_sends(&self) -> Result<()> {
        self.0
            .execute_batch(
                "UPDATE sends SET state = 'refused' WHERE state = 'asked';
                 UPDATE sends SET state = 'unknown' WHERE state = 'sending';",
            )
            .map_err(text)
    }

    /// What the user set in the window; none if they have not changed it.
    pub fn setting<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        self.0
            .query_row("SELECT body FROM settings WHERE name = ?1", [name], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(text)?
            .map(|body| serde_json::from_str(&body).map_err(text))
            .transpose()
    }

    pub fn set_setting(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let body = serde_json::to_string(value).map_err(text)?;
        self.0
            .execute("INSERT OR REPLACE INTO settings (name, body) VALUES (?1, ?2)", [name, &body])
            .map(drop)
            .map_err(text)
    }

    pub fn forget_setting(&self, name: &str) -> Result<()> {
        self.0.execute("DELETE FROM settings WHERE name = ?1", [name]).map(drop).map_err(text)
    }

    /// A time in milliseconds, as this machine's clock shows it.
    pub fn when(&self, at: i64) -> Result<String> {
        self.0
            .query_row(
                "SELECT strftime('%Y-%m-%d %H:%M', ?1 / 1000, 'unixepoch', 'localtime')",
                [at],
                |row| row.get(0),
            )
            .map_err(text)
    }

    pub fn now(&self) -> Result<Now> {
        self.0
            .query_row(
                "SELECT date('now', 'localtime'), strftime('%H:%M', 'now', 'localtime'),
                        CAST(strftime('%w', 'now', 'localtime') AS INTEGER)",
                [],
                |row| Ok(Now { day: row.get(0)?, time: row.get(1)?, weekday: row.get(2)? }),
            )
            .map_err(text)
    }

    pub fn add_attempt(&self, attempt: &Attempt) -> Result<()> {
        let body = serde_json::to_string(attempt).map_err(text)?;
        self.0
            .execute(
                "INSERT INTO attempts (exercise, agent, body) VALUES (?1, ?2, ?3)",
                [&attempt.exercise, &attempt.agent, &body],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn attempts(&self) -> Result<Vec<Attempt>> {
        let mut query = self.0.prepare("SELECT body FROM attempts ORDER BY id").map_err(text)?;
        let rows = query.query_map([], |row| row.get::<_, String>(0)).map_err(text)?;
        rows.map(|body| serde_json::from_str(&body.map_err(text)?).map_err(text)).collect()
    }

    /// `by`: "exercise" or "agent".
    pub fn forget_attempts(&self, by: &'static str, id: &str) -> Result<()> {
        self.0
            .execute(&format!("DELETE FROM attempts WHERE {by} = ?1"), [id])
            .map(drop)
            .map_err(text)
    }

    /// `hash`: of the phone's token, which is kept nowhere but on the phone.
    pub fn add_phone(&self, phone: &Paired, hash: &str) -> Result<()> {
        self.0
            .execute(
                "INSERT INTO phones (id, name, hash, added, seen) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![phone.id, phone.name, hash, phone.added, phone.seen],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn phone(&self, hash: &str) -> Result<Option<Paired>> {
        self.0
            .query_row("SELECT id, name, added, seen FROM phones WHERE hash = ?1", [hash], paired)
            .optional()
            .map_err(text)
    }

    pub fn phones(&self) -> Result<Vec<Paired>> {
        let mut query = self
            .0
            .prepare("SELECT id, name, added, seen FROM phones ORDER BY added")
            .map_err(text)?;
        let rows = query.query_map([], paired).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn see_phone(&self, id: &str, now: i64) -> Result<()> {
        self.0
            .execute("UPDATE phones SET seen = ?2 WHERE id = ?1", params![id, now])
            .map(drop)
            .map_err(text)
    }

    pub fn delete_phone(&self, id: &str) -> Result<()> {
        self.0.execute("DELETE FROM phones WHERE id = ?1", [id]).map(drop).map_err(text)
    }

    /// Kept apart from the chats: deleting one does not delete what was done in it.
    pub fn log(
        &self,
        who: &str,
        chat: &str,
        folder: &str,
        what: &str,
        result: &str,
        now: i64,
    ) -> Result<()> {
        let what: String = what.chars().take(1_000).collect();
        self.0
            .execute(
                "INSERT INTO activity (at, who, chat, folder, what, result)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![now, who, chat, folder, what, result],
            )
            .map_err(text)?;
        // the newest are kept
        self.0
            .execute("DELETE FROM activity WHERE id <= (SELECT MAX(id) FROM activity) - 20000", [])
            .map(drop)
            .map_err(text)
    }

    /// The latest that hold these words anywhere.
    pub fn activity(&self, words: &str) -> Result<Vec<Did>> {
        let mut query = self
            .0
            .prepare(
                "SELECT id, at, who, chat, folder, what, result FROM activity
                 WHERE who || ' ' || folder || ' ' || what || ' ' || result LIKE ?1 ESCAPE '\\'
                 ORDER BY id DESC LIMIT 300",
            )
            .map_err(text)?;
        let rows = query
            .query_map([like(words)], |row| {
                Ok(Did {
                    id: row.get(0)?,
                    at: row.get(1)?,
                    who: row.get(2)?,
                    chat: row.get(3)?,
                    folder: row.get(4)?,
                    what: row.get(5)?,
                    result: row.get(6)?,
                })
            })
            .map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    /// The percent of the plan's fullest limit, of those that have not started again since.
    pub fn plan_used(&self, kind: AgentKind, now: i64) -> Result<f64> {
        let plan: Option<(i64, Vec<Limit>)> = self.setting(&format!("plan:{kind:?}"))?;
        let limits = plan.map(|(_, limits)| limits).unwrap_or_default();
        let current = limits.iter().filter(|l| l.resets_at.is_none_or(|at| at * 1000 > now));
        Ok(current.map(|l| l.used_percent).fold(0.0, f64::max))
    }

    /// Seconds since 1970, of a time as written in ISO 8601.
    pub fn unix(&self, time: &str) -> Result<i64> {
        let ask = "SELECT CAST(strftime('%s', ?1) AS INTEGER)";
        self.0.query_row(ask, [time], |row| row.get(0)).map_err(text)
    }

    /// How much of a plan is used, as last heard from one of its agents.
    pub fn set_plan(&self, kind: AgentKind, limits: &[Limit], now: i64) -> Result<()> {
        self.set_setting(&format!("plan:{kind:?}"), &(now, limits))
    }

    pub fn overview(&self, days: u32) -> Result<Overview> {
        let mut query = self
            .0
            .prepare(
                "SELECT day, agent, fresh, cached, written FROM spending
                 WHERE day > date('now', 'localtime', ?1) ORDER BY day DESC, agent",
            )
            .map_err(text)?;
        let rows = query
            .query_map([format!("-{days} days")], |row| {
                Ok(Day {
                    day: row.get(0)?,
                    agent: row.get(1)?,
                    spent: Spent {
                        fresh: count(row, 2)?,
                        cached: count(row, 3)?,
                        written: count(row, 4)?,
                    },
                })
            })
            .map_err(text)?;
        let spending = rows.collect::<rusqlite::Result<_>>().map_err(text)?;
        let mut plans = vec![];
        for (name, kind) in [("Claude", AgentKind::ClaudeCli), ("Codex", AgentKind::CodexAppServer)]
        {
            if let Some((at, limits)) = self.setting(&format!("plan:{kind:?}"))? {
                plans.push(PlanUse { name, at, limits });
            }
        }
        Ok(Overview {
            spending,
            plans,
            problems: HashMap::new(),
            today: self.now()?.day,
            local: None,
        })
    }

    /// Where these words were said, latest first; what a helper said is found in the chat it helps.
    pub fn search(&self, words: &str) -> Result<Vec<Found>> {
        let mut query = self
            .0
            .prepare(
                "SELECT COALESCE(c.parent, c.id), COALESCE(p.title, c.title), i.id, i.body
                 FROM items i JOIN chats c ON c.id = i.chat LEFT JOIN chats p ON p.id = c.parent
                 WHERE json_extract(i.body, '$.kind') IN ('user', 'text')
                   AND json_extract(i.body, '$.text') LIKE ?1 ESCAPE '\\'
                 ORDER BY i.seq DESC LIMIT 50",
            )
            .map_err(text)?;
        let rows = query
            .query_map([like(words)], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, String>(3)?))
            })
            .map_err(text)?;
        rows.map(|row| {
            let (chat, title, item, body) = row.map_err(text)?;
            let body: Item = serde_json::from_str(&body).map_err(text)?;
            Ok(Found { chat, title, item, text: around(&body.text, words) })
        })
        .collect()
    }

    pub fn offline_folders(&self) -> Result<Vec<String>> {
        let mut query = self.0.prepare("SELECT folder FROM offline").map_err(text)?;
        let folders = query.query_map([], |row| row.get(0)).map_err(text)?;
        folders.collect::<rusqlite::Result<_>>().map_err(text)
    }

    /// The offline folder this one is, or lies in.
    pub fn offline(&self, project: &str) -> Result<Option<String>> {
        Ok(self
            .offline_folders()?
            .into_iter()
            .find(|folder| Path::new(project).starts_with(folder)))
    }

    pub fn set_offline(&self, folder: &str, on: bool) -> Result<()> {
        let change = if on {
            "INSERT OR IGNORE INTO offline (folder) VALUES (?1)"
        } else {
            "DELETE FROM offline WHERE folder = ?1"
        };
        self.0.execute(change, [folder]).map(drop).map_err(text)
    }

    pub fn chats(&self) -> Result<Vec<Chat>> {
        let mut query = self
            .0
            .prepare(&format!("{CHAT} ORDER BY updated_at DESC, rowid DESC"))
            .map_err(text)?;
        let rows = query.query_map([], chat).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn chat(&self, id: &str) -> Result<Chat> {
        self.0
            .query_row(&format!("{CHAT} WHERE id = ?1"), [id], chat)
            .optional()
            .map_err(text)?
            .ok_or_else(|| "this chat no longer exists".into())
    }

    pub fn add_chat(&self, chat: &Chat) -> Result<()> {
        self.0
            .execute(
                "INSERT INTO chats (id, title, project, agent, updated_at, parent)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    chat.id,
                    chat.title,
                    chat.project,
                    chat.agent,
                    chat.updated_at,
                    chat.parent
                ],
            )
            .map(drop)
            .map_err(text)
    }

    /// The chats of those that helped in this one, in the order they came.
    pub fn members(&self, id: &str) -> Result<Vec<String>> {
        let mut query = self
            .0
            .prepare("SELECT id FROM chats WHERE parent = ?1 ORDER BY rowid")
            .map_err(text)?;
        let rows = query.query_map([id], |row| row.get(0)).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    pub fn set_team(&self, id: &str, team: &[String]) -> Result<()> {
        let team = serde_json::to_string(team).map_err(text)?;
        self.0
            .execute("UPDATE chats SET team = ?2 WHERE id = ?1", [id, &team])
            .map(drop)
            .map_err(text)
    }

    pub fn delete_chat(&self, id: &str) -> Result<()> {
        self.0.execute("DELETE FROM chats WHERE id = ?1", [id]).map(drop).map_err(text)
    }

    /// The user wrote: the chat moves to the top, and its first message names it.
    pub fn touch(&self, id: &str, title: &str, now: i64) -> Result<()> {
        self.0
            .execute(
                "UPDATE chats SET updated_at = ?3, title = CASE title WHEN '' THEN ?2 ELSE title END
                 WHERE id = ?1",
                params![id, title, now],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<()> {
        let change = "UPDATE chats SET title = ?2 WHERE id = ?1";
        self.0.execute(change, params![id, title]).map(drop).map_err(text)
    }

    pub fn set_agent(&self, id: &str, agent: &str) -> Result<()> {
        self.0
            .execute("UPDATE chats SET agent = ?2, usage = '{}' WHERE id = ?1", [id, agent])
            .map(drop)
            .map_err(text)
    }

    pub fn place(&self, chat: &str, agent: &str) -> Result<Place> {
        self.0
            .query_row(
                "SELECT session, seen FROM places WHERE chat = ?1 AND agent = ?2",
                [chat, agent],
                |row| Ok(Place { session: row.get(0)?, seen: row.get(1)? }),
            )
            .optional()
            .map(Option::unwrap_or_default)
            .map_err(text)
    }

    /// Its agents begin anew there, and are told what was said so far.
    pub fn forget_places(&self, chat: &str) -> Result<()> {
        self.0.execute("DELETE FROM places WHERE chat = ?1", [chat]).map(drop).map_err(text)
    }

    /// Another conversation than before has seen nothing yet.
    pub fn set_session(&self, chat: &str, agent: &str, session: &str) -> Result<()> {
        self.0
            .execute(
                "INSERT INTO places (chat, agent, session) VALUES (?1, ?2, ?3)
                 ON CONFLICT (chat, agent) DO UPDATE SET session = excluded.session,
                   seen = CASE WHEN session IS excluded.session THEN seen ELSE 0 END",
                [chat, agent, session],
            )
            .map(drop)
            .map_err(text)
    }

    /// The agent finished a turn: it knows everything up to here.
    pub fn set_seen(&self, chat: &str, agent: &str) -> Result<()> {
        self.0
            .execute(
                "UPDATE places SET seen =
                   (SELECT COALESCE(MAX(seq), 0) FROM items WHERE chat = ?1)
                 WHERE chat = ?1 AND agent = ?2",
                [chat, agent],
            )
            .map(drop)
            .map_err(text)
    }

    pub fn set_usage(&self, id: &str, usage: &Usage) -> Result<()> {
        let body = serde_json::to_string(usage).map_err(text)?;
        self.0
            .execute("UPDATE chats SET usage = ?2 WHERE id = ?1", [id, &body])
            .map(drop)
            .map_err(text)
    }

    /// Gives the new total.
    pub fn add_spent(&self, id: &str, agent: &str, more: Spent) -> Result<Spent> {
        let total = self.chat(id)?.spent + more;
        let body = serde_json::to_string(&total).map_err(text)?;
        self.0
            .execute(
                "INSERT INTO spending VALUES (date('now', 'localtime'), ?1, ?2, ?3, ?4)
                 ON CONFLICT DO UPDATE SET fresh = fresh + excluded.fresh,
                   cached = cached + excluded.cached, written = written + excluded.written",
                params![
                    agent,
                    more.fresh.cast_signed(),
                    more.cached.cast_signed(),
                    more.written.cast_signed()
                ],
            )
            .map_err(text)?;
        self.0.execute("UPDATE chats SET spent = ?2 WHERE id = ?1", [id, &body]).map_err(text)?;
        Ok(total)
    }

    /// Adds the item, or replaces it where it stands.
    pub fn put_item(&self, chat: &str, item: &Item) -> Result<()> {
        let body = serde_json::to_string(item).map_err(text)?;
        self.0
            .execute(
                "INSERT INTO items (chat, id, body) VALUES (?1, ?2, ?3)
                 ON CONFLICT (chat, id) DO UPDATE SET body = excluded.body",
                [chat, &item.id, &body],
            )
            .map(drop)
            .map_err(text)
    }

    /// Nobody is at work yet, so what still runs or waits never ended. It would wait again as soon
    /// as its chat goes on.
    pub fn close_unfinished(&self) -> Result<()> {
        let mut query = self
            .0
            .prepare(
                "SELECT chat, body FROM items
                 WHERE json_extract(body, '$.tool.status') IN ('running', 'waiting')
                    OR json_extract(body, '$.member.status') IN ('running', 'waiting')",
            )
            .map_err(text)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).map_err(text)?;
        let open: Vec<(String, String)> = rows.collect::<rusqlite::Result<_>>().map_err(text)?;
        for (chat, body) in open {
            let mut item: Item = serde_json::from_str(&body).map_err(text)?;
            item.close_unfinished();
            self.put_item(&chat, &item)?;
        }
        Ok(())
    }

    /// The changes that wait for the user, each with its chat.
    pub fn changes_waiting(&self) -> Result<Vec<(String, Item)>> {
        let mut query = self
            .0
            .prepare(
                "SELECT chat, body FROM items
                 WHERE json_extract(body, '$.member.change.review') = 'waiting' ORDER BY seq",
            )
            .map_err(text)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).map_err(text)?;
        let found: Vec<(String, String)> = rows.collect::<rusqlite::Result<_>>().map_err(text)?;
        let read =
            |(chat, body): (String, String)| Ok((chat, serde_json::from_str(&body).map_err(text)?));
        found.into_iter().map(read).collect()
    }

    pub fn items(&self, chat: &str) -> Result<Vec<Item>> {
        self.items_after(chat, &Place::default())
    }

    /// What was said since the agent last took part.
    pub fn items_after(&self, chat: &str, place: &Place) -> Result<Vec<Item>> {
        let mut query = self
            .0
            .prepare("SELECT body FROM items WHERE chat = ?1 AND seq > ?2 ORDER BY seq")
            .map_err(text)?;
        let rows = query
            .query_map(params![chat, place.seen], |row| row.get::<_, String>(0))
            .map_err(text)?;
        rows.map(|body| serde_json::from_str(&body.map_err(text)?).map_err(text)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ItemKind;

    #[test]
    fn words_are_found_in_any_language_and_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("slave.db")).unwrap();
        store
            .0
            .execute_batch(
                "INSERT INTO chats (id, title, project, agent, updated_at) VALUES ('a', 'Lead', '/p', 'x', 1);
                 INSERT INTO chats (id, title, project, agent, updated_at, parent) VALUES ('b', '', '/p', 'x', 1, 'a');",
            )
            .unwrap();
        let long = format!("{}\n折扣是 100% 的 \"Tier_A\"", "前".repeat(80));
        store.put_item("a", &Item::text("1", ItemKind::User, "hello user")).unwrap();
        store.put_item("b", &Item::text("2", ItemKind::Text, &*long)).unwrap();

        let found = |words: &str| store.search(words).unwrap();
        let one = &found("折扣")[0];
        assert_eq!((one.chat.as_str(), one.title.as_str(), one.item.as_str()), ("a", "Lead", "2"));
        assert!(one.text.starts_with('…') && one.text.contains("折扣是 100%"), "{}", one.text);
        assert_eq!(found("tier_a").len(), 1);
        assert_eq!(found("100%").len(), 1);
        assert!(found("tierXa").is_empty() && found("0%0").is_empty(), "no wildcards");
        assert!(found("kind").is_empty(), "only what was said, not how it is kept");
    }

    #[test]
    fn what_was_used_is_kept_by_day_when_the_chat_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("slave.db")).unwrap();
        store.0.execute_batch("INSERT INTO chats (id, title, project, agent, updated_at) VALUES ('a', '', '/p', 'x', 1)").unwrap();
        let more = Spent { fresh: 1, cached: 2, written: 3 };
        store.add_spent("a", "x", more).unwrap();
        store.add_spent("a", "x", more).unwrap();
        store.add_spent("a", "y", more).unwrap();
        store.delete_chat("a").unwrap();

        let spending = store.overview(1).unwrap().spending;

        assert_eq!(spending.len(), 2);
        assert_eq!((spending[0].agent.as_str(), spending[0].spent), ("x", more + more));
    }

    #[test]
    fn the_data_is_copied_before_it_is_changed_and_that_of_a_newer_slave_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slave.db");
        let copies = || {
            let files = std::fs::read_dir(dir.path().join(BEFORE)).into_iter().flatten();
            let mut all: Vec<_> = files.map(|e| e.unwrap().path()).collect();
            all.sort();
            all
        };
        drop(Store::open(&path).unwrap());
        drop(Store::open(&path).unwrap());
        assert!(copies().is_empty(), "there was nothing to change");
        for n in 0..5 {
            let db = Connection::open(&path).unwrap();
            db.execute_batch(&format!(
                "DROP TABLE found; DROP TABLE sends; PRAGMA user_version = 7;
                 INSERT INTO settings VALUES ('n{n}', '1');"
            ))
            .unwrap();
            drop(db);
            std::fs::create_dir_all(dir.path().join(BEFORE)).unwrap();
            std::fs::write(dir.path().join(BEFORE).join("1.part"), "").unwrap();
            drop(Store::open(&path).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        assert_eq!(copies().len(), 3, "{:?}", copies());
        let last = Connection::open(copies().last().unwrap()).unwrap();
        let what = "SELECT (SELECT user_version FROM pragma_user_version), count(*) FROM settings";
        let had: (i64, i64) = last.query_row(what, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(had, (7, 5));

        let db = Connection::open(&path).unwrap();
        db.pragma_update(None, "user_version", VERSION + 1).unwrap();
        drop(db);
        assert!(Store::open(&path).err().unwrap().contains("newer Slave"));
        assert_eq!(copies().len(), 3);
    }

    #[test]
    fn chats_from_before_agents_could_change_keep_their_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slave.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE chats (id TEXT PRIMARY KEY, title TEXT NOT NULL, project TEXT NOT NULL,
               agent TEXT NOT NULL, agent_session TEXT, updated_at INTEGER NOT NULL,
               usage TEXT NOT NULL DEFAULT '{}');
             CREATE TABLE items (seq INTEGER PRIMARY KEY AUTOINCREMENT, chat TEXT NOT NULL,
               id TEXT NOT NULL, body TEXT NOT NULL, UNIQUE (chat, id));
             INSERT INTO chats VALUES ('c', 'Title', '/p', 'codex', 's1', 5, '{}');
             INSERT INTO chats VALUES ('new', '', '/p', 'codex', NULL, 6, '{}');
             INSERT INTO items (chat, id, body) VALUES ('c', 'i', '{\"id\":\"i\",\"kind\":\"user\"}');",
        )
        .unwrap();
        drop(old);

        let store = Store::open(&path).unwrap();

        let place = store.place("c", "codex").unwrap();
        assert_eq!(place.session.as_deref(), Some("s1"));
        assert!(store.items_after("c", &place).unwrap().is_empty(), "it was there for all of it");
        assert_eq!(store.items("c").unwrap().len(), 1);
        assert_eq!(store.place("new", "codex").unwrap(), Place::default());
        drop(store);
        assert_eq!(Store::open(&path).unwrap().chats().unwrap().len(), 2, "it opens again");
    }
}
