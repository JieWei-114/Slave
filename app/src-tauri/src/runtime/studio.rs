//! The model studio: open models are downloaded, grown, trained, taught by others and examined, on
//! this machine. The work itself is done by `studio/studio.py`, one job at a time and a process
//! each, off the network but for downloads; here is what there is, and what was done to it.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, mpsc};

use super::push::News;
use super::voice::run;
use super::{Event, Runtime, end, find, lock, now};
use crate::config::{Agent, AgentKind, Config};
use crate::{lock as sandbox, model};

const STUDIO: &str = include_str!("../../studio/studio.py");
const GROWN: &str = include_str!("../../studio/grown.py");
/// Changing it sets the programs up again.
const PROGRAMS: &str = "mlx-lm==0.32.2";
const MOST_TEXT: usize = 100 << 20;
/// In a run's folder: the checkpoints after the one it goes on from, until there is a new one.
const GIVEN_UP: &str = "given-up";
/// How likely luck alone may be to make such a difference, for it to count.
const LUCK: f64 = 0.01;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// A name on Hugging Face, or a folder.
    pub source: String,
    pub at: i64,
    #[serde(flatten)]
    pub how: How,
    /// Its shape, as the program reads it.
    #[serde(default)]
    pub about: Value,
    /// What a set of examples loses without each layer, when that was looked at.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub weighed: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum How {
    /// Its files are the user's own, or in the cache that others use too.
    Given,
    /// `same`: how far its answers were from those of `from` before it was trained.
    Grown {
        from: String,
        plan: Value,
        same: Value,
    },
    /// Made smaller. `same`: what it lost by that, at examples that had no say in what went.
    Shrunk {
        from: String,
        plan: Value,
        same: Value,
    },
    Trained {
        from: String,
        run: String,
        step: u64,
        same: Value,
    },
}

impl Model {
    fn new(id: String, name: String, source: String, how: How) -> Self {
        Self { id, name, source, at: now(), how, about: Value::Null, weighed: Value::Null }
    }

    fn from(&self) -> Option<&str> {
        match &self.how {
            How::Given => None,
            How::Grown { from, .. } | How::Shrunk { from, .. } | How::Trained { from, .. } => {
                Some(from)
            }
        }
    }

    /// Where its files are. The very version that was looked at: a name on Hugging Face may mean a
    /// newer one tomorrow, and what was trained fits only the weights it was trained on.
    fn at(&self) -> &str {
        let seen = self.about["path"].as_str().filter(|_| self.how == How::Given);
        seen.unwrap_or(&self.source)
    }

