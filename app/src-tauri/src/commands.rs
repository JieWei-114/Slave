//! Messages the user sends often, under a short name: `/review` in the composer.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    pub text: String,
}

/// What the interface does by itself; a message cannot take these names.
const OWN: [&str; 15] = [
    "new",
    "discuss",
    "schedule",
    "activity",
    "guide",
    "settings",
    "agents",
    "folders",
    "rules",
    "exercises",
    "usage",
    "resources",
    "conduit",
    "voice",
    "phone",
];
const MOST: usize = 50;

pub fn default() -> Vec<Command> {
    [
        ("review", "检查还没 commit 的改动：找会出错的地方，不谈风格。每个问题写出文件和行号、什么情况下会发生、怎么证明。不要改文件。"),
        ("explain", "用简单的中文解释：它做什么、为什么这样写、改它要小心什么。附上文件和行号。"),
        ("test", "跑这个项目的测试。有失败就找出根本原因再修，不要为了通过而改测试。"),
        ("plan", "先不要改文件。看完相关代码后给我计划：要改哪里、顺序、风险、怎么验证。"),
    ]
    .map(|(name, text)| Command { name: name.into(), text: text.into() })
    .into()
}

pub fn checked(commands: Vec<Command>) -> Result<Vec<Command>, String> {
    if commands.len() > MOST {
        return Err(format!("at most {MOST} commands"));
    }
    let mut done: Vec<Command> = vec![];
    for command in commands {
        let name = command.name.trim().trim_start_matches('/').to_lowercase();
        let text = command.text.trim().to_owned();
        if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c == '/') {
            return Err("a command needs a name of one word".into());
        }
        if OWN.contains(&name.as_str()) {
            return Err(format!("/{name} is one of Slave's own"));
        }
        if text.is_empty() {
            return Err(format!("/{name} says nothing"));
        }
        if done.iter().any(|other| other.name == name) {
            return Err(format!("/{name} is there twice"));
        }
        done.push(Command { name, text });
    }
    Ok(done)
}
