//! Every call the interface can make, in one place: the app and the test server share it.

use std::sync::Arc;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::commands::Command;
use crate::config::{AgentKind, Config};
use crate::exercises::Exercise;
use crate::rules::Rule;
use crate::runtime::Runtime;
use crate::runtime::desk::Access;
use crate::schedule::Plan;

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
                    "offline": a.kind == AgentKind::Local })
                })
                .collect())
        }
        "chats" => Ok(json!(runtime.chats()?)),
        "create" => {
            let Create { project, agent } = read(args)?;
            Ok(json!(runtime.create(&project, &agent)?))
        }
        "open" => {
            let (chat, items, running) = runtime.open(&read::<Id>(args)?.id)?;
            let (access, _) = runtime.access(&chat.project)?;
            // the steps of a helper that is done are asked for when the user opens it
            let mut members = serde_json::Map::new();
            for id in runtime.members(&chat.id)? {
                let (_, items, running) = runtime.open(&id)?;
                if running {
                    members.insert(id, json!({ "items": items, "running": running }));
                }
            }
            Ok(json!({ "chat": chat, "items": items, "running": running, "access": access,
                "members": members }))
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
        "search" => Ok(json!(runtime.search(&read::<Words>(args)?.words)?)),
        "plans" => Ok(json!(runtime.plans()?)),
        "set_plans" => Ok(json!(runtime.set_plans(read::<Plans>(args)?.plans)?)),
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
        "free_memory" => Ok(json!(runtime.free_memory())),
        "conduit" => Ok(json!(runtime.conduit().await)),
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
            let Send { id, text, pictures } = read(args)?;
            runtime.discuss(&id, &text, &pictures).map(|()| Value::Null)
        }
        "send" => {
            let Send { id, text, pictures } = read(args)?;
            runtime.send_with(&id, &text, &pictures).map(|()| Value::Null)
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
        "stop" => {
            runtime.stop(&read::<Id>(args)?.id);
            Ok(Value::Null)
        }
        _ => Err(format!("unknown call: {name}")),
    }
}