    /// What an agent talks to.
    fn is(&self, model: Option<&str>) -> bool {
        model.is_some_and(|m| m == self.at() || m == self.source)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetKind {
    /// Each with the answers that are right: for exams, and to make examples of.
    Questions,
    /// What a model learns from.
    Examples,
}

/// Never changed once it is there: what was done with it can be done again.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Set {
    pub id: String,
    pub name: String,
    pub kind: SetKind,
    pub at: i64,
    pub count: u64,
    /// Of the examples: how many are held back, to see how it does at what it did not learn from.
    pub held: u64,
    /// Where it is from, in words.
    pub about: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Stopped,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Begin {
    pub run: String,
    pub step: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub name: String,
    pub model: String,
    pub set: String,
    pub at: i64,
    /// Every setting, as the user gave it.
    pub spec: Value,
    /// It took its first weights from a checkpoint of another run.
    pub begin: Option<Begin>,
    pub state: State,
    #[serde(default)]
    pub problem: String,
    #[serde(default)]
    pub step: u64,
    /// Where it did best at what it did not learn from.
    #[serde(default)]
    pub best: Value,
    /// Its checkpoints.
    #[serde(default)]
    pub saved: Vec<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Exam {
    pub id: String,
    pub model: String,
    pub set: String,
    pub prompt: String,
    pub with_facts: bool,
    pub at: i64,
    pub right: u64,
    pub wrong: u64,
    /// It said that it does not know.
    pub unknown: u64,
    /// The question holds its answer, so repeating it looks right.
    pub doubtful: u64,
    /// The model learned from this question, so its answer tells nothing.
    #[serde(default)]
    pub seen: u64,
    /// One letter a question: r, w, u or s; a capital for a doubtful one.
    pub marks: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct All {
    models: Vec<Model>,
    sets: Vec<Set>,
    runs: Vec<Run>,
    exams: Vec<Exam>,
}

impl All {
    /// A name for a new model: two with the same one could not be told apart.
    fn new_name(&self, name: &str) -> Result<String, String> {
        let name = named(name)?;
        if self.models.iter().any(|m| m.name == name) {
            return Err(format!("there is a model called {name} already"));
        }
        Ok(name)
    }

    fn model(&self, id: &str) -> Result<&Model, String> {
        self.models.iter().find(|m| m.id == id).ok_or_else(|| "this model is not there".into())
    }

    fn set(&self, id: &str, kind: SetKind) -> Result<&Set, String> {
        let set = self.sets.iter().find(|s| s.id == id && s.kind == kind);
        set.ok_or_else(|| "pick a set of the right kind".into())
    }

    fn run(&self, id: &str) -> Result<&Run, String> {
        self.runs.iter().find(|r| r.id == id).ok_or_else(|| "this run is not there".into())
    }
}

/// A smaller model may lose so many points a question, seen at no fewer questions than this.
const MAY_LOSE: f64 = 0.04;
const ENOUGH: usize = 50;

/// Two models at the same questions, asked in the same way.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Compared {
    /// The model it came from.
    pub with: String,
    /// The questions that tell something.
    pub asked: usize,
    /// Points a question: one for a right answer, minus one for a wrong one, none for a "don't know".
    pub gain: f64,
    pub sure: bool,
}

/// Each sitting: the questions' set, the marks before and after. What was asked in several ways is
/// still one question, so asking again until it looks good gains nothing.
fn compare(sittings: &[(&str, &str, &str)]) -> (usize, f64, bool) {
    let points = |mark| match mark {
        b'r' => Some(1),
        b'w' => Some(-1),
        b'u' => Some(0),
        _ => None,
    };
    let mut each: HashMap<(&str, usize), i64> = HashMap::new();
    let mut asked = 0;
    for (set, before, after) in sittings {
        for (n, (b, a)) in before.bytes().zip(after.bytes()).enumerate() {
            if let (Some(b), Some(a)) = (points(b), points(a)) {
                *each.entry((set, n)).or_default() += a - b;
                asked += 1;
            }
        }
    }
    let sum: i64 = each.values().sum();
    let gain = sum as f64 / f64::from(asked.max(1));
    let changed: Vec<i64> = each.values().map(|d| d.abs()).filter(|d| *d > 0).collect();
    (each.len(), gain, luck(&changed, sum.abs()) <= LUCK)
}

/// How likely these changes come to at least this sum if each were for the better or the worse by
/// the toss of a coin.
fn luck(changes: &[i64], sum: i64) -> f64 {
    if changes.is_empty() {
        return 1.0;
    }
    if changes.len() > 200 {
        // so many come close to the bell curve; this bound of its tail is never too small
        let spread = changes.iter().map(|d| (d * d) as f64).sum::<f64>().sqrt();
        return (-(sum as f64 / spread).powi(2) / 2.0).exp();
    }
    let most: i64 = changes.iter().sum();
    let mut chance = vec![0.0; (2 * most + 1) as usize];
    chance[most as usize] = 1.0;
    for d in changes {
        let d = *d as usize;
        let at = |n: Option<usize>| n.and_then(|n| chance.get(n)).copied().unwrap_or(0.0);
        chance =
            (0..chance.len()).map(|n| (at(n.checked_sub(d)) + at(Some(n + d))) / 2.0).collect();
    }
    chance[(most + sum) as usize..].iter().sum()
}

/// What the user can have done.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Do {
    SetUp,
    /// From Hugging Face, this very version.
    Fetch {
        model: String,
        revision: String,
    },
    /// One that is on this machine already: a folder, or in the cache.
    Add {
        model: String,
    },
    Remove {
        what: What,
        id: String,
    },
    Grow {
        model: String,
        name: String,
        plan: Value,
    },
    /// What goes on in it while it reads this text, with layers and heads turned up or down.
    Inside {
        model: String,
        text: String,
        talk: bool,
        #[serde(default)]
        changes: Value,
    },
    /// Which layers and experts these examples need.
    Weigh {
        model: String,
        set: String,
    },
    /// A smaller model of this one: what the examples need least goes.
    Shrink {
        model: String,
        set: String,
        name: String,
        plan: Value,
    },
    Import {
        name: String,
        kind: SetKind,
        text: String,
    },
    /// Examples of what this model knows, and of saying so when it does not.
    Sort {
        model: String,
        set: String,
        name: String,
        options: Value,
    },
    /// Examples written by this model, for another to learn from.
    Write {
        model: String,
        set: String,
        name: String,
        options: Value,
    },
    /// `test`: two steps only, to see what it takes.
    Train {
        name: String,
        model: String,
        set: String,
        spec: Value,
        begin: Option<Begin>,
        #[serde(default)]
        test: bool,
    },
    /// Goes on from a checkpoint of this run, up to so many steps.
    GoOn {
        run: String,
        step: u64,
        steps: u64,
    },
    /// While it trains.
    Tell {
        order: Value,
    },
    /// Training keeps what it has first; `now` does not wait for that.
    Stop {
        #[serde(default)]
        now: bool,
    },
    /// `bits`: of the parts that learned through LoRA in a quantized model.
    Bake {
        run: String,
        step: u64,
        name: String,
        bits: u8,
    },
    Exam {
        models: Vec<String>,
        set: String,
        prompt: String,
        with_facts: bool,
    },
    /// As one of the agents.
    Use {
        model: String,
        name: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Model,
    Set,
    Run,
    Exam,
}

struct Job {
    kind: &'static str,
    /// What it is about: the run, or a name to show.
    about: String,
    orders: mpsc::UnboundedSender<Value>,
    end: Notify,
    ended: AtomicBool,
    progress: Mutex<Value>,
}

#[derive(Default)]
pub(super) struct Studio {
    job: Mutex<Option<Arc<Job>>>,
    /// Held while what there is is read and written.
    keeping: Mutex<()>,
    step: Mutex<Option<&'static str>>,
    /// Why the last job came to nothing.
    problem: Mutex<String>,
    /// What the last test or look found.
    found: Mutex<Value>,
}

fn named(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("give it a name of at most 100 characters".into());
    }
    Ok(name.into())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// How many lines, if each is what this kind of set holds.
fn count(kind: SetKind, text: &str) -> Result<u64, String> {
    let mut lines = 0;
    for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let wrong = |what: &str| format!("line {}: {what}", n + 1);
        let one: Value = serde_json::from_str(line).map_err(|e| wrong(&e.to_string()))?;
        let has = |name: &str| one[name].as_str().is_some_and(|t| !t.trim().is_empty());
        let good = match kind {
            SetKind::Questions => {
                let answers = one["answers"].as_array();
                has("question")
                    && answers.is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
            }
            SetKind::Examples => {
                let messages = one["messages"].as_array();
                let whole = |m: &Value| m["role"].is_string() && m["content"].is_string();
                has("text")
                    || (has("prompt") && has("completion"))
                    || messages.is_some_and(|m| m.len() > 1 && m.iter().all(whole))
            }
        };
        if !good {
            return Err(wrong(match kind {
                SetKind::Questions => r#"it has to be {"question": "…", "answers": ["…"]}"#,
                SetKind::Examples => {
                    r#"it has to be {"messages": […]}, {"prompt": "…", "completion": "…"} or {"text": "…"}"#
                }
            }));
        }
        lines += 1;
    }
    if lines == 0 {
        return Err("there is nothing in it".into());
    }
    Ok(lines)
}

/// What an example asks, however it is written: letter case and spaces make no other question.
fn asks(line: &str) -> String {
    let one: Value = serde_json::from_str(line).unwrap_or_default();
    let mut asked: Vec<&str> = vec![];
    if let Some(messages) = one["messages"].as_array() {
        // all but the last answer: of a longer talk, only the same talk is the same question
        let last = messages.iter().rposition(|m| m["role"] == "assistant");
        let before = &messages[..last.filter(|at| *at > 0).unwrap_or(messages.len())];
        asked.extend(before.iter().filter_map(|m| m["content"].as_str()));
    } else {
        asked.extend(one["prompt"].as_str().or(one["text"].as_str()));
    }
    if asked.is_empty() {
        asked.push(line);
    }
    let words = |text: &&str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    asked.iter().map(words).collect::<Vec<_>>().join("\n")
}

/// Every tenth is held back, at most 200: spread over the whole, whatever its order. Of those that
/// ask the same only the first counts: what was learned must not be what it is tested with.
fn split(text: &str) -> (String, String, u64) {
    let mut seen = HashSet::new();
    let lines = text.lines().filter(|l| !l.trim().is_empty() && seen.insert(asks(l)));
    let lines: Vec<&str> = lines.collect();
    let every = (lines.len() / 200).max(10);
    let (mut data, mut held, mut n) = (String::new(), String::new(), 0);
    for (at, line) in lines.iter().enumerate() {
        let to = if at % every == every - 1 {
            n += 1;
            &mut held
        } else {
            &mut data
        };
        to.push_str(line);
        to.push('\n');
    }
    (data, held, n)
}

/// Of a run that went on from an earlier checkpoint: without the steps that were given up.
fn as_it_went(lines: impl Iterator<Item = Value>) -> Vec<Value> {
    let mut all: Vec<Value> = vec![];
    for line in lines {
        if line["kind"] == "begin" {
            let step = line["step"].as_u64().unwrap_or(0);
            all.retain(|l| l["step"].as_u64().unwrap_or(0) <= step);
        }
        all.push(line);
    }
    all
}

impl Runtime {
    fn studio_home(&self) -> PathBuf {
        self.data.join("studio")
    }

    fn studio_python(&self) -> PathBuf {
        self.studio_home().join("env/bin/python")
    }

    fn studio_ready(&self) -> bool {
        let kept = std::fs::read_to_string(self.studio_home().join("programs")).ok();
        kept.as_deref() == Some(PROGRAMS) && self.studio_python().exists()
    }

    fn all(&self) -> Result<All, String> {
        Ok(lock(&self.store).setting("studio")?.unwrap_or_default())
    }

    /// Reads what there is, changes it, and keeps it, with nobody in between.
    fn with_all<T>(&self, change: impl FnOnce(&mut All) -> Result<T, String>) -> Result<T, String> {
        let done = {
            let _one = lock(&self.studio.keeping);
            let mut all = self.all()?;
            let done = change(&mut all)?;
            lock(&self.store).set_setting("studio", &all)?;
            done
        };
        self.tell("", Event::Studio);
        Ok(done)
    }

    fn with_run(&self, id: &str, change: impl FnOnce(&mut Run)) -> Result<(), String> {
        self.with_all(|all| {
            change(all.runs.iter_mut().find(|r| r.id == id).ok_or("this run is not there")?);
            Ok(())
        })
    }

    /// Those that ran when Slave was closed.
    pub(super) fn close_runs(&self) -> Result<(), String> {
        let _ = std::fs::remove_dir_all(self.studio_home().join("jobs"));
        // what was being made then; what is finished has another name
        for kind in ["models", "sets"] {
            let there = std::fs::read_dir(self.studio_home().join(kind));
            for one in there.into_iter().flatten().flatten().map(|e| e.path()) {
                if one.extension().is_some_and(|e| e == "new" || e == "making") {
                    let _ = std::fs::remove_dir_all(one);
                }
            }
        }
        if self.all()?.runs.iter().all(|r| r.state != State::Running) {
            return Ok(());
        }
        self.with_all(|all| {
            for run in all.runs.iter_mut().filter(|r| r.state == State::Running) {
                self.put_back(&run.id);
                run.state = State::Stopped;
                run.problem = "Slave was closed; go on from its last checkpoint".into();
            }
            Ok(())
        })
    }

    pub fn studio(&self) -> Result<Value, String> {
        let mut all = self.all()?;
        for run in &mut all.runs {
            run.saved = self.checkpoints(&run.id);
        }
        let verdicts: serde_json::Map<String, Value> = all
            .models
            .iter()
            .filter(|m| m.from().is_some())
            .map(|m| {
                let judged = judge(&all, m);
                let why = verdict(m, &judged).err();
                (m.id.clone(), json!({ "compared": judged, "why": why }))
            })
            .collect();
        let used: Vec<String> = {
            let config = self.config();
            let of = |m: &&Model| config.agents.iter().any(|a| m.is(a.model.as_deref()));
            all.models.iter().filter(of).map(|m| m.id.clone()).collect()
        };
        let job = lock(&self.studio.job).as_ref().map(|job| {
            json!({ "kind": job.kind, "about": job.about, "progress": *lock(&job.progress),
                "ending": job.ended.load(Ordering::Relaxed) })
        });
        Ok(json!({ "ready": self.studio_ready(), "step": *lock(&self.studio.step),
            "problem": *lock(&self.studio.problem), "found": *lock(&self.studio.found),
            "job": job, "models": all.models, "sets": all.sets, "runs": all.runs,
            "exams": all.exams, "verdicts": verdicts, "used": used,
            "free": model::free().map(|(_, free)| free) }))
    }

    fn checkpoints(&self, run: &str) -> Vec<u64> {
        let entries = std::fs::read_dir(self.run_home(run)).into_iter().flatten().flatten();
        let mut steps: Vec<u64> = entries
            .filter_map(|e| e.file_name().to_str()?.strip_prefix("step-")?.parse().ok())
            .collect();
        steps.sort_unstable();
        steps
    }

    fn run_home(&self, run: &str) -> PathBuf {
        self.studio_home().join("runs").join(run)
    }

    fn checkpoint(&self, run: &str, step: u64) -> Result<PathBuf, String> {
        let at = self.run_home(run).join(format!("step-{step:07}"));
        if at.is_dir() { Ok(at) } else { Err("this checkpoint is not there any more".into()) }
    }

    fn set_file(&self, set: &str, held: bool) -> PathBuf {
        let name = if held { "held.jsonl" } else { "data.jsonl" };
        self.studio_home().join("sets").join(set).join(name)
    }

    /// Everything a run said of itself.
    pub fn studio_log(&self, run: &str) -> Result<Vec<Value>, String> {
        self.all()?.run(run)?;
        let text = std::fs::read_to_string(self.run_home(run).join("log.jsonl"));
        Ok(as_it_went(
            text.unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()),
        ))
    }

    /// Each question of an exam with what was answered.
    pub fn studio_answers(&self, exam: &str) -> Result<Vec<Value>, String> {
        let all = self.all()?;
        let exam = all.exams.iter().find(|e| e.id == exam).ok_or("this exam is not there")?;
        let kept = std::fs::read(self.answers_file(&exam.id)).map_err(|e| e.to_string())?;
        let told: Vec<String> = serde_json::from_slice(&kept).map_err(|e| e.to_string())?;
        let asked = std::fs::read_to_string(self.set_file(&exam.set, false));
        let asked = asked.map_err(|_| "its questions are not there any more")?;
        let asked = asked.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).zip(told);
        Ok(asked
            .zip(exam.marks.chars())
            .map(|((q, told), mark)| {
                json!({ "question": q["question"], "right": q["answers"][0], "told": told,
                    "mark": mark.to_ascii_lowercase().to_string() })
            })
            .collect())
    }

