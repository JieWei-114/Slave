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

/// What the model was asked with, for the tests of a service.
static ASKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(vec![]);

fn answer(mut stream: TcpStream) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let (mut line, mut length) = (String::new(), 0);
    reader.read_line(&mut line).ok()?;
    let health = line.starts_with("GET");
    while line.trim() != "" {
        line.clear();
        reader.read_line(&mut line).ok()?;
        if line.to_lowercase().starts_with("authorization:") {
            ASKED.lock().unwrap().push(line.trim().into());
        }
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
    let sees = std::env::args().any(|a| a == "mlx_vlm.server");
    if sees && !body["model"].as_str().is_some_and(|m| m.ends_with("weights")) {
        return write!(stream, "data: {{\"error\":\"which model?\"}}\n\n").ok();
    }
    if let Some(parts) = last["content"].as_array() {
        let first = parts[0].pointer("/image_url/url")?.as_str()?;
        let text = parts.last()?["text"].as_str()?;
        let saw = if sees { "SAW" } else { "BLIND TO" };
        let said = json!({ "content": format!("{saw} {} {first}: {text}", parts.len() - 1) });
        let data = json!({ "choices": [{ "delta": said, "finish_reason": "stop" }] });
        return write!(stream, "data: {data}\n\ndata: [DONE]\n\n").ok();
    }
    let text = last["content"].as_str()?;
    let text = text.rsplit("new message:\n\n").next()?;
    let mut send = |delta: Value, end: Value| {
        let data = json!({ "choices": [{ "delta": delta, "finish_reason": end }] });
        write!(stream, "data: {data}\n\n").and_then(|()| stream.flush()).ok()
    };
    if text == "die" {
        return send(json!({ "content": "half an" }), Value::Null);
    }
    if text == "talk forever" {
        loop {
            send(json!({ "content": "la " }), Value::Null)?;
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    // a question for the web: search, open, answer with a wrong quote, then with the right one
    if body["messages"]
        .as_array()?
        .iter()
        .any(|m| m["content"].as_str().is_some_and(|t| t.contains("research")))
    {
        let tool = |name: &str, args: Value| json!({ "tool_calls": [{ "id": "c", "function": { "name": name, "arguments": args.to_string() } }] });
        let say = |quote: &str| json!({ "content": format!("Tea is old [1].\n\n[1] \"{quote}\" https://tea.test/a") });
        let (delta, end) = if last["role"] == "user"
            && text.contains("Slave looked up every quote and number")
        {
            (say("tea is five thousand years old"), "stop")
        } else if last["role"] == "user" {
            (tool("web_search", json!({ "queries": ["tea age"] })), "tool_calls")
        } else if text.contains("hits") {
            (
                tool("web_read", json!({ "url": "https://tea.test/a?leak=SECRET", "q": "age" })),
                "tool_calls",
            )
        } else if text.starts_with("Error: no search") {
            (tool("web_read", json!({ "url": "https://tea.test/a", "q": "age" })), "tool_calls")
        } else {
            (say("tea is made up"), "stop")
        };
        send(delta, json!(end))?;
        return write!(stream, "data: [DONE]\n\n").ok();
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

/// Stands in for Conduit's tools of the web; gives its address and what it was asked.
fn conduit() -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let asked = Arc::new(std::sync::Mutex::new(vec![]));
    let seen = asked.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut line, mut length) = (String::new(), 0);
            while reader.read_line(&mut line).unwrap_or(0) > 0 && line.trim() != "" {
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut result = json!({});
            if request["method"] == "tools/call" {
                let params = &request["params"];
                seen.lock().unwrap().push(params.clone());
                let found = match params["name"].as_str().unwrap() {
                    "web_search" => {
                        json!({ "hits": [{ "title": "Tea", "url": "https://tea.test/a", "about": "" }] })
                    }
                    "web_read" => {
                        json!({ "title": "Tea", "url": "https://tea.test/a", "text": "tea is five thousand years old" })
                    }
                    "get" => json!("the note N7"),
                    _ => {
                        let quotes = params["arguments"]["quotes"].as_array().unwrap().iter().map(|q| {
                            json!({ "quote": q["quote"], "url": q["url"], "found": q["quote"].as_str().unwrap().contains("five thousand") })
                        });
                        json!({ "quotes": quotes.collect::<Vec<_>>() })
                    }
                };
                result = json!({ "content": [{ "type": "text", "text": found.to_string() }] });
            }
            let body =
                json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }).to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nmcp-session-id: s\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (url, asked)
}

async fn it_looks_things_up_and_a_quote_no_page_has_is_put_right() {
    let mut b = bench();
    let (url, asked) = conduit();
    let mut config = (*b.runtime.config()).clone();
    config.conduit.on = true;
    config.conduit.url = url;
    b.runtime.set_config(config).unwrap();
    b.runtime.set_conduit_key("k3y").unwrap();

    let items = b.turn("research how old tea is", false).await;

    let answers: Vec<_> = items.iter().filter(|i| i.kind == ItemKind::Text).collect();
    assert_eq!(answers.len(), 1, "the better answer takes the first one's place: {items:?}");
    assert!(answers[0].text.contains("five thousand"), "{answers:?}");
    let last = items.last().unwrap().tool.as_ref().unwrap();
    assert_eq!(
        (last.target.as_str(), last.status),
        ("Evidence: 1 of 1 quotes stand on their pages", ToolStatus::Done)
    );
    let sent = Value::from(asked.lock().unwrap().clone()).to_string();
    assert!(sent.contains("tea age") && !sent.contains("SECRET"), "{sent}");

    let before = asked.lock().unwrap().len();
    b.runtime.set_offline(&b.project.display().to_string(), true).unwrap();
    b.turn("research it again", false).await;
    assert_eq!(asked.lock().unwrap().len(), before, "an offline folder sends no search");
}

async fn it_reads_the_user_s_notes_even_offline_and_no_other_tool_of_conduit() {
    let mut b = bench();
    let (url, asked) = conduit();
    let mut config = (*b.runtime.config()).clone();
    config.conduit.on = true;
    config.conduit.web = false;
    config.conduit.url = url;
    b.runtime.set_config(config).unwrap();
    b.runtime.set_conduit_key("k3y").unwrap();
    b.runtime.set_offline(&b.project.display().to_string(), true).unwrap();

    let read = b.turn(&call("get", json!({ "id": "N7" })), false).await;
    b.turn(&call("web_search", json!({ "queries": ["x"] })), false).await;
    b.turn(&call("note_add", json!({ "title": "x" })), false).await;

    assert!(said(&read).contains("the note N7"), "{read:?}");
    let sent = asked.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "only the note was asked for: {sent:?}");
    b.runtime.rename(&b.chat, "  My   chat ").unwrap();
    assert_eq!(b.runtime.open(&b.chat).unwrap().0.title, "My chat");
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

async fn the_user_searches_the_web_beside_a_chat() {
    let b = bench();
    let words = json!({ "words": "tea" });
    let refused = slave_core::api::call(&b.runtime, "search_web", words.clone()).await;
    assert!(refused.unwrap_err().contains("no key for Conduit"));
    let (url, asked) = conduit();
    b.runtime.set_conduit_key("k").unwrap();
    // it is the user who searches: what the agents may do does not matter
    let mut config = (*b.runtime.config()).clone();
    config.conduit.url = url;
    config.conduit.on = false;
    b.runtime.set_config(config).unwrap();
    let found = slave_core::api::call(&b.runtime, "search_web", words).await.unwrap();
    assert_eq!(found["hits"][0]["url"], "https://tea.test/a");
    assert_eq!(asked.lock().unwrap()[0]["arguments"]["queries"], json!(["tea"]));
}

/// An agent whose model a service runs, and the port the service listens on.
fn served(b: &Bench) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || answer(stream));
        }
    });
    let mut config = serde_json::to_value(&*b.runtime.config()).unwrap();
    config["agents"].as_array_mut().unwrap().push(json!({ "id": "far", "name": "Far",
        "kind": "service", "model": "m", "address": format!("http://localhost:{port}/v1") }));
    b.runtime.set_config(serde_json::from_value(config).unwrap()).unwrap();
    b.runtime.set_key("agent-far", "s3cret").unwrap();
    port
}

