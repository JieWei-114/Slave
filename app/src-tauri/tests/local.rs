//! The local agent end to end, in its real lock, with a stand-in for the model. This one program
//! is the test, the agent (as Slave's own program is) and the model's server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use slave_core::runtime::exam::Mark;
use slave_core::runtime::{Event, Notice, Runtime, Timing};
use slave_core::types::{Item, ItemKind, ToolStatus};
use tokio::sync::mpsc;

/// Answers by what the last message says: a user's `call NAME {json}` becomes a tool call, a
/// tool's result is repeated as text.
fn model(port: u16) {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    // the model itself must not reach out either
    let out = TcpStream::connect_timeout(&"1.1.1.1:443".parse().unwrap(), Duration::from_secs(2));
    println!("model reached out: {}", out.is_ok());
    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || answer(stream));
    }
}

fn answer(mut stream: TcpStream) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let (mut line, mut length) = (String::new(), 0);
    reader.read_line(&mut line).ok()?;
    let health = line.starts_with("GET");
    while line.trim() != "" {
        line.clear();
        reader.read_line(&mut line).ok()?;
        if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
    }
    let kind = if health { "application/json" } else { "text/event-stream" };
    write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n").ok()?;
    if health {
        return write!(stream, "{{}}").ok();
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let body: Value = serde_json::from_slice(&body).ok()?;
    let last = body["messages"].as_array()?.last()?.clone();
    let text = last["content"].as_str()?;
    let text = text.rsplit("new message:\n\n").next()?;
    let mut send = |delta: Value, end: Value| {
        let data = json!({ "choices": [{ "delta": delta, "finish_reason": end }] });
        write!(stream, "data: {data}\n\n").and_then(|()| stream.flush()).ok()
    };
    if text == "talk forever" {
        loop {
            send(json!({ "content": "la " }), Value::Null)?;
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    match text.strip_prefix("call ").and_then(|c| c.split_once(' ')) {
        Some((name, arguments)) if last["role"] == "user" => {
            let call = json!({ "id": "c", "function": { "name": name, "arguments": arguments } });
            send(json!({ "tool_calls": [call] }), json!("tool_calls"))?;
        }
        _ => send(json!({ "content": format!("RESULT {text}") }), json!("stop"))?,
    }
    let usage = json!({ "choices": [], "usage": { "total_tokens": 1234 } });
    write!(stream, "data: {usage}\n\ndata: [DONE]\n\n").ok()
}

struct Bench {
    runtime: Arc<Runtime>,
    notices: mpsc::UnboundedReceiver<Notice>,
    chat: String,
    project: PathBuf,
    dir: tempfile::TempDir,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join("project");
    let (data, weights) = (dir.path().join("data"), dir.path().join("weights"));
    for folder in [&project, &data, &weights] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(weights.join("config.json"), "{}").unwrap();
    std::fs::write(weights.join("model.safetensors"), "").unwrap();
    std::fs::write(project.join("a.txt"), "one\ntwo\n").unwrap();
    let server = std::env::current_exe().unwrap();
    let config = json!({ "blocked": [], "agents": [
        { "id": "local", "name": "Local", "kind": "local", "program": server, "model": weights },
        { "id": "online", "name": "Online", "kind": "claude_cli", "program": "/usr/bin/true" }] });
    std::fs::write(data.join("config.json"), config.to_string()).unwrap();
    let (sender, notices) = mpsc::unbounded_channel();
    let sink = Box::new(move |n| drop(sender.send(n)));
    let runtime = Runtime::new(&data, Timing::default(), sink).unwrap();
    let chat = runtime.create(&project.display().to_string(), "local").unwrap().id;
    Bench { runtime, notices, chat, project, dir }
}

impl Bench {
    async fn next<T>(&mut self, pick: impl Fn(&Event) -> Option<T>) -> T {
        let wait = async {
            loop {
                let notice = self.notices.recv().await.expect("the runtime is alive");
                if let Some(found) = pick(&notice.event) {
                    return found;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait).await.expect("it never came")
    }

    /// Sends, allows or refuses what is asked, and gives the finished turn's items.
    async fn turn(&mut self, text: &str, allow: bool) -> Vec<Item> {
        let before = self.runtime.open(&self.chat).unwrap().1.len();
        self.runtime.send(&self.chat, text).unwrap();
        loop {
            let asked = self
                .next(|e| match e {
                    Event::Running { running: false } => Some(None),
                    Event::Item { item } => item.tool.as_ref()?.approval.clone().map(Some),
                    _ => None,
                })
                .await;
            match asked {
                Some(approval) => self.runtime.decide(&self.chat, &approval, allow, false),
                None => return self.runtime.open(&self.chat).unwrap().1.split_off(before + 1),
            }
        }
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.project.join(name)).unwrap_or_default()
    }
}

fn said(items: &[Item]) -> &str {
    &items.iter().rfind(|i| i.kind == ItemKind::Text).expect("an answer").text
}

fn call(name: &str, args: Value) -> String {
    format!("call {name} {args}")
}

async fn it_reads_by_itself_and_changes_only_what_is_allowed() {
    let mut b = bench();
    let edit = call("edit_file", json!({"path": "a.txt", "old": "two", "new": "2"}));

    let read = b.turn(&call("read_file", json!({"path": "a.txt"})), false).await;
    let refused = b.turn(&edit, false).await;
    let after_refusal = b.file("a.txt");
    let allowed = b.turn(&edit, true).await;

    assert!(said(&read).contains("one\ntwo"), "{read:?}");
    assert_eq!(read[0].tool.as_ref().unwrap().status, ToolStatus::Done);
    assert_eq!(refused[0].tool.as_ref().unwrap().status, ToolStatus::Denied);
    assert_eq!(after_refusal, "one\ntwo\n");
    assert_eq!(allowed[0].tool.as_ref().unwrap().status, ToolStatus::Done);
    assert_eq!(b.file("a.txt"), "one\n2\n");
    assert_eq!(b.runtime.open(&b.chat).unwrap().0.usage.context_used, Some(1234));
    let overview = b.runtime.overview(1).unwrap();
    assert!(overview.local.is_some(), "the model is still in memory");
    assert_eq!(overview.spending[0].agent, "local");
}

async fn a_command_the_user_allows_still_has_no_network() {
    let mut b = bench();
    // a service of this machine that nobody opened to the agent
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let try_all = format!(
        "nc -z -G 3 1.1.1.1 443 && echo OUT-IP; nc -z -G 3 127.0.0.1 {port} && echo OUT-LOCAL; \
         host -W 2 example.com 8.8.8.8 >/dev/null && echo OUT-DNS; \
         sandbox-exec -p '(version 1)(allow default)' nc -z -G 3 1.1.1.1 443 && echo OUT-UNLOCKED; \
         open -g https://example.com 2>/dev/null && echo OUT-BROWSER; echo tried"
    );

    let items = b.turn(&call("run", json!({ "command": try_all })), true).await;

    let output = items[0].tool.as_ref().unwrap().output.clone().unwrap();
    assert!(output.contains("tried") && !output.contains("OUT-"), "{output}");
    let log = std::fs::read_to_string(b.dir.path().join("data/model.log")).unwrap();
    assert!(log.contains("model reached out: false"), "{log}");
}

async fn stop_ends_the_command_and_the_chat_goes_on() {
    let mut b = bench();
    b.runtime.send(&b.chat, &call("run", json!({"command": "echo $$ > pid; sleep 50"}))).unwrap();
    let approval = b
        .next(|e| match e {
            Event::Item { item } => item.tool.as_ref()?.approval.clone(),
            _ => None,
        })
        .await;
    b.runtime.decide(&b.chat, &approval, true, false);
    while b.file("pid").trim().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    b.runtime.stop(&b.chat);
    b.next(|e| matches!(e, Event::Running { running: false }).then_some(())).await;
    let next = b.turn("hello", false).await;
    b.runtime.send(&b.chat, "talk forever").unwrap();
    b.next(|e| matches!(e, Event::Delta { .. }).then_some(())).await;
    let asked = Instant::now();
    b.runtime.stop(&b.chat);
    b.next(|e| matches!(e, Event::Running { running: false }).then_some(())).await;

    assert!(asked.elapsed() < Duration::from_secs(2), "it stops by itself, not by force");
    assert_eq!(said(&next), "RESULT hello");
    let pid = b.file("pid");
    let alive = std::process::Command::new("kill").args(["-0", pid.trim()]).output().unwrap();
    assert!(!alive.status.success(), "the command is still running");
}

async fn an_offline_folder_is_closed_to_online_agents() {
    let b = bench();
    let project = b.project.display().to_string();
    std::fs::create_dir(b.project.join("inner")).unwrap();
    let inner = b.project.join("inner").display().to_string();
    let online = b.runtime.create(&project, "online").unwrap().id;

    b.runtime.set_offline(&project, true).unwrap();

    assert!(b.runtime.create(&project, "online").is_err());
    assert!(b.runtime.create(&inner, "online").is_err());
    assert!(b.runtime.send(&online, "hi").is_err());
    assert!(b.runtime.switch(&b.chat, "online").is_err());
    assert!(b.runtime.switch(&online, "local").is_ok());
    b.runtime.set_offline(&project, false).unwrap();
    assert!(b.runtime.create(&inner, "online").is_ok());
}

async fn in_an_exam_it_runs_commands_unasked_and_writes_only_in_its_copy() {
    let b = bench();
    let outside = b.project.join("out.txt");
    let command =
        format!("echo x > in.txt; echo x > {} && echo OUT; echo tried", outside.display());
    let task = format!("new message:\n\n{}", call("run", json!({ "command": command })));
    let exercise = json!({ "id": "e", "work": "w", "name": "e", "task": task,
        "folder": b.project, "check": { "kind": "command", "command": "cat in.txt" } });
    b.runtime.set_exercises(vec![serde_json::from_value(exercise).unwrap()]).unwrap();

    b.runtime.start_exam(&["e".into()], &["local".into()]).await.unwrap();
    let begun = Instant::now();
    while b.runtime.exam().is_some() {
        assert!(begun.elapsed() < Duration::from_secs(20), "it never ended");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let attempt = b.runtime.attempts().unwrap().remove(0);
    assert_eq!(attempt.mark, Mark::Passed, "{attempt:?}");
    assert_eq!(b.runtime.overview(1).unwrap().local, None, "its memory is given back");
    assert!(attempt.answer.contains("tried") && !attempt.answer.contains("OUT"), "{attempt:?}");
    assert!(!outside.exists());
}

fn main() {
    slave_core::run_if_asked();
    let args: Vec<String> = std::env::args().collect();
    if let Some(at) = args.iter().position(|a| a == "--port") {
        return model(args[at + 1].parse().unwrap());
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    macro_rules! run {
        ($($test:ident),*) => {$(
            runtime.block_on($test());
            println!("test {} ... ok", stringify!($test));
        )*};
    }
    run!(
        it_reads_by_itself_and_changes_only_what_is_allowed,
        a_command_the_user_allows_still_has_no_network,
        stop_ends_the_command_and_the_chat_goes_on,
        an_offline_folder_is_closed_to_online_agents,
        in_an_exam_it_runs_commands_unasked_and_writes_only_in_its_copy
    );
}