    fn answers_file(&self, exam: &str) -> PathBuf {
        self.studio_home().join("exams").join(format!("{exam}.json"))
    }

    /// What a model on Hugging Face is, before anything is downloaded.
    pub async fn studio_about(self: &Arc<Self>, name: &str) -> Result<Value, String> {
        let name = name.trim();
        let good = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        let parts: Vec<&str> = name.split('/').collect();
        if parts.len() != 2 || parts.iter().any(|p| p.is_empty() || !p.chars().all(good)) {
            return Err("write it as on Hugging Face: who/model".into());
        }
        let hold = self.take_studio("about", name)?;
        self.run_studio(&hold, json!({ "do": "about", "model": name }), |_| {}).await
    }

    /// The one job there may be now.
    fn take_studio(self: &Arc<Self>, kind: &'static str, about: &str) -> Result<Hold, String> {
        if !self.studio_ready() && kind != "set_up" {
            return Err("set the studio up first".into());
        }
        let mut current = lock(&self.studio.job);
        if current.is_some() {
            return Err("the studio is still at work; one thing at a time fits in memory".into());
        }
        let (orders, taken) = mpsc::unbounded_channel();
        let job = Arc::new(Job {
            kind,
            about: about.into(),
            orders,
            end: Notify::new(),
            ended: AtomicBool::new(false),
            progress: Mutex::new(Value::Null),
        });
        *current = Some(job.clone());
        drop(current);
        lock(&self.studio.problem).clear();
        *lock(&self.studio.found) = Value::Null;
        self.tell("", Event::Studio);
        Ok(Arc::new(Place { runtime: self.clone(), job, orders: tokio::sync::Mutex::new(taken) }))
    }