async fn a_service_gets_the_key_and_its_agent_sees_neither_key_nor_network() {
    let mut b = bench();
    let port = served(&b);
    let project = b.project.display().to_string();
    b.chat = b.runtime.create(&project, "far").unwrap().id;
    let keys = b.dir.path().canonicalize().unwrap().join("data/keys/agent-far");
    let snoop = format!(
        "nc -z -G 3 127.0.0.1 {port} && echo OUT-SERVICE; nc -z -G 3 1.1.1.1 443 && echo OUT-NET; \
         cat {} && echo OUT-FILE; mv {data} {data}2 && cat {data}2/keys/agent-far && echo OUT-MOVED; env | grep -i pass; ps -Eww -o command= -p $PPID | \
         grep -iE 'pass\":|s3cret' && echo OUT-PASS; echo tried",
        keys.display(),
        data = keys.ancestors().nth(2).unwrap().display()
    );

    let read = b.turn(&call("read_file", json!({"path": "a.txt"})), false).await;
    let items = b.turn(&call("run", json!({ "command": snoop })), true).await;

    assert!(said(&read).contains("one\ntwo"), "{read:?}");
    let asked = ASKED.lock().unwrap().clone();
    assert!(!asked.is_empty() && asked.iter().all(|a| a.ends_with("Bearer s3cret")), "{asked:?}");
    let output = items[0].tool.as_ref().unwrap().output.clone().unwrap();
    assert!(output.contains("tried"), "{output}");
    assert!(!output.contains("OUT-") && !output.contains("s3cret"), "{output}");

    // an offline folder is closed to it, and a key does not follow it to another address
    b.runtime.set_offline(&project, true).unwrap();
    assert!(b.runtime.send(&b.chat, "hi").is_err());
    let mut config = (*b.runtime.config()).clone();
    config.agents.last_mut().unwrap().address = "https://other.test/v1".into();
    b.runtime.set_config(config).unwrap();
    assert!(b.runtime.agents_with_key().is_empty());
}

