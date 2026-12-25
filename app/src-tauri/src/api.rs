//! Every call the interface can make, in one place: the app and the test server share it.

use std::sync::Arc;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::commands::Command;
use crate::config::{AgentKind, Config};
use crate::connections::Connection;
use crate::exercises::Exercise;
use crate::rules::Rule;
use crate::runtime::desk::Access;
use crate::runtime::teach::{self, Lesson};
use crate::runtime::{Runtime, Snapshot};
use crate::schedule::Plan;
use crate::teams::Team as SavedTeam;
use crate::types::ToolStatus;
use crate::watch::Watch;

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct Create {
    project: String,
    agent: String,
}

#[derive(Deserialize)]
struct FolderAccess {
    path: String,
    access: Access,
}

#[derive(Deserialize)]
struct Switch {
    id: String,
    agent: String,
}

#[derive(Deserialize)]
struct Team {
    id: String,
    team: Vec<String>,
}

#[derive(Deserialize)]
struct Rules {
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
struct Commands {
    commands: Vec<Command>,
}

#[derive(Deserialize)]
struct Settings {
    config: Config,
}

#[derive(Deserialize)]
struct Days {
    days: u32,
}

#[derive(Deserialize)]
struct Words {
    words: String,
}

#[derive(Deserialize)]
struct Plans {
    plans: Vec<Plan>,
}

#[derive(Deserialize)]
struct Teams {
    teams: Vec<SavedTeam>,
}

#[derive(Deserialize)]
struct CreateWith {
    project: String,
    team: String,
}

#[derive(Deserialize)]
struct Watches {
    watches: Vec<Watch>,
}

#[derive(Deserialize)]
struct Try {
    url: String,
    #[serde(default)]
    connection: String,
}

#[derive(Deserialize)]
struct Found {
    id: String,
    #[serde(default)]
    words: String,
}

#[derive(Deserialize)]
struct Connections {
    connections: Vec<Connection>,
}

/// A text for what has this id: a key, a role.
#[derive(Deserialize)]
struct Key {
    id: String,
    text: String,
}

#[derive(Deserialize)]
struct Propose {
    agent: String,
    role: String,
    why: String,
}

#[derive(Deserialize)]
struct Test {
    id: String,
    exercises: Vec<String>,
    rounds: usize,
}

#[derive(Deserialize)]
struct Exercises {
    exercises: Vec<Exercise>,
}

#[derive(Deserialize)]
struct Exam {
    exercises: Vec<String>,
    agents: Vec<String>,
}

#[derive(Deserialize)]
struct Phone {
    on: bool,
    awake: bool,
}

#[derive(Deserialize)]
struct TryTool {
    tool: crate::config::Extra,
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

#[derive(Deserialize)]
struct Sound {
    /// Base64 of 16 kHz mono PCM16; none to only get ready.
    sound: Option<String>,
}

#[derive(Deserialize)]
struct Send {
    id: String,
    text: String,
    #[serde(default)]
    pictures: Vec<String>,
    /// Their numbers in Conduit.
    #[serde(default)]
    files: Vec<i64>,
}

#[derive(Deserialize)]
struct AskChat {
    /// The chat that is asked.
    other: String,
    #[serde(flatten)]
    send: Send,
}

#[derive(Deserialize)]
struct Part {
    key: String,
    /// Base64.
    data: String,
    at: u64,
}

/// A file of a message being written.
#[derive(Deserialize)]
struct Upload {
    id: String,
    key: String,
    #[serde(default)]
    name: String,
    file: Option<i64>,
}

#[derive(Deserialize)]
struct Keep {
    id: String,
    item: String,
    file: i64,
}

#[derive(Deserialize)]
struct Decide {
    id: String,
    approval: String,
    allow: bool,
    #[serde(default)]
    remember: bool,
}

#[derive(Deserialize)]
struct Picture {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Settle {
    id: String,
    item: String,
    take: bool,
}

#[derive(Deserialize)]
struct Undo {
    id: String,
    item: String,
}

fn read<T: DeserializeOwned>(args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(|e| e.to_string())
}

async fn blocking<T: std::marker::Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + std::marker::Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

pub async fn call(runtime: &Arc<Runtime>, name: &str, args: Value) -> Result<Value, String> {
    match name {
        "agents" => {
            let agents = runtime.agents().await;
            Ok(agents
                .into_iter()
                .map(|(a, installed)| {
                    json!({ "id": a.id, "name": a.name, "installed": installed,
                    "offline": a.kind == AgentKind::Local, "sees": runtime.sees(&a), "could_see": crate::runtime::eyes::could_see(&a), "leads": !a.kind.own() })
                })
                .collect())
        }
        "chats" => Ok(json!(runtime.chats()?)),
        "create" => {
            let Create { project, agent } = read(args)?;
            Ok(json!(runtime.create(&project, &agent)?))
        }
        "open" => {
            let Snapshot { n, chat, items, running } = runtime.snapshot(&read::<Id>(args)?.id)?;
            let (access, _) = runtime.access(&chat.project)?;
            // the steps of a helper that is done are asked for when the user opens it
            let mut members = serde_json::Map::new();
            let asked = items.iter().filter_map(|i| i.member.as_ref());
            let asked = asked.filter(|m| m.elsewhere && m.status == ToolStatus::Running);
            let asked: Vec<String> = asked.map(|m| m.chat.clone()).collect();
            for id in runtime.members(&chat.id)?.into_iter().chain(asked) {
                // taken after the chat's own: each says itself which notices it holds
                let Snapshot { n, items, running, .. } = runtime.snapshot(&id)?;
                if running {
                    members.insert(id, json!({ "n": n, "items": items, "running": running }));
                }
            }
            Ok(json!({ "n": n, "chat": chat, "items": items, "running": running, "access": access,
                "members": members }))
        }
        // pressed by the user; a page of the web only, never a file or another program
        "open_page" => {
            let page = reqwest::Url::parse(&read::<Text>(args)?.text).map_err(|e| e.to_string())?;
            if !matches!(page.scheme(), "http" | "https") {
                return Err("not a page of the web".into());
            }
            let opened = tokio::process::Command::new("/usr/bin/open").arg(page.as_str()).status();
            opened.await.map(|_| Value::Null).map_err(|e| e.to_string())
        }
        "rename" => {
            let Key { id, text } = read(args)?;
            runtime.rename(&id, &text).map(|()| Value::Null)
        }
        "delete" => runtime.delete(&read::<Id>(args)?.id).map(|()| Value::Null),
        "folders" => Ok(json!(runtime.folders()?)),
        "set_folder" => {
            let FolderAccess { path, access } = read(args)?;
            runtime.set_folder(&path, access)?;
            Ok(json!(runtime.folders()?))
        }
        "activity" => Ok(json!(runtime.activity(&read::<Words>(args)?.words)?)),
        "switch" => {
            let Switch { id, agent } = read(args)?;
            runtime.switch(&id, &agent).map(|()| Value::Null)
        }
        "team" => {
            let Team { id, team } = read(args)?;
            runtime.set_team(&id, &team).map(|()| Value::Null)
        }
        "rules" => Ok(json!(runtime.rules()?)),
        "set_rules" => {
            let Rules { rules } = read(args)?;
            Ok(json!(runtime.set_rules(rules)?))
        }
        "commands" => Ok(json!(runtime.commands()?)),
        "set_commands" => Ok(json!(runtime.set_commands(read::<Commands>(args)?.commands)?)),
        "config" => Ok(json!(*runtime.config())),
        "set_config" => Ok(json!(*runtime.set_config(read::<Settings>(args)?.config)?)),
        "usage" => {
            runtime.ask_plans();
            Ok(json!(runtime.overview(read::<Days>(args)?.days)?))
        }
        "search_web" => runtime.search_web(&read::<Words>(args)?.words).await,
        "search" => Ok(json!(runtime.search(&read::<Words>(args)?.words)?)),
        "plans" => Ok(json!(runtime.plans()?)),
        "set_plans" => Ok(json!(runtime.set_plans(read::<Plans>(args)?.plans)?)),
        "teams" => Ok(json!(runtime.teams()?)),
        "set_teams" => Ok(json!(runtime.set_teams(read::<Teams>(args)?.teams)?)),
        "create_with" => {
            let CreateWith { project, team } = read(args)?;
            Ok(json!(runtime.create_with(&project, &team)?))
        }
        "watches" => Ok(json!(runtime.watched()?)),
        "set_watches" => {
            runtime.set_watches(read::<Watches>(args)?.watches)?;
            Ok(json!(runtime.watched()?))
        }
        "try_watch" => {
            let Try { url, connection } = read(args)?;
            Ok(json!(runtime.try_watch(&url, &connection).await?))
        }
        "look_now" => runtime.look_now(&read::<Id>(args)?.id).map(|()| Value::Null),
        "found" => {
            let Found { id, words } = read(args)?;
            Ok(json!(runtime.found(&id, &words)?))
        }
        "connections" => {
            Ok(json!({ "connections": runtime.connections()?, "keys": runtime.with_key()? }))
        }
        "set_connections" => {
            runtime.set_connections(read::<Connections>(args)?.connections)?;
            Ok(json!({ "connections": runtime.connections()?, "keys": runtime.with_key()? }))
        }
        "set_key" => {
            let Key { id, text } = read(args)?;
            runtime.set_key(&id, &text)?;
            Ok(json!(runtime.with_key()?))
        }
        "agent_keys" => Ok(json!(runtime.agents_with_key())),
        "set_agent_key" => {
            let Key { id, text } = read(args)?;
            runtime.set_key(&format!("agent-{id}"), &text)?;
            Ok(json!(runtime.agents_with_key()))
        }
        "sends" => Ok(json!(runtime.sends(&read::<Id>(args)?.id)?)),
        "lessons" => {
            let with_verdict = |lesson: &Lesson| {
                let mut one = json!(lesson);
                one["verdict"] = json!(teach::verdict(lesson).err());
                one
            };
            let lessons: Vec<Value> = runtime.lessons()?.iter().map(with_verdict).collect();
            Ok(
                json!({ "lessons": lessons, "testing": runtime.testing(), "running": runtime.exam() }),
            )
        }
        "propose" => {
            let Propose { agent, role, why } = read(args)?;
            runtime.propose(&agent, None, &role, &why).map(|()| Value::Null)
        }
        "edit_lesson" => {
            let Key { id, text } = read(args)?;
            runtime.edit_lesson(&id, &text).map(|()| Value::Null)
        }
        "test_lesson" => {
            let Test { id, exercises, rounds } = read(args)?;
            runtime.test_lesson(&id, &exercises, rounds).await.map(|()| Value::Null)
        }
        "take_lesson" => runtime.take_lesson(&read::<Id>(args)?.id).map(|()| Value::Null),
        "take_back_lesson" => runtime.take_back_lesson(&read::<Id>(args)?.id).map(|()| Value::Null),
        "drop_lesson" => runtime.drop_lesson(&read::<Id>(args)?.id).map(|()| Value::Null),
        "studio" => Ok(json!(runtime.studio()?)),
        "studio_do" => runtime.studio_do(read(args)?).await,
        "studio_about" => runtime.studio_about(&read::<Text>(args)?.text).await,
        "studio_log" => Ok(json!(runtime.studio_log(&read::<Id>(args)?.id)?)),
        "studio_answers" => Ok(json!(runtime.studio_answers(&read::<Id>(args)?.id)?)),
        "exam" => Ok(json!({ "exercises": runtime.exercises()?, "attempts": runtime.attempts()?,
            "running": runtime.exam() })),
        "set_exercises" => Ok(json!(runtime.set_exercises(read::<Exercises>(args)?.exercises)?)),
        "start_exam" => {
            let Exam { exercises, agents } = read(args)?;
            runtime.start_exam(&exercises, &agents).await.map(|()| Value::Null)
        }
        "stop_exam" => {
            runtime.stop_exam();
            Ok(Value::Null)
        }
        "now" => Ok(json!(runtime.at_work()?)),
        "machine" => {
            let runtime = runtime.clone();
            Ok(json!(blocking(move || runtime.machine()).await?))
        }
        "memory" => Ok(json!(blocking(crate::runtime::machine::memory_now).await?)),
        "disk" => {
            let runtime = runtime.clone();
            Ok(json!(blocking(move || runtime.disk()).await?))
        }
        "look_at_disk" => {
            runtime.look_at_disk();
            Ok(Value::Null)
        }
        "show_place" => {
            runtime.show_place(&read::<Id>(args)?.id)?;
            Ok(Value::Null)
        }
        "free_memory" => Ok(json!(runtime.free_memory())),
        "conduit" => Ok(json!(runtime.conduit().await)),
        "try_tool" => Ok(json!(runtime.try_extra(&read::<TryTool>(args)?.tool).await?)),
        "set_conduit_key" => {
            runtime.set_conduit_key(&read::<Text>(args)?.text)?;
            Ok(json!(runtime.conduit().await))
        }
        "phone" => Ok(json!(runtime.phone_state().await?)),
        "set_phone" => {
            let Phone { on, awake } = read(args)?;
            runtime.set_phone(on, awake).await?;
            Ok(json!(runtime.phone_state().await?))
        }
        "pair_phone" => Ok(json!(runtime.pair_phone().await?)),
        "forget_phone" => runtime.forget_phone(&read::<Id>(args)?.id).map(|()| Value::Null),
        "voice" => Ok(json!(runtime.voice())),
        "set_up_eyes" => runtime.set_up_eyes().await.map(|()| Value::Null),
        "set_up_voice" => {
            runtime.set_up_voice();
            Ok(json!(runtime.voice()))
        }
        "readers" => Ok(json!(runtime.readers().await?)),
        "speak" => runtime.speak(&read::<Text>(args)?.text).await.map(|()| Value::Null),
        "hush" => {
            runtime.hush();
            Ok(Value::Null)
        }
        "hear" => Ok(json!(runtime.hear(read::<Sound>(args)?.sound.as_deref()).await?)),
        "discuss" => {
            let Send { id, text, pictures, files } = read(args)?;
            runtime.discuss_all(&id, &text, &pictures, &files).await.map(|()| Value::Null)
        }
        "ask_chat" => {
            let AskChat { other, send: Send { id, text, pictures, files } } = read(args)?;
            runtime.ask_chat(&id, &other, &text, &pictures, &files).await.map(|()| Value::Null)
        }
        "send" => {
            let Send { id, text, pictures, files } = read(args)?;
            runtime.send_all(&id, &text, &pictures, &files).await.map(|()| Value::Null)
        }
        "file_part" => {
            let Part { key, data, at } = read(args)?;
            runtime.take_part(&key, &data, at).map(|()| Value::Null)
        }
        "file_state" => {
            let Upload { id, key, name, file } = read(args)?;
            Ok(json!(runtime.given(&id, &key, &name, file).await?))
        }
        "file_drop" => {
            let Upload { id, key, file, .. } = read(args)?;
            runtime.drop_file(&id, &key, file).await.map(|()| Value::Null)
        }
        "file_keep" => {
            let Keep { id, item, file } = read(args)?;
            runtime.keep_file(&id, &item, file).await.map(|()| Value::Null)
        }
        "picture" => {
            let Picture { id, name } = read(args)?;
            Ok(json!(runtime.picture(&id, &name)?))
        }
        "decide" => {
            let Decide { id, approval, allow, remember } = read(args)?;
            runtime.decide_here(&id, &approval, allow, remember).map(|()| Value::Null)
        }
        "settle" => {
            let Settle { id, item, take } = read(args)?;
            Ok(json!(runtime.settle(&id, &item, take, "You").await?))
        }
        "undo" => {
            let Undo { id, item } = read(args)?;
            Ok(json!(runtime.undo(&id, &item, "You").await?))
        }
        "stop" => {
            runtime.stop(&read::<Id>(args)?.id);
            Ok(Value::Null)
        }
        _ => Err(format!("unknown call: {name}")),
    }
}