    /// One run of the program, until it says how it went.
    async fn run_studio(
        &self,
        hold: &Hold,
        job: Value,
        mut told: impl FnMut(&Value),
    ) -> Result<Value, String> {
        let home = self.studio_home();
        let failed = |e: std::io::Error| format!("studio: {e}");
        let program = home.join("program");
        let jobs = home.join("jobs");
        for folder in [&program, &jobs] {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        std::fs::write(program.join("studio.py"), STUDIO).map_err(failed)?;
        std::fs::write(program.join("grown.py"), GROWN).map_err(failed)?;
        let file = jobs.join(format!("{}.json", new_id()));
        std::fs::write(&file, job.to_string()).map_err(failed)?;
        let log = std::fs::File::create(home.join("log")).map_err(failed)?;
        let online = ["about", "fetch"].iter().any(|j| job["do"] == *j);
        // the machine stays awake for as long as this lasts
        let mut command = Command::new("/usr/bin/caffeinate");
        command.arg("-i");
        if !online {
            let rules = sandbox::writing_only(&home)?;
            command.args([sandbox::PROGRAM, "-p", &rules]).env("HF_HUB_OFFLINE", "1");
        }
        let mut child = command
            .arg(self.studio_python())
            .args(["-I", "-B"])
            .arg(program.join("studio.py"))
            .arg(&file)
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(failed)?;
        let _held = self.programs.hold(&child);
        let pid = child.id().and_then(|id| i32::try_from(id).ok());
        let (Some(mut to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("the studio did not start".into());
        };
        let mut lines = BufReader::new(from).lines();
        let mut orders = hold.orders.lock().await;
        let mut last = Err("it ended without a word; the studio's log says more".to_owned());
        loop {
            tokio::select! {
                line = lines.next_line() => {
                    let Ok(Some(line)) = line else { break };
                    let Ok(said) = serde_json::from_str::<Value>(&line) else { continue };
                    match said["kind"].as_str() {
                        Some("done") => last = Ok(said),
                        Some("error") => {
                            last = Err(said["text"].as_str().unwrap_or("it failed").into());
                        }
                        _ => {
                            told(&said);
                            *lock(&hold.job.progress) = said;
                            self.tell("", Event::Studio);
                        }
                    }
                }
                Some(order) = orders.recv() => {
                    let _ = to.write_all(format!("{order}\n").as_bytes()).await;
                }
                () = hold.job.end.notified() => {
                    end(pid);
                    last = Err("stopped".into());
                    break;
                }
            }
        }
        let _ = child.wait().await;
        let _ = std::fs::remove_file(file);
        last
    }

    /// Does it in the background, and says so when it is over.
    fn go(
        self: &Arc<Self>,
        hold: Hold,
        done: String,
        work: impl Future<Output = Result<(), String>> + Send + 'static,
    ) {
        let runtime = self.clone();
        tokio::spawn(async move {
            let begun = now();
            let failed = work.await.err();
            let stopped = hold.job.ended.load(Ordering::Relaxed);
            drop(hold);
            let told = failed.clone().filter(|_| !stopped);
            *lock(&runtime.studio.problem) = told.clone().unwrap_or_default();
            runtime.tell("", Event::Studio);
            // of what the user is still looking at, there is nothing to tell
            if !stopped && now() - begun > 60_000 {
                let title = if told.is_some() { "The studio could not" } else { "The studio" };
                let body = told.unwrap_or(done);
                runtime.tell_user(News { title: title.into(), body, chat: String::new() });
            }
        });
    }

    pub async fn studio_do(self: &Arc<Self>, what: Do) -> Result<Value, String> {
        match what {
            Do::SetUp => self.set_up_studio()?,
            Do::Fetch { model, revision } => {
                let hold = self.take_studio("fetch", &model)?;
                let runtime = self.clone();
                let work = hold.clone();
                self.go(hold, format!("{model} is here"), async move {
                    let job = json!({ "do": "fetch", "model": model, "revision": revision });
                    runtime.run_studio(&work, job, |_| {}).await?;
                    runtime.look_at(&work, &model).await
                });
            }
            Do::Add { model } => {
                let model = model.trim().to_owned();
                if model::folder(&model).is_none() {
                    return Err(format!("{model} is not a whole model on this machine"));
                }
                let hold = self.take_studio("look", &model)?;
                self.look_at(&hold, &model).await?;
            }
            Do::Remove { what, id } => self.remove(what, &id)?,
            Do::Grow { model, name, plan } => self.grow_model(&model, &name, plan)?,
            Do::Inside { model, text, talk, changes } => {
                let model = self.all()?.model(&model)?.clone();
                let hold = self.take_studio("inside", &model.name)?;
                let (runtime, work) = (self.clone(), hold.clone());
                self.go(hold, String::new(), async move {
                    let job = json!({ "do": "inside", "model": model.at(), "text": text,
                        "talk": talk, "changes": changes });
                    let mut found = runtime.run_studio(&work, job, |_| {}).await?;
                    found["model"] = json!(model.id);
                    *lock(&runtime.studio.found) = json!({ "inside": found });
                    Ok(())
                });
            }
            Do::Weigh { model, set } => self.weigh_model(&model, &set)?,
            Do::Shrink { model, set, name, plan } => {
                self.shrink_model(&model, &set, &name, plan)?
            }
            Do::Import { name, kind, text } => self.import(&name, kind, &text)?,
            Do::Sort { model, set, name, options } => {
                self.make_set("sort", &model, &set, &name, options)?;
            }
            Do::Write { model, set, name, options } => {
                self.make_set("write", &model, &set, &name, options)?;
            }
            Do::Train { name, model, set, spec, begin, test } => {
                return self.train(&name, &model, &set, spec, begin, test);
            }
            Do::GoOn { run, step, steps } => self.go_on(&run, step, steps)?,
            Do::Tell { order } => {
                let current = lock(&self.studio.job).clone();
                let job = current.filter(|j| j.kind == "train").ok_or("nothing is trained now")?;
                let known = ["pause", "go", "save"].iter().any(|d| order["do"] == *d);
                let rate = order["do"] == "lr"
                    && order["value"].as_f64().is_some_and(|v| (0.0..=100.0).contains(&v));
                if !known && !rate {
                    return Err("this order is not known".into());
                }
                let _ = job.orders.send(order);
            }
            Do::Stop { now } => {
                if let Some(job) = lock(&self.studio.job).clone() {
                    job.ended.store(true, Ordering::Relaxed);
                    if job.kind == "train" && !now {
                        let _ = job.orders.send(json!({ "do": "stop" }));
                    } else {
                        job.end.notify_one();
                    }
                }
                self.tell("", Event::Studio);
            }
            Do::Bake { run, step, name, bits } => self.bake(&run, step, &name, bits)?,
            Do::Exam { models, set, prompt, with_facts } => {
                self.examine(&models, &set, prompt.trim(), with_facts)?;
            }
            Do::Use { model, name } => self.use_model(&model, &name)?,
        }
        Ok(Value::Null)
    }

    pub(super) fn studio_goes_on(&self) -> Result<Option<String>, String> {
        let Some(job) = lock(&self.studio.job).clone() else { return Ok(None) };
        let about = &job.about;
        Ok(Some(match job.kind {
            "train" => {
                let name = self.all()?.run(about)?.name.clone();
                format!(
                    "\u{201c}{name}\u{201d} is being trained; it stops at a checkpoint, from which it can go on"
                )
            }
            "set_up" => "The model studio is being set up".into(),
            "fetch" => format!("{about} is being downloaded"),
            _ if about.is_empty() => "The model studio is at work".into(),
            _ => format!("The model studio is at work on \u{201c}{about}\u{201d}"),
        }))
    }

    /// Before Slave closes: what is trained puts down a checkpoint, if it can do so in this time.
    pub fn end_training(&self, most: Duration) {
        let Some(job) = lock(&self.studio.job).clone().filter(|job| job.kind == "train") else {
            return;
        };
        job.ended.store(true, Ordering::Relaxed);
        let _ = job.orders.send(json!({ "do": "stop" }));
        let until = Instant::now() + most;
        let ours = |now: &Option<Arc<Job>>| now.as_ref().is_some_and(|now| Arc::ptr_eq(now, &job));
        while ours(&lock(&self.studio.job)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn set_up_studio(self: &Arc<Self>) -> Result<(), String> {
        let hold = self.take_studio("set_up", "")?;
        let (runtime, work) = (self.clone(), hold.clone());
        *lock(&self.studio.step) = Some("Downloading the programs");
        self.go(hold, "is ready".into(), async move {
            let done = tokio::select! {
                done = runtime.download_studio() => done,
                () = work.job.end.notified() => Err("stopped".into()),
            };
            *lock(&runtime.studio.step) = None;
            done
        });
        Ok(())
    }

    async fn download_studio(&self) -> Result<(), String> {
        let home = self.studio_home();
        std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
        let uv = find("uv", self.path().await)
            .ok_or("uv is not installed. In a terminal: brew install uv")?;
        let mut make = Command::new(&uv);
        make.args(["venv", "--clear", "--python", "3.12"]).arg(home.join("env"));
        run(&self.programs, &mut make).await?;
        let mut fill = Command::new(&uv);
        fill.args(["pip", "install", PROGRAMS, "--python"]).arg(self.studio_python());
        run(&self.programs, &mut fill).await?;
        std::fs::write(home.join("programs"), PROGRAMS).map_err(|e| e.to_string())
    }

    async fn look_at(&self, hold: &Hold, source: &str) -> Result<(), String> {
        let about = self.run_studio(hold, json!({ "do": "look", "model": source }), |_| {}).await?;
        self.with_all(|all| {
            let path = about["path"].as_str().unwrap_or(source);
            let used = |m: &Model| {
                all.models.iter().any(|o| o.from() == Some(&m.id))
                    || all.runs.iter().any(|r| r.model == m.id || teacher(&r.spec) == Some(&m.id))
            };
            let same = |m: &Model| m.source == source && (m.at() == path || !used(m));
            if let Some(n) = all.models.iter().position(same) {
                all.models[n].about = about;
                return Ok(());
            }
            let short = short_name(source);
            let taken = |name: &str| all.models.iter().any(|m| m.name == name);
            let name = std::iter::once(short.to_owned())
                .chain((2..).map(|n| format!("{short} {n}")))
                .find(|name| !taken(name))
                .unwrap_or_default();
            all.models
                .push(Model { about, ..Model::new(new_id(), name, source.into(), How::Given) });
            Ok(())
        })
    }

    /// Reads what was just made, and puts it among the models.
    async fn add_model(&self, hold: &Hold, making: &Path, model: Model) -> Result<(), String> {
        let looked = self.run_studio(hold, json!({ "do": "look", "model": making }), |_| {}).await;
        let mut about = looked.inspect_err(|_| forget(making))?;
        about["path"] = json!(model.source);
        std::fs::rename(making, &model.source).map_err(|e| {
            forget(making);
            format!("{}: {e}", model.source)
        })?;
        self.with_all(|all| {
            all.models.push(Model { about, ..model });
            Ok(())
        })
    }

    fn remove(&self, what: What, id: &str) -> Result<(), String> {
        let busy = lock(&self.studio.job).is_some();
        if busy && !matches!(what, What::Exam) {
            return Err("the studio is at work; wait for it, or stop it".into());
        }
        let home = self.studio_home();
        let files = self.with_all(|all| match what {
            What::Model => {
                let model = all.model(id)?.clone();
                if self.config().agents.iter().any(|a| model.is(a.model.as_deref())) {
                    return Err("an agent uses it; take that away first (Agents)".into());
                }
                if all.runs.iter().any(|r| r.model == id || teacher(&r.spec) == Some(id)) {
                    return Err("runs were made with it; remove those first".into());
                }
                if let Some(other) = all.models.iter().find(|m| m.from() == Some(id)) {
                    // it is what they are compared with
                    return Err(format!("{} came from it; remove that first", other.name));
                }
                all.models.retain(|m| m.id != id);
                all.exams.retain(|e| e.model != id);
                // what was given stays where it is
                Ok((model.how != How::Given).then(|| home.join("models").join(id)))
            }
            What::Set => {
                if all.runs.iter().any(|r| r.set == id) {
                    return Err("runs learned from it; remove those first".into());
                }
                all.sets.retain(|s| s.id != id);
                all.exams.retain(|e| e.set != id);
                Ok(Some(home.join("sets").join(id)))
            }
            What::Run => {
                all.run(id)?;
                all.runs.retain(|r| r.id != id);
                Ok(Some(self.run_home(id)))
            }
            What::Exam => {
                all.exams.retain(|e| e.id != id);
                Ok(None)
            }
        })?;
        if matches!(what, What::Exam) && uuid::Uuid::parse_str(id).is_ok() {
            let _ = std::fs::remove_file(self.answers_file(id));
        }
        // only what is known by an id of ours, so never a path from outside
        match files.filter(|f| f.exists() && uuid::Uuid::parse_str(id).is_ok()) {
            Some(files) => std::fs::remove_dir_all(files).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    fn grow_model(self: &Arc<Self>, model: &str, name: &str, plan: Value) -> Result<(), String> {
        let all = self.all()?;
        let (name, from) = (all.new_name(name)?, all.model(model)?.clone());
        let (id, hold) = (new_id(), self.take_studio("grow", &name)?);
        let kept = self.studio_home().join("models").join(&id);
        let out = kept.with_extension("new");
        let (runtime, work) = (self.clone(), hold.clone());
        self.go(hold, format!("{name} is made"), async move {
            let job = json!({ "do": "grow", "model": from.at(), "out": out, "plan": plan });
            let made = runtime.run_studio(&work, job, |_| {}).await;
            let made = made.inspect_err(|_| forget(&out))?;
            let how = How::Grown { from: from.id, plan, same: made["same"].clone() };
            let source = kept.display().to_string();
            let model = Model::new(id, name, source, how);
            runtime.add_model(&work, &out, model).await
        });
        Ok(())
    }

    /// A job on a model with the examples to go by, and those held back of them.
    fn by_examples(&self, what: &str, model: &Model, set: &Set) -> Value {
        let held = (set.held > 0).then(|| self.set_file(&set.id, true));
        json!({ "do": what, "model": model.at(), "data": self.set_file(&set.id, false), "held": held })
    }

    fn weigh_model(self: &Arc<Self>, model: &str, set: &str) -> Result<(), String> {
        let all = self.all()?;
        let (model, set) = (all.model(model)?.clone(), all.set(set, SetKind::Examples)?.clone());
        let hold = self.take_studio("weigh", &model.name)?;
        let (runtime, work) = (self.clone(), hold.clone());
        self.go(hold, format!("{} is looked through", model.name), async move {
            let job = runtime.by_examples("weigh", &model, &set);
            let mut found = runtime.run_studio(&work, job, |_| {}).await?;
            found["set"] = json!(set.name);
            runtime.with_all(|all| {
                if let Some(m) = all.models.iter_mut().find(|m| m.id == model.id) {
                    m.weighed = found;
                }
                Ok(())
            })
        });
        Ok(())
    }

    fn shrink_model(
        self: &Arc<Self>,
        model: &str,
        set: &str,
        name: &str,
        plan: Value,
    ) -> Result<(), String> {
        let all = self.all()?;
        let (name, from) = (all.new_name(name)?, all.model(model)?.clone());
        let set = all.set(set, SetKind::Examples)?.clone();
        let (id, hold) = (new_id(), self.take_studio("shrink", &name)?);
        let kept = self.studio_home().join("models").join(&id);
        let out = kept.with_extension("new");
        let (runtime, work) = (self.clone(), hold.clone());
        self.go(hold, format!("{name} is made"), async move {
            let mut job = runtime.by_examples("shrink", &from, &set);
            job["out"] = json!(out);
            job["plan"] = plan.clone();
            let made = runtime.run_studio(&work, job, |_| {}).await;
            let made = made.inspect_err(|_| forget(&out))?;
            let how = How::Shrunk { from: from.id, plan, same: made["same"].clone() };
            let model = Model::new(id, name, kept.display().to_string(), how);
            runtime.add_model(&work, &out, model).await
        });
        Ok(())
    }

    fn import(&self, name: &str, kind: SetKind, text: &str) -> Result<(), String> {
        let name = named(name)?;
        if text.len() > MOST_TEXT {
            return Err(format!("at most {} MB", MOST_TEXT >> 20));
        }
        let count = count(kind, text)?;
        let (data, held, kept) = match kind {
            SetKind::Questions => (text.to_owned(), String::new(), 0),
            SetKind::Examples => split(text),
        };
        // those that ask the same are not in it twice
        let whole =
            if kind == SetKind::Examples { data.lines().count() as u64 + kept } else { count };
        let id = new_id();
        let file = self.set_file(&id, false);
        let failed = |e: std::io::Error| format!("the set could not be kept: {e}");
        std::fs::create_dir_all(file.parent().unwrap_or(&file)).map_err(failed)?;
        std::fs::write(&file, data).map_err(failed)?;
        if kept > 0 {
            std::fs::write(self.set_file(&id, true), held).map_err(failed)?;
        }
        let about = match count - whole {
            0 => "from a file".into(),
            left => format!("from a file; {left} that ask the same as another were left out"),
        };
        let set = Set { id, name, kind, at: now(), count: whole - kept, held: kept, about };
        self.with_all(|all| {
            all.sets.push(set);
            Ok(())
        })
    }

    /// Examples made by a model, from questions.
    fn make_set(
        self: &Arc<Self>,
        how: &'static str,
        model: &str,
        set: &str,
        name: &str,
        options: Value,
    ) -> Result<(), String> {
        let (name, all) = (named(name)?, self.all()?);
        let (model, from) = (all.model(model)?.clone(), all.set(set, SetKind::Questions)?.clone());
        let mut job = if options.is_object() { options } else { json!({}) };
        let (id, hold) = (new_id(), self.take_studio(how, &name)?);
        let kept = self.studio_home().join("sets").join(&id);
        let out = kept.with_extension("new");
        job["do"] = json!(how);
        job["model"] = json!(model.at());
        job["questions"] = json!(self.set_file(&from.id, false));
        job["out"] = json!(out);
        let (runtime, work) = (self.clone(), hold.clone());
        self.go(hold, format!("{name} is ready"), async move {
            let made =
                runtime.run_studio(&work, job, |_| {}).await.inspect_err(|_| forget(&out))?;
            let number = |name: &str| made[name].as_u64().unwrap_or(0);
            let about = if how == "sort" {
                format!(
                    "from {}: {} that {} knows, {} it does not, {} left out",
                    from.name,
                    number("known"),
                    model.name,
                    number("unknown"),
                    number("left_out")
                )
            } else {
                let left = number("left_out");
                format!("{} answered {}; {left} wrong ones left out", model.name, from.name)
            };
            let held = std::fs::read_to_string(out.join("held.jsonl")).unwrap_or_default();
            let held = held.lines().count() as u64;
            let count = number("examples") - held.min(number("examples"));
            let kind = SetKind::Examples;
            std::fs::rename(&out, &kept).map_err(|e| format!("the set could not be kept: {e}"))?;
            runtime.with_all(|all| {
                all.sets.push(Set { id, name, kind, at: now(), count, held, about });
                Ok(())
            })
        });
        Ok(())
    }

    /// The settings with what they name in its place, as the program wants them.
    fn whole_spec(&self, all: &All, run: &Run) -> Result<Value, String> {
        let mut spec = run.spec.clone();
        if !spec.is_object() || !spec["rules"].is_array() {
            return Err("these settings are not whole".into());
        }
        spec["model"] = json!(all.model(&run.model)?.at());
        let set = all.set(&run.set, SetKind::Examples)?;
        spec["data"] = json!(self.set_file(&set.id, false));
        spec["held"] = if set.held > 0 { json!(self.set_file(&set.id, true)) } else { Value::Null };
        if let Some(id) = teacher(&run.spec) {
            if id == run.model {
                return Err("a model cannot be its own teacher".into());
            }
            spec["teacher"]["model"] = json!(all.model(id)?.at());
        }
        if spec["limit"].as_f64().unwrap_or(0.0) <= 0.0
            && let Some((total, free)) = model::free()
        {
            // some is left for all else that runs here
            let most = free.saturating_sub(1 << 30).max(total / 8);
            spec["limit"] = json!(most as f64 / 1e9);
        }
        Ok(spec)
    }

    fn train(
        self: &Arc<Self>,
        name: &str,
        model: &str,
        set: &str,
        spec: Value,
        begin: Option<Begin>,
        test: bool,
    ) -> Result<Value, String> {
        let run = Run {
            id: new_id(),
            name: if test { "test".into() } else { named(name)? },
            model: model.into(),
            set: set.into(),
            at: now(),
            spec,
            begin,
            state: State::Running,
            problem: String::new(),
            step: 0,
            best: Value::Null,
            saved: vec![],
        };
        let all = self.all()?;
        let whole = self.whole_spec(&all, &run)?;
        let from = match &run.begin {
            Some(b) if all.run(&b.run)?.model != run.model => {
                return Err("that run was made with another model".into());
            }
            Some(b) => Some(self.checkpoint(&b.run, b.step)?),
            None => None,
        };
        let id = run.id.clone();
        if test {
            let out = self.studio_home().join("jobs/test");
            let job = json!({ "do": "train", "spec": whole, "out": out, "test": true });
            let hold = self.take_studio("test", "")?;
            let (runtime, work) = (self.clone(), hold.clone());
            self.go(hold, String::new(), async move {
                let plan = Mutex::new(Value::Null);
                let keep = |said: &Value| {
                    if said["kind"] == "plan" {
                        *lock(&plan) = said.clone();
                    }
                };
                let mut found = runtime.run_studio(&work, job, keep).await?;
                found["plan"] = lock(&plan).clone();
                *lock(&runtime.studio.found) = found;
                Ok(())
            });
            return Ok(Value::Null);
        }
        let hold = self.take_studio("train", &id)?;
        self.with_all(|all| {
            all.runs.push(run);
            Ok(())
        })?;
        let job = json!({ "do": "train", "spec": whole, "out": self.run_home(&id), "from": from,
            "anew": true });
        self.follow(hold, id.clone(), 0, job);
        Ok(json!(id))
    }

    fn go_on(self: &Arc<Self>, id: &str, step: u64, steps: u64) -> Result<(), String> {
        let all = self.all()?;
        let mut run = all.run(id)?.clone();
        let from = self.checkpoint(id, step)?;
        if steps <= step {
            return Err(format!("it is at step {step} already; ask for more"));
        }
        run.spec["steps"] = json!(steps);
        let job = json!({ "do": "train", "spec": self.whole_spec(&all, &run)?,
            "out": self.run_home(id), "from": from });
        let hold = self.take_studio("train", id)?;
        let ready = self.set_aside(id, step).and_then(|()| {
            self.with_run(id, |r| {
                r.spec = run.spec;
                r.state = State::Running;
                r.problem.clear();
                r.step = step;
            })
        });
        ready.inspect_err(|_| self.put_back(id))?;
        self.follow(hold, id.into(), step, job);
        Ok(())
    }

    /// The checkpoints of the way that is given up: they would stand among the new ones as if they
    /// were of them. They go for good once there is a new one.
    fn set_aside(&self, id: &str, step: u64) -> Result<(), String> {
        let late: Vec<u64> = self.checkpoints(id).into_iter().filter(|s| *s > step).collect();
        if late.is_empty() {
            return Ok(());
        }
        let (home, aside) = (self.run_home(id), self.run_home(id).join(GIVEN_UP));
        let failed = |e: std::io::Error| format!("a later checkpoint: {e}");
        std::fs::create_dir_all(&aside).map_err(failed)?;
        // the log goes on with the new way
        if home.join("log.jsonl").exists() {
            std::fs::copy(home.join("log.jsonl"), aside.join("log.jsonl")).map_err(failed)?;
        }
        for late in late {
            let name = format!("step-{late:07}");
            std::fs::rename(home.join(&name), aside.join(&name)).map_err(failed)?;
        }
        Ok(())
    }

    /// The new way came to nothing before its first checkpoint: the run is as it was.
    fn put_back(&self, id: &str) {
        let (home, aside) = (self.run_home(id), self.run_home(id).join(GIVEN_UP));
        let there = std::fs::read_dir(&aside).into_iter().flatten().flatten();
        let moved = there.map(|e| std::fs::rename(e.path(), home.join(e.file_name())));
        let moved: Result<Vec<()>, _> = moved.collect();
        // what could not be moved stays, for the next start
        if let Err(e) = moved.and_then(|_| match std::fs::remove_dir(&aside) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }) {
            eprintln!("checkpoints of run {id} not put back: {e}");
        }
    }

    /// Keeps what a run says, line by line.
    fn follow(self: &Arc<Self>, hold: Hold, id: String, step: u64, job: Value) {
        let (runtime, work) = (self.clone(), hold.clone());
        let name = self.all().ok().and_then(|all| Some(all.run(&id).ok()?.name.clone()));
        let done = format!("{} is trained", name.unwrap_or_default());
        self.go(hold, done, async move {
            let home = runtime.run_home(&id);
            let log = std::fs::create_dir_all(&home).and_then(|()| {
                std::fs::OpenOptions::new().create(true).append(true).open(home.join("log.jsonl"))
            });
            let log = match log {
                Ok(log) => Mutex::new(log),
                Err(e) => {
                    let problem = format!("the run's log: {e}");
                    runtime.with_run(&id, |run| {
                        run.state = State::Failed;
                        run.problem.clone_from(&problem);
                    })?;
                    return Err(problem);
                }
            };
            let reached = Mutex::new((step, None::<Value>));
            let keep = |said: &Value| {
                // what it is at the moment is shown, not kept
                if said["kind"] != "progress" {
                    let _ = writeln!(lock(&log), "{said}");
                }
                let mut reached = lock(&reached);
                reached.0 = said["step"].as_u64().unwrap_or(reached.0);
                if said["kind"] == "saved" {
                    reached.1 = Some(said["best"].clone());
                    // stopped before its first step, it puts down the one it went on from again
                    if reached.0 > step {
                        let _ = std::fs::remove_dir_all(home.join(GIVEN_UP));
                    }
                }
            };
            keep(&json!({ "kind": "begin", "step": step, "at": now() }));
            let end = runtime.run_studio(&work, job, keep).await;
            let (mut reached, mut best) = lock(&reached).clone();
            if home.join(GIVEN_UP).exists() {
                runtime.put_back(&id);
                // the run's own may be one of those that are back
                best = None;
                reached = runtime.checkpoints(&id).last().copied().unwrap_or(reached);
            }
            let stopped = work.job.ended.load(Ordering::Relaxed);
            runtime.with_run(&id, |run| {
                run.step = reached;
                if let Some(best) = best {
                    run.best = best;
                }
                match &end {
                    Ok(said) if said["stopped"] == true => run.state = State::Stopped,
                    Ok(_) => run.state = State::Done,
                    Err(_) if stopped => run.state = State::Stopped,
                    Err(e) => {
                        run.state = State::Failed;
                        run.problem.clone_from(e);
                    }
                }
            })?;
            end.map(drop)
        });
    }

    /// Makes a whole model of a checkpoint.
    fn bake(self: &Arc<Self>, run: &str, step: u64, name: &str, bits: u8) -> Result<(), String> {
        let all = self.all()?;
        let (name, at) = (all.new_name(name)?, self.checkpoint(run, step)?);
        let run = all.run(run)?.clone();
        let spec = self.whole_spec(&all, &run)?;
        let (id, hold) = (new_id(), self.take_studio("bake", &name)?);
        let kept = self.studio_home().join("models").join(&id);
        let out = kept.with_extension("new");
        let (runtime, work) = (self.clone(), hold.clone());
        self.go(hold, format!("{name} is made"), async move {
            let job =
                json!({ "do": "bake", "spec": spec, "checkpoint": at, "out": out, "bits": bits });
            let made = runtime.run_studio(&work, job, |_| {}).await;
            let made = made.inspect_err(|_| forget(&out))?;
            let same = made["same"].clone();
            let how = How::Trained { from: run.model, run: run.id, step, same };
            let source = kept.display().to_string();
            let model = Model::new(id, name, source, how);
            runtime.add_model(&work, &out, model).await
        });
        Ok(())
    }

    /// The same questions to each of these, one after the other.
    fn examine(
        self: &Arc<Self>,
        models: &[String],
        set: &str,
        prompt: &str,
        with_facts: bool,
    ) -> Result<(), String> {
        let all = self.all()?;
        let set = all.set(set, SetKind::Questions)?.clone();
        let chosen: Vec<Model> =
            models.iter().map(|id| all.model(id).cloned()).collect::<Result<_, _>>()?;
        if chosen.is_empty() {
            return Err("pick at least one model".into());
        }
        let hold = self.take_studio("exam", &set.name)?;
        // each may have been taught another way to say that it does not know; all count for all
        let among: Vec<String> = all.models.iter().map(|m| m.at().to_owned()).collect();
        let (runtime, work, prompt) = (self.clone(), hold.clone(), prompt.to_owned());
        self.go(hold, "has marked the exam".into(), async move {
            for model in chosen {
                let job = json!({ "do": "exam", "model": model.at(), "prompt": prompt, "among": among,
                    "questions": runtime.set_file(&set.id, false), "with_facts": with_facts });
                let said = runtime.run_studio(&work, job, |_| {}).await;
                let said = said.map_err(|e| format!("{}: {e}", model.name))?;
                let number = |name: &str| said[name].as_u64().unwrap_or(0);
                let exam = Exam {
                    id: new_id(),
                    model: model.id,
                    set: set.id.clone(),
                    prompt: prompt.clone(),
                    with_facts,
                    at: now(),
                    right: number("right"),
                    wrong: number("wrong"),
                    unknown: number("unknown"),
                    doubtful: number("doubtful"),
                    seen: number("seen"),
                    marks: said["marks"].as_str().unwrap_or_default().into(),
                };
                let file = runtime.answers_file(&exam.id);
                std::fs::create_dir_all(file.parent().unwrap_or(&file))
                    .and_then(|()| std::fs::write(&file, said["answers"].to_string()))
                    .map_err(|e| format!("the answers could not be kept: {e}"))?;
                runtime.with_all(|all| {
                    all.exams.push(exam);
                    Ok(())
                })?;
            }
            Ok(())
        });
        Ok(())
    }

    /// Makes it an agent. One that was changed has to have done better than what it came from.
    fn use_model(&self, id: &str, name: &str) -> Result<(), String> {
        let (name, all) = (named(name)?, self.all()?);
        let model = all.model(id)?;
        if model.from().is_some() {
            verdict(model, &judge(&all, model))?;
        }
        let mut config = Config::clone(&self.config());
        let like = config.agents.iter().find(|a| a.kind == AgentKind::Local);
        let program = like.map_or_else(|| "mlx_lm.server".into(), |a| a.program.clone());
        let agent = json!({ "id": "", "name": name, "kind": "local", "program": program,
            "model": model.at(), "about": format!("from the studio: {}", model.name) });
        config.agents.push(serde_json::from_value::<Agent>(agent).map_err(|e| e.to_string())?);
        self.set_config(config).map(drop)?;
        self.log("You", "", "", &format!("made {} the agent {name}", model.name), "")?;
        self.tell("", Event::Studio);
        Ok(())
    }

    /// Made here, with parts that take code of Slave's own to run. That code is put there anew, and
    /// there may be no other: only then may what lies with the model be run.
    pub(super) fn made_here(&self, model: &Path) -> bool {
        let text = std::fs::read(model.join("config.json")).unwrap_or_default();
        let config: Value = serde_json::from_slice(&text).unwrap_or_default();
        let others = std::fs::read_dir(model).into_iter().flatten().flatten().any(|e| {
            let name = e.file_name();
            Path::new(&name).extension().is_some_and(|x| x == "py") && name != "grown.py"
        });
        model.parent() == Some(&*self.studio_home().join("models"))
            && config["model_file"] == "grown.py"
            && !others
            && std::fs::write(model.join("grown.py"), GROWN).is_ok()
    }
}

/// What a model is called when its place is all that is known. In the Hugging Face cache the last
/// folder is only a number: `models--who--name/snapshots/1234`.
fn short_name(source: &str) -> &str {
    let mut parts = source.trim_end_matches('/').rsplit('/');
    let last = parts.next().unwrap_or(source);
    let cached = parts.next().filter(|p| *p == "snapshots").and(parts.next());
    cached
        .and_then(|c| c.strip_prefix("models--"))
        .and_then(|c| c.split_once("--"))
        .map_or(last, |(_, n)| n)
}

fn teacher(spec: &Value) -> Option<&str> {
    spec["teacher"]["model"].as_str()
}

fn forget(folder: &Path) {
    let _ = std::fs::remove_dir_all(folder);
    let mut making = folder.as_os_str().to_owned();
    making.push(".making");
    let _ = std::fs::remove_dir_all(making);
}

/// Against the nearest model it came from that sat an exam it sat too: all such exams together, and
/// of each the last time.
fn judge(all: &All, model: &Model) -> Option<Compared> {
    let mut at = model;
    while let Some(from) = at.from().and_then(|id| all.model(id).ok()) {
        let mut done: Vec<&Exam> = vec![];
        let mut sittings = vec![];
        for new in all.exams.iter().rev().filter(|e| e.model == model.id) {
            let alike = |e: &Exam| {
                e.set == new.set && e.prompt == new.prompt && e.with_facts == new.with_facts
            };
            if done.iter().any(|e| alike(e)) {
                continue;
            }
            done.push(new);
            if let Some(old) = all.exams.iter().rev().find(|e| e.model == from.id && alike(e)) {
                sittings.push((new.set.as_str(), old.marks.as_str(), new.marks.as_str()));
            }
        }
        if !sittings.is_empty() {
            let (asked, gain, sure) = compare(&sittings);
            return Some(Compared { with: from.id.clone(), asked, gain, sure });
        }
        at = from;
    }
    None
}

fn verdict(model: &Model, judged: &Option<Compared>) -> Result<(), String> {
    // a smaller model is wanted for its size: it has to be as good, not better
    let smaller = matches!(model.how, How::Shrunk { .. });
    match judged {
        None => Err("give it and the model it came from the same exam first".into()),
        Some(c) if c.asked == 0 => {
            Err("it learned from every question of that exam; use others".into())
        }
        Some(c) if smaller && c.asked < ENOUGH => Err(format!(
            "at {} questions a loss would not show; it takes {ENOUGH}",
            c.asked
        )),
        Some(c) if smaller && c.gain < -MAY_LOSE => {
            Err("it lost too much by getting smaller: train it with the model it came from as its teacher".into())
        }
        Some(_) if smaller => Ok(()),
        Some(c) if c.gain <= 0.0 => Err("it did not do better than the model it came from".into()),
        Some(c) if !c.sure => {
            Err("it did better, but so little that it may be luck; more questions tell".into())
        }
        Some(_) => Ok(()),
    }
}

/// The place of the one job; given back when the last hold on it is dropped.
struct Place {
    runtime: Arc<Runtime>,
    job: Arc<Job>,
    orders: tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>,
}

type Hold = Arc<Place>;

impl Drop for Place {
    fn drop(&mut self) {
        *lock(&self.runtime.studio.job) = None;
        self.runtime.tell("", Event::Studio);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_model_has_to_be_about_as_good_and_a_changed_one_better() {
        let made = |how| Model::new("b".into(), "B".into(), "/b".into(), how);
        let from = || "a".to_owned();
        let small = made(How::Shrunk { from: from(), plan: Value::Null, same: Value::Null });
        let large = made(How::Grown { from: from(), plan: Value::Null, same: Value::Null });
        let judged = |asked, gain| Some(Compared { with: from(), asked, gain, sure: false });

        assert!(verdict(&small, &judged(200, -0.03)).is_ok());
        assert!(verdict(&large, &judged(200, -0.03)).is_err());
        assert!(verdict(&small, &judged(200, -0.05)).unwrap_err().contains("lost too much"));
        assert!(verdict(&small, &judged(20, 0.0)).unwrap_err().contains("it takes 50"));
        assert!(verdict(&small, &None).is_err());
    }

    #[test]
    fn a_difference_that_may_be_luck_is_not_called_sure() {
        let same = "wwwwwwwwwwrrrrrrrrrr";
        let one = |after| compare(&[("q", same, after)]);

        assert_eq!(one(same), (20, 0.0, false));
        // four of twenty better, none worse: by tossing coins, one time in sixteen
        assert_eq!(one("rrrrwwwwwwrrrrrrrrrr"), (20, 0.4, false));
        // it says that it does not know where it was wrong before: half a mistake the less
        assert_eq!(one("uuuuuuuuuurrrrrrrrrr"), (20, 0.5, true));
        // and says so of what it knew: that is a loss
        assert_eq!(one("wwwwwwwwwwuuuuuuuuuu"), (20, -0.5, true));
        // it learned from the first ten, or the question holds the answer: they tell nothing
        assert_eq!(one("ssssssssssrrrrrrrrrr"), (10, 0.0, false));
        assert_eq!(one("RRRRRRRRRRrrrrrrrrrr"), (10, 0.0, false));
        // the same four in three ways are still four
        let four = ("q", same, "rrrrwwwwwwrrrrrrrrrr");
        assert_eq!(compare(&[four; 3]), (20, 0.4, false));
    }

    #[test]
    fn luck_is_counted_out_for_few_and_never_said_too_small_for_many() {
        assert_eq!(luck(&[1, 1, 1], 3), 0.125);
        // of the four ways, only both for the better reach it
        assert_eq!(luck(&[2, 1], 3), 0.25);
        let (few, many) = (luck(&[1; 200], 40), luck(&[1; 201], 40));
        assert!(few > 0.001 && few < many && many < 0.05, "{few} {many}");
    }

    #[test]
    fn code_beside_a_model_runs_only_if_it_is_our_own() {
        let dir = tempfile::tempdir().unwrap();
        let runtime =
            Runtime::new(dir.path(), super::super::Timing::default(), Box::new(drop)).unwrap();
        let make = |at: &str, file: &str| {
            let model = runtime.data.join(at);
            std::fs::create_dir_all(&model).unwrap();
            let config = json!({ "model_file": file }).to_string();
            std::fs::write(model.join("config.json"), config).unwrap();
            std::fs::write(model.join("grown.py"), "someone else's").unwrap();
            model
        };

        let ours = make("studio/models/a", "grown.py");
        assert!(runtime.made_here(&ours));
        assert_eq!(std::fs::read_to_string(ours.join("grown.py")).unwrap(), GROWN);

        assert!(!runtime.made_here(&make("elsewhere", "grown.py")));
        assert!(!runtime.made_here(&make("studio/models/b", "other.py")));
        std::fs::write(ours.join("tokenizer_mine.py"), "").unwrap();
        assert!(!runtime.made_here(&ours));
    }

    #[test]
    fn a_set_is_read_line_by_line_and_split_the_same_each_time() {
        let good = r#"{"question": "a", "answers": ["b"]}"#;
        assert_eq!(count(SetKind::Questions, &format!("{good}\n\n{good}\n")), Ok(2));
        let wrong = count(SetKind::Questions, &format!("{good}\n{{\"question\": \"a\"}}"));
        assert!(wrong.unwrap_err().starts_with("line 2:"));
        assert!(count(SetKind::Examples, good).is_err());

        let text: String = (0..25).map(|n| format!("{n}\n")).collect();
        let (data, held, kept) = split(&text);
        assert_eq!((held.as_str(), kept, data.lines().count()), ("9\n19\n", 2, 23));
    }

    #[test]
    fn what_asks_the_same_is_not_both_learned_and_held_back() {
        let talk = |ask: &str, answer: &str| {
            json!({ "messages": [{ "role": "user", "content": ask },
                { "role": "assistant", "content": answer }] })
            .to_string()
        };
        let lines: Vec<String> = (0..30)
            .flat_map(|n| {
                [talk(&format!("What is {n}?"), "a"), talk(&format!("what  is {n}?"), "b")]
            })
            .collect();

        let (data, held, kept) = split(&lines.join("\n"));

        let asked = |text: &str| text.lines().map(asks).collect::<HashSet<_>>();
        assert_eq!((data.lines().count(), kept), (27, 3));
        assert!(asked(&data).is_disjoint(&asked(&held)));
    }

    #[test]
    fn a_run_that_went_on_from_earlier_shows_one_course() {
        let step = |n: u64, hard: f64| json!({ "kind": "step", "step": n, "hard": hard });
        let begin = |n: u64| json!({ "kind": "begin", "step": n });
        let log = [begin(0), step(1, 9.0), step(2, 8.0), step(3, 7.0), begin(1), step(2, 5.0)];

        let left: Vec<_> = as_it_went(log.into_iter()).iter().map(|l| l["hard"].clone()).collect();

        assert_eq!(left, [json!(null), json!(9.0), json!(null), json!(5.0)]);
    }
}