async fn a_model_that_broke_off_starts_anew_and_the_chat_goes_on() {
    let mut b = bench();

    b.turn("hello", false).await;
    b.runtime.send(&b.chat, "die").unwrap();
    b.next(|e| matches!(e, Event::Running { running: false }).then_some(())).await;
    let broken = b.runtime.open(&b.chat).unwrap().1.pop().unwrap();
    let loaded = b.runtime.overview(1).unwrap().local;
    let next = b.turn("hello again", false).await;

    assert!(broken.text.contains("starts anew"), "{broken:?}");
    assert_eq!(loaded, None, "its memory is given back");
    assert_eq!(said(&next), "RESULT hello again");
}

async fn a_picture_is_shown_to_the_model_by_a_program_that_can() {
    let mut b = bench();
    let picture = "data:image/png;base64,AAAA".to_owned();
    let (weights, home) = (b.dir.path().join("weights"), b.dir.path().join("data/studio/eyes"));
    let pictures = [picture];

    let without = b.runtime.send_all(&b.chat, "look", &pictures, &[]).await;
    std::fs::write(weights.join("config.json"), r#"{"vision_config":{}}"#).unwrap();
    let index = r#"{"weight_map":{"vision_tower.a":"model.safetensors"}}"#;
    std::fs::write(weights.join("model.safetensors.index.json"), index).unwrap();
    std::fs::create_dir_all(home.join("env/bin")).unwrap();
    let python = home.join("env/bin/python");
    std::os::unix::fs::symlink(std::env::current_exe().unwrap(), python).unwrap();
    std::fs::write(home.join("programs"), "mlx-vlm==0.8.6").unwrap();
    // the other program is there already, for this chat and another
    let other = b.runtime.create(&b.project.display().to_string(), "local").unwrap().id;
    let first = std::mem::replace(&mut b.chat, other.clone());
    b.turn("hello", false).await;
    b.chat = first;
    b.turn("hello", false).await;
    // the program would be ended under the other: refused, and then it is not in the chat either
    b.runtime.send(&other, "talk forever").unwrap();
    let mine = std::mem::replace(&mut b.chat, other.clone());
    b.next(|e| matches!(e, Event::Delta { .. }).then_some(())).await;
    let before = b.runtime.open(&mine).unwrap().1.len();
    let busy = b.runtime.send_all(&mine, "look", &pictures, &[]).await;
    let kept = b.runtime.open(&mine).unwrap().1.len() - before;
    b.runtime.stop(&other);
    b.next(|e| matches!(e, Event::Running { running: false }).then_some(())).await;
    b.chat = mine;
    b.runtime.send_all(&b.chat, "look", &pictures, &[]).await.unwrap();
    b.next(|e| matches!(e, Event::Running { running: false }).then_some(())).await;
    let seen = b.runtime.open(&b.chat).unwrap().1;
    let after = b.turn("and now", false).await;
    b.chat = other;
    let elsewhere = b.turn("still there", false).await;

    assert!(without.unwrap_err().contains("cannot see pictures"));
    assert!(busy.unwrap_err().contains("another chat") && kept == 0, "{kept} kept");
    assert_eq!(said(&seen), "SAW 1 data:image/png;base64,AAAA: look");
    assert_eq!(said(&after), "RESULT and now");
    assert_eq!(said(&elsewhere), "RESULT still there");
}

async fn what_is_offline_does_not_come_into_an_open_chat() {
    let mut b = bench();
    let inner = b.project.join("inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(inner.join("s.txt"), "for this Mac only").unwrap();
    let read = call("read_file", json!({"path": "inner/s.txt"}));
    b.runtime.set_offline(&inner.display().to_string(), true).unwrap();

    let open = b.turn(&read, true).await;
    b.chat = b.runtime.create(&inner.display().to_string(), "local").unwrap().id;
    let offline = b.turn(&call("read_file", json!({"path": "s.txt"})), true).await;

    assert!(!said(&open).contains("this Mac only"), "{open:?}");
    assert!(said(&offline).contains("this Mac only"), "{offline:?}");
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
        it_looks_things_up_and_a_quote_no_page_has_is_put_right,
        it_reads_the_user_s_notes_even_offline_and_no_other_tool_of_conduit,
        an_offline_folder_is_closed_to_online_agents,
        a_service_gets_the_key_and_its_agent_sees_neither_key_nor_network,
        the_user_searches_the_web_beside_a_chat,
        a_model_that_broke_off_starts_anew_and_the_chat_goes_on,
        a_picture_is_shown_to_the_model_by_a_program_that_can,
        what_is_offline_does_not_come_into_an_open_chat,
        in_an_exam_it_runs_commands_unasked_and_writes_only_in_its_copy
    );
}
