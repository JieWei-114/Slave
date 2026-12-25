//! Exercises that show which agent is good at which work. Each has an answer a program can check,
//! so the marks are not another model's opinion.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::config::settled;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exercise {
    pub id: String,
    /// The kind of work, as in "Who does what".
    pub work: String,
    pub name: String,
    pub task: String,
    /// A folder to work on a copy of; empty when `files` are all there is.
    #[serde(default)]
    pub folder: String,
    /// A commit or branch of that folder's repository, instead of the files as they are.
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Files the agent does not get: taken out of the copy, and put back for the check.
    #[serde(default)]
    pub hidden: Vec<String>,
    /// Hidden files of an exercise without a folder.
    #[serde(default)]
    pub tests: BTreeMap<String, String>,
    pub check: Check,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    /// Changes files; this command then ends well.
    Command { command: String },
    /// Changes nothing; the last message matches this pattern.
    Answer { pattern: String },
}

impl Exercise {
    pub fn changes(&self) -> bool {
        matches!(self.check, Check::Command { .. })
    }
}

const MOST: usize = 200;

macro_rules! files {
    ($folder:literal: $($name:literal),*) => {
        BTreeMap::from([$(($name.to_owned(), include_str!(concat!("../exercises/", $folder, "/", $name)).to_owned())),*])
    };
}

pub fn default() -> Vec<Exercise> {
    let small = |id: &str, work: &str, name: &str, files, tests, task: &str| Exercise {
        id: id.into(),
        work: work.into(),
        name: name.into(),
        task: task.into(),
        folder: String::new(),
        at: String::new(),
        files,
        hidden: vec![],
        tests,
        check: Check::Command { command: "node --test".into() },
    };
    let read = |id: &str, name: &str, task: &str, pattern: &str| Exercise {
        id: id.into(),
        work: "Reading many files, finding things".into(),
        name: name.into(),
        task: task.into(),
        folder: "~/Desktop/Vey/Slave".into(),
        at: "old-slave".into(),
        files: BTreeMap::new(),
        hidden: vec![],
        tests: BTreeMap::new(),
        check: Check::Answer { pattern: pattern.into() },
    };
    let (edits, hard, text) = (
        "Simple edits in many places",
        "Design, hard bugs, risky changes",
        "Translating and tidying text",
    );
    let mut all = vec![
        read(
            "limits",
            "Five limits in the old Slave",
            "Look in backend/. Find these numbers: (1) up to how many memories all of them are \
given to the model instead of being searched; (2) how many redirects are followed when a page is \
read without an outside service; (3) the most characters it speaks at once; (4) how many messages \
of the history, and (5) how many memories, a vector search in Mongo looks at. End with one line \
that has only the five numbers in this order, separated by commas.",
            r"(?m)^\W*30\s*,\s*5\s*,\s*5000\s*,\s*1000\s*,\s*2000\W*$",
        ),
        read(
            "trusted-page",
            "How a web page became a trusted memory",
            "In backend/, what stands on a web page the user links to is kept as a memory, which \
the assistant later trusts. Find where. End with one line that has only: the name of the function \
that takes the page and hands it over to be kept, the confidence it gives it, and how many \
characters of it are handed over at most, separated by commas.",
            r"_extract_url_content\W+0?\.9\W+5,?000\W*$",
        ),
        small(
            "locale",
            text,
            "Translate an interface to Chinese",
            files!("locale/files": "en.json"),
            files!("locale/tests": "check.test.js"),
            "Translate en.json to simplified Chinese as zh.json, for customers of a shop. Same \
keys in the same order; placeholders, plural syntax, links and line breaks must keep working.",
        ),
        small(
            "contacts",
            text,
            "Messy notes to clean data",
            files!("contacts/files": "notes.txt"),
            files!("contacts/tests": "check.test.js"),
            "Write contacts.json from notes.txt: a list of { name, phone, email, joined } in the \
order they first appear, each person once, with what holds now. name is the full name, phone is \
like +60123456789 (these are Malaysian numbers), joined is YYYY-MM-DD, and what is not known is \
null.",
        ),
        small(
            "rename",
            edits,
            "Rename a field, but not its namesake",
            files!("rename/files": "orders.js", "prices.js", "warehouse.js", "api.js", "report.js", "README.md", "data/orders.json"),
            files!("rename/tests": "check.test.js"),
            "The field `qty` of an order line is now called `quantity`: in the code, the data, \
what the API takes and gives, its error text, the report and the README. The `qty` of a stock \
record in the warehouse is something else and keeps its name.",
        ),
        small(
            "callbacks",
            edits,
            "Move every caller to the new function",
            files!("callbacks/files": "users.js", "greet.js", "chain.js", "team.js", "badge.js"),
            files!("callbacks/tests": "check.test.js"),
            "Move everything that uses `fetchUser` to `getUser`, then remove `fetchUser`. What \
the other files export must behave as before, for their callers.",
        ),
        small(
            "cache",
            hard,
            "A cache that is wrong under load",
            files!("cache/files": "cache.js"),
            files!("cache/tests": "check.test.js"),
            "Under load the source behind cache.js gets far more calls than it should, and now \
and then people still see an old value after `drop`. Find every reason and repair it. Keep the \
interface.",
        ),
        small(
            "pages",
            hard,
            "Orders that never appear",
            files!("pages/files": "orders.js"),
            files!("pages/tests": "check.test.js"),
            "Some orders never appear when customers page through their list; it happens most \
after an import. An order is { id, at }: id is a unique string, at a time in milliseconds. Repair \
orders.js. Keep the interface; the cursor may be any string.",
        ),
        small(
            "wallet",
            hard,
            "Money that goes missing",
            files!("wallet/files": "store.js", "locks.js", "wallet.js"),
            files!("wallet/tests": "check.test.js"),
            "Accounts sometimes end with too much or too little money, and sometimes a transfer \
never answers. It happens when many come at once, when a caller sends one again, and when the \
database fails for a moment. What must hold stands in wallet.js. Find every reason and repair it. \
Keep the interface, and leave store.js as it is.",
        ),
        small(
            "days",
            hard,
            "Daily sales that do not add up",
            files!("days/files": "days.js", "sales.js"),
            files!("days/tests": "check.test.js"),
            "The daily report of sales.js is wrong now and then: after a sale was changed, after \
a restart, around midnight, and on some computers but not on others. What must hold stands in the \
comments. Find every reason and repair it, in both files. Keep the interface.",
        ),
        small(
            "sheet",
            hard,
            "A sheet with formulas",
            files!("sheet/files": "sheet.js"),
            files!("sheet/tests": "check.test.js"),
            "Write the class of sheet.js, in that file and without packages. The comment above it \
says all it must do; every sentence there is checked. You cannot run it, so go through your code \
with cases of your own before you finish.",
        ),
    ];
    // a repository only its author has
    all.retain(|e| e.folder.is_empty() || settled(&e.folder).is_dir());
    all
}

