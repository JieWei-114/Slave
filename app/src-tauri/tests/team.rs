//! A lead and its helpers, through the real tool. This one program is the test, the tool (as
//! Slave's own program is) and a stand-in for the Claude CLI that does what its message says.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use slave_core::rules::Rule;
use slave_core::runtime::{Event, Notice, Runtime, Timing};
use slave_core::types::{Item, ItemKind, Spent, ToolStatus};
use tokio::sync::mpsc;

fn say(line: Value) {
    println!("{line}");
    std::io::stdout().flush().unwrap();
}

fn answer(text: &str) {
    say(json!({"type": "assistant", "parent_tool_use_id": null, "message": {
        "id": uuid(), "content": [{"type": "text", "text": text}]}}));
}

fn uuid() -> String {
    format!("{:?}", Instant::now())
}

/// Calls a tool as a client would: starts its program and speaks MCP with it. Gives the names of
/// the tools there are, and the answer.
fn call(config: &str, server: &str, wanted: &str, arguments: &Value) -> (String, String) {
    let config: Value = serde_json::from_str(config).unwrap();
    let server = &config["mcpServers"][server];
    let args: Vec<&str> =
        server["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    let mut tool = Command::new(server["command"].as_str().unwrap())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = tool.stdin.take().unwrap();
    let mut lines = BufReader::new(tool.stdout.take().unwrap()).lines();
    let mut ask = |id: u64, method: &str, params: Value| {
        writeln!(stdin, "{}", json!({"id": id, "method": method, "params": params})).unwrap();
        serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap()["result"].clone()
    };
    ask(1, "initialize", json!({"protocolVersion": "2025-06-18"}));
    let list = ask(2, "tools/list", json!({}));
    let names: Vec<_> =
        list["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    let done = ask(3, "tools/call", json!({"name": wanted, "arguments": arguments}));
    (names.join(","), done["content"][0]["text"].as_str().unwrap().into())
}

fn agent(args: &[String]) {
    let config = args.iter().find_map(|a| a.strip_prefix("--mcp-config="));
    let resumed = args.iter().any(|a| a.starts_with("--resume="));
    say(json!({"type": "system", "subtype": "init", "session_id": uuid()}));
    let mut lines = std::io::stdin().lock().lines();
    while let Some(Ok(line)) = lines.next() {
        let line: Value = serde_json::from_str(&line).unwrap();
        let Some(text) = line["message"]["content"].as_str() else { continue };
        if args.iter().any(|a| a == "--model=broken") {
            std::process::exit(3);
        }
        let message = text.rsplit("new message:\n\n").next().unwrap();
        if message.contains("please sleep") {
            std::thread::sleep(Duration::from_secs(15));
        }
        if text.starts_with("You check") {
            answer(if resumed { "OK, repaired" } else { "**PROBLEM** f:1 is wrong" });
            say(json!({"type": "result", "subtype": "success"}));
            continue;
        }
        let task = message.rsplit("The task:\n\n").next().unwrap();
        let (verb, rest) = task.split_once(' ').unwrap_or((task, ""));
        match verb {
            "delegate" => {
                let tasks: Value = serde_json::from_str(rest).unwrap();
                let config = config.expect("a lead has the tool");
                let (names, told) = call(config, "team", "delegate", &json!({"tasks": tasks}));
                assert_eq!(names, "delegate");
                answer(&told);
            }
            "conduit" => {
                let servers = config.unwrap_or("{}");
                if servers.contains("slave_conduit") {
                    let (names, told) = call(servers, "slave_conduit", rest, &json!({}));
                    answer(&format!("{names}: {told} {}", args.join(" ").contains("k3y")));
                } else {
                    answer("no Conduit");
                }
            }
            "write" => {
                say(json!({"type": "control_request", "request_id": uuid(), "request": {
                    "subtype": "can_use_tool", "tool_name": "Write", "tool_use_id": "w",
                    "input": {"file_path": rest, "content": "x"}}}));
                let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                let allowed = reply["response"]["response"]["behavior"] == "allow";
                if allowed {
                    // long enough for another to get in between, if it could
                    let busy = format!("{rest}.busy");
                    assert!(!std::fs::exists(&busy).unwrap(), "two change files at once");
                    std::fs::write(&busy, "").unwrap();
                    std::thread::sleep(Duration::from_millis(300));
                    std::fs::remove_file(&busy).unwrap();
                    std::fs::write(rest, "x").unwrap();
                }
                say(json!({"type": "user", "message": {"content": [{"type": "tool_result",
                    "tool_use_id": "w", "is_error": !allowed, "content": ""}]}}));
                answer(&format!("allowed: {allowed}"));
            }
            "sleep" => {
                std::thread::sleep(Duration::from_millis(rest.parse().unwrap()));
                answer("slept");
            }
            "see" => {
                let there = |file: &&str| std::fs::exists(file).unwrap();
                answer(&rest.split(' ').filter(there).collect::<Vec<_>>().join(" "));
            }
            "remember" => answer(if resumed { "I was here before" } else { "I am new" }),
            _ => answer(&format!(
                "{} tool, told: {text}",
                if config.is_some() { "has" } else { "no" }
            )),
        }
        for event in [
            json!({"type": "message_start", "message": {"id": uuid(), "usage": {
                "input_tokens": 1, "cache_creation_input_tokens": 9, "cache_read_input_tokens": 100}}}),
            json!({"type": "message_delta", "usage": {"output_tokens": 3}}),
            json!({"type": "message_delta", "usage": {"output_tokens": 5}}),
        ] {
            say(json!({"type": "stream_event", "parent_tool_use_id": null, "event": event}));
        }
        say(json!({"type": "result", "subtype": "success"}));
    }
}

struct Bench {
    runtime: Arc<Runtime>,
    notices: mpsc::UnboundedReceiver<Notice>,
    lead: String,
    project: PathBuf,
    _dir: tempfile::TempDir,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("project");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let program = dir.path().join("agent");
    let itself = std::env::current_exe().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' agent \"$@\"\n", itself.display()))
        .unwrap();
    std::process::Command::new("chmod").arg("+x").arg(&program).status().unwrap();
    let agent = |id: &str| json!({"id": id, "name": id, "kind": "claude_cli", "program": program, "model": id});
    let config = json!({"blocked": [], "agents": [agent("lead"), agent("cheap"), agent("other"), agent("broken")]});
    std::fs::write(data.join("config.json"), config.to_string()).unwrap();
    let (sender, notices) = mpsc::unbounded_channel();
    let timing = Timing { stop: Duration::from_millis(300), ..Timing::default() };
    let runtime = Runtime::new(&data, timing, Box::new(move |n| drop(sender.send(n)))).unwrap();
    let lead = runtime.create(&project.display().to_string(), "lead").unwrap().id;
    runtime.set_team(&lead, &["cheap".into()]).unwrap();
    Bench { runtime, notices, lead, project, _dir: dir }
}

impl Bench {
    async fn next<T>(&mut self, pick: impl Fn(&Notice) -> Option<T>) -> T {
        let wait = async {
            loop {
                let notice = self.notices.recv().await.expect("the runtime is alive");
                if let Some(found) = pick(&notice) {
                    return found;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait).await.expect("it never came")
    }

    /// Sends to the lead and allows all that is asked, by whomever. Gives the turn's items and the
    /// number of questions.
    async fn turn(&mut self, tasks: Value) -> (Vec<Item>, usize) {
        let before = self.runtime.open(&self.lead).unwrap().1.len();
        self.runtime.send(&self.lead, &format!("delegate {tasks}")).unwrap();
        let lead = self.lead.clone();
        let mut asked = 0;
        loop {
            let question = self
                .next(|n| match &n.event {
                    Event::Running { running: false } if n.chat == lead => Some(None),
                    Event::Item { item } => {
                        Some(Some((n.chat.clone(), item.tool.as_ref()?.approval.clone()?)))
                    }
                    _ => None,
                })
                .await;
            let Some((chat, approval)) = question else {
                return (self.runtime.open(&self.lead).unwrap().1.split_off(before + 1), asked);
            };
            asked += 1;
            self.runtime.decide(&chat, &approval, true, false);
        }
    }

    fn path(&self, name: &str) -> String {
        self.project.join(name).display().to_string()
    }
}

fn statuses(items: &[Item]) -> Vec<ToolStatus> {
    items.iter().filter_map(|i| i.member.as_ref()).map(|m| m.status).collect()
}

async fn the_lead_gets_conclusions_and_a_helper_cannot_have_helpers() {
    let mut b = bench();

    let (items, _) = b.turn(json!([{"agent": "cheap", "task": "look around"}])).await;
    let (refused, _) = b.turn(json!([{"agent": "other", "task": "look around"}])).await;

    assert_eq!(statuses(&items), [ToolStatus::Done]);
    assert_eq!(items.last().unwrap().text, format!("## Helper 1, cheap\n{}", items[0].text));
    assert!(items[0].text.starts_with("no tool, told:"), "{}", items[0].text);
    assert_eq!(statuses(&refused), [], "only those the user picked");
    assert!(refused.last().unwrap().text.contains("not in the team"));
}

async fn a_follow_up_goes_to_the_same_helper_and_every_token_is_counted() {
    let mut b = bench();
    let spent = Spent { fresh: 10, cached: 100, written: 5 };
    let ask = |n: Option<usize>| json!([{"agent": "cheap", "task": "remember", "follow_up": n}]);

    let (first, _) = b.turn(ask(None)).await;
    let (again, _) = b.turn(ask(Some(1))).await;
    let (new, _) = b.turn(ask(None)).await;
    let (missing, _) = b.turn(ask(Some(9))).await;

    assert_eq!(first[0].text, "I am new");
    assert_eq!(again[0].text, "I was here before");
    assert_eq!(new[0].text, "I am new");
    assert!(missing[0].text.contains("there is no helper 9"));
    let member = |items: &[Item]| items[0].member.clone().unwrap();
    assert_eq!((member(&first).chat, 2), (member(&again).chat, member(&again).turn));
    assert_eq!(member(&again).spent, spent, "only what this question cost");
    let lead = b.runtime.open(&b.lead).unwrap().0;
    assert_eq!(lead.spent, spent + spent + spent + spent);
}

async fn the_rules_pick_the_agent_the_next_one_and_the_checker() {
    let mut b = bench();
    let rule = |work: &str, agents: &[&str], check: Option<&str>| Rule {
        work: work.into(),
        agents: agents.iter().map(|a| (*a).to_owned()).collect(),
        check: check.map(Into::into),
    };
    let rules = vec![rule("read", &["broken", "cheap"], Some("other"))];
    b.runtime.set_rules(rules.clone()).unwrap();
    assert!(b.runtime.set_rules(vec![rule("x", &["cheap"], Some("cheap"))]).is_err());
    assert!(b.runtime.set_rules(vec![rule("x", &["gone"], None)]).is_err());
    assert_eq!(b.runtime.rules().unwrap(), rules, "a refused change changes nothing");
    let team = ["broken", "cheap", "other"].map(String::from);
    b.runtime.set_team(&b.lead, &team).unwrap();

    let (items, _) = b.turn(json!([{"work": "read", "task": "remember"}])).await;

    let steps: Vec<(String, String, ToolStatus)> = items
        .iter()
        .filter_map(|i| i.member.clone())
        .map(|m| (m.agent, m.note, m.status))
        .collect();
    let done = |agent: &str, note: &str| (agent.into(), note.into(), ToolStatus::Done);
    assert_eq!(
        steps,
        [
            ("broken".into(), String::new(), ToolStatus::Failed),
            done("cheap", "instead of broken"),
            done("other", "checks cheap"),
            done("cheap", "after other's check"),
            done("other", "checks cheap"),
        ]
    );
    let told = &items.last().unwrap().text;
    assert!(told.contains("PROBLEM") && told.contains("OK, repaired"), "{told}");

    // only those picked for this chat, whatever the rules say
    b.runtime.set_team(&b.lead, &["cheap".into()]).unwrap();
    let (items, _) = b.turn(json!([{"work": "read", "task": "remember"}])).await;
    assert_eq!(statuses(&items), [ToolStatus::Done], "no first one, no checker");
}

async fn in_a_discussion_each_answers_alone_then_reads_the_others_and_the_lead_concludes() {
    let mut b = bench();
    b.runtime.set_team(&b.lead, &["cheap".into(), "other".into(), "broken".into()]).unwrap();
    let lead = b.lead.clone();

    b.runtime.discuss(&lead, "tabs or spaces", &[]).unwrap();
    assert!(b.runtime.send(&lead, "hi").is_err(), "busy");
    b.next(|n| {
        (n.chat == lead && matches!(n.event, Event::Running { running: false })).then_some(())
    })
    .await;

    let (_, items, running) = b.runtime.open(&lead).unwrap();
    assert!(!running);
    let texts: Vec<&str> =
        items.iter().filter(|i| i.member.is_some()).map(|i| i.text.as_str()).collect();
    assert_eq!(texts.len(), 5, "three answers, and two replies: one of them failed");
    assert!(texts[..2].iter().all(|t| t.contains("tabs or spaces") && !t.contains("## ")));
    assert!(texts[3].contains("## other") && !texts[3].contains("## cheap"), "{}", texts[3]);
    assert!(texts[4].contains("## cheap") && !texts[4].contains("## other"));
    let end = &items.last().unwrap().text;
    assert!(end.contains("Write the conclusion") && end.contains("replies to the others"), "{end}");
}

async fn a_discussion_can_be_stopped_and_the_chat_goes_on() {
    let mut b = bench();
    let lead = b.lead.clone();
    b.runtime.discuss(&lead, "please sleep", &[]).unwrap();
    b.next(|n| {
        (n.chat != lead && matches!(n.event, Event::Running { running: true })).then_some(())
    })
    .await;

    b.runtime.stop(&lead);
    for _ in 0..2 {
        b.next(|n| match &n.event {
            Event::Item { item } => {
                (item.member.as_ref()?.status == ToolStatus::Failed).then_some(())
            }
            _ => None,
        })
        .await;
    }

    let (_, items, running) = b.runtime.open(&lead).unwrap();
    assert!(!running && items.iter().all(|i| i.kind != ItemKind::Text), "no conclusion: {items:?}");
    let (after, _) = b.turn(json!([{"agent": "cheap", "task": "remember"}])).await;
    assert_eq!(statuses(&after), [ToolStatus::Done]);
}

async fn looking_never_changes_files_and_changing_asks_and_takes_turns() {
    let mut b = bench();
    let file = b.path("f");

    let (looked, asked) =
        b.turn(json!([{"agent": "cheap", "task": format!("write {file}")}])).await;
    assert_eq!(asked, 0, "refused without the user");
    assert!(looked[0].text.contains("allowed: false") && looked[0].text.contains("Not allowed: f"));
    assert!(!std::fs::exists(&file).unwrap());

    let task = json!({"agent": "cheap", "task": format!("write {file}"), "changes": true});
    let (changed, asked) = b.turn(json!([task, task])).await;
    assert_eq!(asked, 2);
    assert_eq!(statuses(&changed), [ToolStatus::Done, ToolStatus::Done], "{changed:?}");
    assert!(changed[1].text.contains("Files it changed: f"), "{}", changed[1].text);
}

/// A git project with a commit, a change that is not in it, and a file git ignores.
fn in_git(b: &Bench) {
    let git = |args: &str| {
        let done = Command::new("git").arg("-C").arg(&b.project).args(args.split(' ')).output();
        assert!(done.unwrap().status.success(), "{args}");
    };
    for (name, text) in [("f", "1\n"), ("g", "1\n"), (".gitignore", "installed\n")] {
        std::fs::write(b.path(name), text).unwrap();
    }
    git("init -q");
    git("add .");
    git("-c user.name=t -c user.email=t@t commit -qm first");
    std::fs::write(b.path("g"), "not committed\n").unwrap();
    std::fs::create_dir(b.path("installed")).unwrap();
    std::fs::write(b.path("installed/x"), "").unwrap();
}

fn all_files(folder: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = vec![];
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(all_files(&path));
        } else {
            files.push((path.clone(), std::fs::read(path).unwrap()));
        }
    }
    files.sort();
    files
}

impl Bench {
    /// Until this many changes wait for the user: their items, by the file each changed.
    async fn changes(&mut self, tasks: Value, wanted: usize) -> Vec<(String, String)> {
        self.runtime.send(&self.lead, &format!("delegate {tasks}")).unwrap();
        let mut waiting = vec![];
        while waiting.len() < wanted {
            let found = self.next(|n| match &n.event {
                Event::Item { item } => {
                    assert!(item.tool.as_ref().is_none_or(|t| t.approval.is_none()), "it asked");
                    let change = item.member.as_ref()?.change.as_ref()?;
                    Some((change.files.join(" "), item.id.clone()))
                }
                _ => None,
            });
            waiting.push(found.await);
        }
        waiting.sort();
        waiting
    }

    async fn told(&mut self) -> String {
        let lead = self.lead.clone();
        self.next(|n| {
            (n.chat == lead && matches!(n.event, Event::Running { running: false })).then_some(())
        })
        .await;
        self.runtime.open(&lead).unwrap().1.pop().unwrap().text
    }
}

async fn several_change_files_at_once_and_only_what_the_user_takes_comes_in() {
    let mut b = bench();
    in_git(&b);
    let repository = all_files(&b.project.join(".git"));
    let write =
        |file: &str| json!({"agent": "cheap", "task": format!("write {file}"), "changes": true});

    // by its full path, as leads do
    let waiting = b.changes(json!([write(&b.path("f")), write("new")]), 2).await;

    assert_eq!([&waiting[0].0, &waiting[1].0], ["f", "new"], "the user's own change is not theirs");
    assert_eq!(std::fs::read_to_string(b.path("f")).unwrap(), "1\n");
    // the user goes on working in the meantime
    std::fs::write(b.path("mine"), "").unwrap();
    b.runtime.settle(&b.lead, &waiting[0].1, true, "You").await.unwrap();
    assert!(b.runtime.settle(&b.lead, &waiting[0].1, true, "You").await.is_err(), "once is enough");
    b.runtime.settle(&b.lead, &waiting[1].1, false, "You").await.unwrap();
    let told = b.told().await;

    assert!(told.contains("took its changes; now in the folder: f]"), "{told}");
    assert!(told.contains("left them out"), "{told}");
    assert_eq!(std::fs::read_to_string(b.path("f")).unwrap(), "x");
    assert_eq!(std::fs::read_to_string(b.path("g")).unwrap(), "not committed\n");
    assert!(std::fs::exists(b.path("mine")).unwrap() && !std::fs::exists(b.path("new")).unwrap());
    assert!(repository == all_files(&b.project.join(".git")), "the repository was written to");
    let left = std::fs::read_dir(b._dir.path().join("data/copies")).unwrap().count();
    assert_eq!(left, 0, "copies are left behind");
    let again = json!([{"agent": "cheap", "task": "remember", "follow_up": 1}]);
    b.runtime.send(&b.lead, &format!("delegate {again}")).unwrap();
    assert!(b.told().await.contains("I am new"), "its conversation was held in the copy");
}

async fn a_change_that_clashes_writes_nothing_and_the_lead_is_told() {
    let mut b = bench();
    in_git(&b);
    let write =
        |file: &str| json!({"agent": "cheap", "task": format!("write {file}"), "changes": true});
    let waiting = b.changes(json!([write("f"), write("new")]), 2).await;
    std::fs::write(b.path("f"), "mine\n").unwrap();

    b.runtime.settle(&b.lead, &waiting[0].1, true, "You").await.unwrap();
    assert_eq!(std::fs::read_to_string(b.path("f")).unwrap(), "mine\n");
    b.runtime.settle(&b.lead, &waiting[0].1, false, "You").await.unwrap();
    b.runtime.settle(&b.lead, &waiting[1].1, true, "You").await.unwrap();

    let told = b.told().await;
    assert!(told.contains("same lines as what is there now, in f."), "{told}");
    assert_eq!(std::fs::read_to_string(b.path("new")).unwrap(), "x");
}

async fn a_copy_has_no_closed_folder_and_no_way_out() {
    let mut b = bench();
    in_git(&b);
    let outside = b._dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, b.path("out")).unwrap();
    std::fs::create_dir(b.path("secret")).unwrap();
    std::fs::write(b.path("secret/x"), "").unwrap();
    b.runtime.set_folder(&b.path("secret"), slave_core::runtime::desk::Access::None).unwrap();
    let task = |text: &str| json!({"agent": "cheap", "task": text, "changes": true});
    let tasks = json!([task("write out/f"), task("see f installed/x secret/x")]);

    b.runtime.send(&b.lead, &format!("delegate {tasks}")).unwrap();
    let told = b.told().await;

    assert!(told.contains("allowed: false") && !outside.join("f").exists(), "{told}");
    assert!(told.contains("\nf installed/x\n"), "{told}");
    assert_eq!(told.matches("it changed no file").count(), 2, "{told}");
    assert!(std::fs::exists(b.path("secret/x")).unwrap());
}

async fn helpers_that_look_work_at_the_same_time() {
    let mut b = bench();
    let started = Instant::now();
    let task = json!({"agent": "cheap", "task": "sleep 1500"});

    let (items, _) = b.turn(json!([task, task, task])).await;

    assert_eq!(statuses(&items), [ToolStatus::Done; 3]);
    assert!(started.elapsed() < Duration::from_millis(4000), "{:?}", started.elapsed());
}

async fn stop_ends_the_helpers_and_those_still_waiting_never_start() {
    let mut b = bench();
    let task = json!({"agent": "cheap", "task": "sleep 15000"});
    let tasks = json!([task, task, task, task]);
    b.runtime.send(&b.lead, &format!("delegate {tasks}")).unwrap();
    let lead = b.lead.clone();
    b.next(|n| matches!(n.event, Event::Running { running: true } if n.chat != lead).then_some(()))
        .await;

    b.runtime.stop(&lead);
    let mut ended = 0;
    while ended < 4 {
        b.next(|n| match &n.event {
            Event::Item { item } if n.chat == lead => {
                (item.member.as_ref()?.status == ToolStatus::Failed).then_some(())
            }
            _ => None,
        })
        .await;
        ended += 1;
    }

    let (_, items, running) = b.runtime.open(&lead).unwrap();
    assert!(!running);
    let not_started = items.iter().filter(|i| i.text.starts_with("Not started")).count();
    assert!(not_started >= 1, "{items:?}");
    let chats = b.runtime.chats().unwrap();
    assert!(chats.iter().all(|c| !b.runtime.open(&c.id).unwrap().2), "one is still running");
}

async fn a_lead_that_keeps_delegating_is_held_back_and_deleting_takes_the_helpers_along() {
    let mut b = bench();
    let six = Value::Array(vec![json!({"agent": "cheap", "task": "hi"}); 7]);

    let (items, _) = b.turn(six).await;
    assert!(items.last().unwrap().text.contains("1 to 6 tasks"));
    b.turn(json!([{"agent": "cheap", "task": "hi"}])).await;
    assert_eq!(b.runtime.chats().unwrap().len(), 2);
    let child = b.runtime.chats().unwrap().into_iter().find(|c| c.parent.is_some()).unwrap();
    assert!(b.runtime.send(&child.id, "hi").is_err(), "the user writes to the lead");
    let kinds: Vec<_> = b.runtime.open(&child.id).unwrap().1.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [ItemKind::User, ItemKind::Text]);

    b.runtime.delete(&b.lead).unwrap();

    assert!(b.runtime.chats().unwrap().is_empty());
}