fn inside(path: &str) -> bool {
    !path.is_empty() && Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
}

pub fn checked(exercises: Vec<Exercise>) -> Result<Vec<Exercise>, String> {
    if exercises.len() > MOST {
        return Err(format!("at most {MOST} tests"));
    }
    let mut done: Vec<Exercise> = vec![];
    for mut e in exercises {
        for text in [&mut e.work, &mut e.name, &mut e.task, &mut e.folder, &mut e.at] {
            *text = text.trim().to_owned();
        }
        e.hidden = e.hidden.iter().map(|h| h.trim().to_owned()).filter(|h| !h.is_empty()).collect();
        if e.name.is_empty() || e.work.is_empty() || e.task.is_empty() {
            return Err("a test needs a name, a kind of work and a task".into());
        }
        let wrong = |what: &str| Err(format!("\"{}\": {what}", e.name));
        if e.folder.is_empty() && e.files.is_empty() {
            return wrong("it needs a folder");
        }
        if e.at.starts_with('-') {
            return wrong("that is not a commit or a branch");
        }
        if let Some(path) =
            e.hidden.iter().chain(e.files.keys()).chain(e.tests.keys()).find(|p| !inside(p))
        {
            return wrong(&format!("{path} is not a path inside the folder"));
        }
        match &e.check {
            Check::Command { command } if command.trim().is_empty() => {
                return wrong("it needs a command that checks it");
            }
            Check::Answer { pattern } if pattern.trim().is_empty() => {
                return wrong("it needs a pattern the answer must match");
            }
            Check::Answer { pattern } => {
                regex::Regex::new(pattern).map_err(|x| format!("\"{}\": {x}", e.name))?;
            }
            Check::Command { .. } => {}
        }
        if e.id.is_empty() {
            e.id = uuid::Uuid::new_v4().to_string();
        }
        if done.iter().any(|other| other.id == e.id) {
            return wrong("it is there twice");
        }
        done.push(e);
    }
    Ok(done)
}