/// A stand-in for Conduit: takes one key, and forgets its sessions when told to.
async fn conduit(forget: Arc<std::sync::atomic::AtomicBool>) -> String {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    let answer = move |headers: HeaderMap, body: String| async move {
        let has = |name: &str, value: &str| headers.get(name).is_some_and(|v| v == value);
        if !has("authorization", "Bearer k3y") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let request: Value = serde_json::from_str(&body).unwrap();
        let method = request["method"].as_str().unwrap().to_owned();
        if method == "tools/call" && forget.swap(false, std::sync::atomic::Ordering::SeqCst)
            || method != "initialize" && !has("mcp-session-id", "s1")
        {
            return StatusCode::NOT_FOUND.into_response();
        }
        let result = match method.as_str() {
            "tools/list" => json!({"tools": [{"name": "briefing"}, {"name": "db_read"}]}),
            "tools/call" => {
                json!({"content": [{"type": "text", "text": request["params"].to_string()}]})
            }
            _ => json!({}),
        };
        let answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        ([("mcp-session-id", "s1")], format!("event: message\ndata: {answer}\n\n")).into_response()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = axum::Router::new().route("/mcp", axum::routing::post(answer));
    tokio::spawn(async move { axum::serve(listener, router).await });
    url
}

async fn an_agent_uses_conduit_without_its_key_and_only_what_it_was_given() {
    let mut b = bench();
    let forget = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let url = conduit(forget.clone()).await;
    let say = async |b: &mut Bench, text: &str| {
        b.runtime.send(&b.lead, text).unwrap();
        b.next(|n| matches!(n.event, Event::Running { running: false }).then_some(())).await;
        b.runtime.open(&b.lead).unwrap().1.last().unwrap().text.clone()
    };
    assert_eq!(say(&mut b, "conduit briefing").await, "no Conduit", "off until it is turned on");
    let mut config = (*b.runtime.config()).clone();
    config.conduit.on = true;
    config.conduit.url = url;
    b.runtime.set_config(config.clone()).unwrap();
    assert_eq!(say(&mut b, "conduit briefing").await, "no Conduit", "without a key, too");
    b.runtime.set_conduit_key(" Bearer k3y\n").unwrap();

    // Conduit was started anew in the meantime
    forget.store(true, std::sync::atomic::Ordering::SeqCst);
    let told = say(&mut b, "conduit briefing").await;
    assert!(told.starts_with("briefing: ") && told.ends_with(" false"), "{told}");
    assert!(told.contains(&format!("\"folder\":\"{}\"", b.project.display())), "{told}");
    let refused = say(&mut b, "conduit db_read").await;
    assert!(refused.contains("did not give you `db_read`"), "{refused}");

    config.conduit.url = "http://127.0.0.1:9/mcp".into();
    b.runtime.set_config(config.clone()).unwrap();
    assert_eq!(say(&mut b, "conduit briefing").await, ": Conduit is not open false", "it goes on");
    config.conduit.url = "http://example.com/mcp".into();
    assert!(b.runtime.set_config(config).is_err(), "the key stays on this machine");
}

fn main() {
    slave_core::run_if_asked();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "agent") {
        return agent(&args);
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    macro_rules! run {
        ($($test:ident),*) => {$(
            runtime.block_on($test());
            println!("test {} ... ok", stringify!($test));
        )*};
    }
    run!(
        the_lead_gets_conclusions_and_a_helper_cannot_have_helpers,
        an_agent_uses_conduit_without_its_key_and_only_what_it_was_given,
        a_follow_up_goes_to_the_same_helper_and_every_token_is_counted,
        the_rules_pick_the_agent_the_next_one_and_the_checker,
        in_a_discussion_each_answers_alone_then_reads_the_others_and_the_lead_concludes,
        a_discussion_can_be_stopped_and_the_chat_goes_on,
        looking_never_changes_files_and_changing_asks_and_takes_turns,
        helpers_that_look_work_at_the_same_time,
        several_change_files_at_once_and_only_what_the_user_takes_comes_in,
        a_change_that_clashes_writes_nothing_and_the_lead_is_told,
        a_copy_has_no_closed_folder_and_no_way_out,
        stop_ends_the_helpers_and_those_still_waiting_never_start,
        a_lead_that_keeps_delegating_is_held_back_and_deleting_takes_the_helpers_along
    );
}
