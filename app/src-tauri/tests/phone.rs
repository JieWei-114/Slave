//! The phone's way in, over real HTTP, with a stand-in agent that asks before it runs something.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use slave_core::runtime::{Runtime, Timing};

const AGENT: &str = r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"s1"}'
n=0
while read -r line; do
  case "$line" in
    *'"allow"'*) echo allowed >> answers; echo '{"type":"result","subtype":"success"}' ;;
    *'"deny"'*) echo denied >> answers; echo '{"type":"result","subtype":"success"}' ;;
    *please-run*) n=$((n+1))
      echo '{"type":"control_request","request_id":"r'$n'","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t'$n'","input":{"command":"make test"}}}' ;;
  esac
done
"#;

struct Bench {
    runtime: Arc<Runtime>,
    http: Client,
    at: String,
    chat: String,
    project: String,
    dir: tempfile::TempDir,
}

async fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let (project, data) = (dir.path().join("project"), dir.path().join("data"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let agent = dir.path().join("agent.sh");
    std::fs::write(&agent, AGENT).unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = json!({ "blocked": [], "agents": [
        { "id": "a", "name": "A", "kind": "claude_cli", "program": agent }] });
    std::fs::write(data.join("config.json"), config.to_string()).unwrap();
    let timing = Timing { idle: Duration::from_secs(60), stop: Duration::from_millis(300) };
    let runtime = Runtime::new(&data, timing, Box::new(|_| ())).unwrap();
    let project = project.display().to_string();
    let chat = runtime.create(&project, "a").unwrap();
    let (chat, project) = (chat.id, chat.project);
    runtime.serve_pages(Box::new(|path| Some((path.into(), "text/html".into()))));
    let port = runtime.open_port(0, false).await.unwrap();
    let at = format!("http://127.0.0.1:{port}");
    Bench { runtime, http: Client::new(), at, chat, project, dir }
}

impl Bench {
    async fn post(&self, path: &str, cookie: &str, args: Value) -> (StatusCode, String, String) {
        let request = self.http.post(format!("{}{path}", self.at));
        let request = request.header("x-slave", "1").header("cookie", cookie);
        let request = request.header("content-type", "application/json").body(args.to_string());
        let answer = request.send().await.unwrap();
        let set = answer.headers().get("set-cookie").map(|c| c.to_str().unwrap().to_owned());
        (answer.status(), set.unwrap_or_default(), answer.text().await.unwrap())
    }

    async fn try_code(&self, code: &str) -> (StatusCode, String) {
        let (status, cookie, _) =
            self.post("/api/pair", "", json!({ "code": code, "name": "Test phone" })).await;
        (status, cookie)
    }

    /// The cookie of a phone that was just paired.
    async fn pair(&self) -> String {
        let code = self.runtime.pair_phone().await.unwrap().code;
        let (status, cookie) = self.try_code(&code).await;
        assert_eq!(status, StatusCode::OK);
        for word in ["HttpOnly", "Secure", "SameSite=Strict"] {
            assert!(cookie.contains(word), "{cookie}");
        }
        cookie.split(';').next().unwrap().to_owned()
    }

    async fn call(&self, cookie: &str, name: &str, args: Value) -> (StatusCode, String) {
        let (status, _, text) = self.post(&format!("/api/call/{name}"), cookie, args).await;
        (status, text)
    }

    /// Asks the agent to run something, and gives what then waits for a yes.
    async fn waiting(&self, cookie: &str) -> Value {
        let (status, text) =
            self.call(cookie, "send", json!({ "id": self.chat, "text": "please-run" })).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        for _ in 0..150 {
            let now: Value =
                serde_json::from_str(&self.call(cookie, "now", json!({})).await.1).unwrap();
            if let Some(waiting) = now["waiting"].get(0) {
                return waiting.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("nothing waits");
    }

    async fn answers(&self, lines: usize) -> String {
        let file = self.dir.path().join("project/answers");
        for _ in 0..150 {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if text.lines().count() >= lines {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no answer reached the agent");
    }
}

#[tokio::test]
async fn nobody_gets_in_without_a_code_that_is_right_new_and_unused() {
    let b = bench().await;
    assert_eq!(b.call("", "chats", json!({})).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(b.call("slave_phone=x", "chats", json!({})).await.0, StatusCode::UNAUTHORIZED);
    let notices = b.http.get(format!("{}/api/notices", b.at)).send().await.unwrap();
    assert_eq!(notices.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(b.try_code("").await.0, StatusCode::FORBIDDEN, "no code was made");

    let code = b.runtime.pair_phone().await.unwrap().code;
    assert_eq!(b.try_code(&code).await.0, StatusCode::OK);
    assert_eq!(b.try_code(&code).await.0, StatusCode::FORBIDDEN, "it works once");

    let code = b.runtime.pair_phone().await.unwrap().code;
    for _ in 0..5 {
        assert_eq!(b.try_code("WRONGONE").await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(b.try_code(&code).await.0, StatusCode::FORBIDDEN, "guessing ends the code");
}

#[tokio::test]
async fn a_page_of_another_site_can_do_nothing_with_the_phones_cookie() {
    let b = bench().await;
    let cookie = b.pair().await;
    let plain = b.http.post(format!("{}/api/call/chats", b.at)).header("cookie", &cookie);
    let plain = plain.header("content-type", "application/json").body("{}");
    assert_eq!(plain.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let ask = b.http.request(reqwest::Method::OPTIONS, format!("{}/api/call/chats", b.at));
    let ask = ask.header("origin", "https://evil.example").send().await.unwrap();
    assert!(ask.headers().get("access-control-allow-origin").is_none());
    // and only the phone's own pages are given out
    let page = |path: &str| b.http.get(format!("{}{path}", b.at)).send();
    assert_eq!(page("/").await.unwrap().status(), StatusCode::OK);
    assert_eq!(page("/index.html").await.unwrap().status(), StatusCode::NOT_FOUND);
    assert_eq!(page("/assets/%2e%2e/secret").await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn nothing_is_read_from_one_that_is_not_paired() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let b = bench().await;
    let mut line =
        tokio::net::TcpStream::connect(b.at.strip_prefix("http://").unwrap()).await.unwrap();
    // a large message that never comes
    line.write_all(b"POST /api/call/send HTTP/1.1\r\nhost: x\r\nx-slave: 1\r\ncontent-type: application/json\r\ncontent-length: 30000000\r\n\r\n{").await.unwrap();

    let mut answer = [0; 12];
    let read = tokio::time::timeout(Duration::from_secs(5), line.read_exact(&mut answer)).await;

    read.expect("it waits for the rest").unwrap();
    assert_eq!(&answer, b"HTTP/1.1 401");
}

#[tokio::test]
async fn keeping_the_mac_awake_does_not_cut_off_the_phone() {
    let b = bench().await;
    let cookie = b.pair().await;
    for awake in [true, false] {
        b.runtime.set_phone(true, awake).await.unwrap();
        assert_eq!(b.call(&cookie, "chats", json!({})).await.0, StatusCode::OK);
    }
}

#[tokio::test]
async fn a_phone_answers_one_question_at_a_time_and_it_is_written_down() {
    let b = bench().await;
    let cookie = b.pair().await;
    let waiting = b.waiting(&cookie).await;
    assert_eq!(waiting["top"], json!(b.chat));
    let approval = &waiting["item"]["tool"]["approval"];
    // "remember" is what only the Mac may say
    let yes = json!({ "id": b.chat, "approval": approval, "allow": true, "remember": true });
    let (status, text) = b.call(&cookie, "decide", yes.clone()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert_eq!(b.answers(1).await, "allowed\n");
    assert_eq!(b.call(&cookie, "decide", yes).await.0, StatusCode::BAD_REQUEST, "once only");

    for _ in 0..100 {
        if !b.runtime.open(&b.chat).unwrap().2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let again = b.waiting(&cookie).await;
    let no = json!({ "id": b.chat, "approval": again["item"]["tool"]["approval"], "allow": false });
    assert_eq!(b.call(&cookie, "decide", no).await.0, StatusCode::OK);
    assert_eq!(b.answers(2).await, "allowed\ndenied\n");

    let log = format!("{:?}", b.runtime.activity("Test phone").unwrap());
    for did in ["was paired", "wrote: please-run", "allowed: run make test", "did not allow: run"] {
        assert!(log.contains(did), "{did}: {log}");
    }
}

#[tokio::test]
async fn what_belongs_to_the_mac_stays_there() {
    let b = bench().await;
    let cookie = b.pair().await;
    for name in [
        "set_config",
        "config",
        "set_rules",
        "set_commands",
        "set_plans",
        "set_exercises",
        "start_exam",
        "delete",
        "set_folder",
        "folders",
        "activity",
        "set_phone",
        "pair_phone",
        "forget_phone",
        "phone",
    ] {
        let (status, text) = b.call(&cookie, name, json!({})).await;
        assert_eq!(
            (status, text.as_str()),
            (StatusCode::BAD_REQUEST, "this can only be done on the Mac"),
            "{name}"
        );
    }
    let elsewhere = json!({ "project": b.dir.path(), "agent": "a" });
    assert_eq!(b.call(&cookie, "create", elsewhere).await.0, StatusCode::BAD_REQUEST);
    let known = json!({ "project": b.project, "agent": "a" });
    assert_eq!(b.call(&cookie, "create", known).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_removed_phone_is_cut_off_at_once_and_off_means_closed() {
    let b = bench().await;
    let (cookie, other) = (b.pair().await, b.pair().await);
    let listen = b.http.get(format!("{}/api/notices", b.at)).header("cookie", &cookie);
    let mut line = listen.send().await.unwrap();
    assert_eq!(line.status(), StatusCode::OK);
    line.chunk().await.unwrap();

    let state = serde_json::to_value(b.runtime.phone_state().await.unwrap()).unwrap();
    b.runtime.forget_phone(state["phones"][0]["id"].as_str().unwrap()).unwrap();

    let ended = async { while let Ok(Some(_)) = line.chunk().await {} };
    tokio::time::timeout(Duration::from_secs(5), ended).await.expect("the line is cut");
    assert_eq!(b.call(&cookie, "chats", json!({})).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(b.call(&other, "chats", json!({})).await.0, StatusCode::OK);

    b.runtime.set_phone(false, false).await.unwrap();
    let fresh = Client::new().get(&b.at).send().await;
    assert!(fresh.is_err(), "nothing listens any more");
    let old = b.http.post(format!("{}/api/call/chats", b.at)).header("x-slave", "1");
    let old = old.header("cookie", &other).header("content-type", "application/json").body("{}");
    let old = old.send().await.unwrap().status();
    assert_eq!(old, StatusCode::SERVICE_UNAVAILABLE, "a connection from before is closed, too");
}

#[tokio::test]
async fn the_phone_is_told_once_and_only_while_the_user_is_away() {
    let b = bench().await;
    let cookie = b.pair().await;
    let (here, away) = (Duration::from_secs(5), Duration::from_secs(300));
    let waiting = b.waiting(&cookie).await;

    assert_eq!(b.runtime.news(here).unwrap(), vec![], "they see it on the Mac");
    let news = b.runtime.news(away).unwrap();
    assert_eq!(news.len(), 1, "{news:?}");
    assert_eq!((news[0].body.as_str(), &news[0].chat), ("A waits for your yes", &b.chat));
    assert_eq!(b.runtime.news(away).unwrap(), vec![], "not twice");

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    tokio::time::resume();
    let approval = &waiting["item"]["tool"]["approval"];
    let yes = json!({ "id": b.chat, "approval": approval, "allow": true });
    assert_eq!(b.call(&cookie, "decide", yes).await.0, StatusCode::OK);
    b.answers(1).await;
    for _ in 0..100 {
        if !b.runtime.open(&b.chat).unwrap().2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(b.runtime.news(here).unwrap(), vec![], "not yet: they may only be reading");
    let news = b.runtime.news(away).unwrap();
    assert_eq!(news.len(), 1, "it came after they had left: {news:?}");
    assert_eq!(news[0].body, "A is done");
}

#[tokio::test]
async fn a_phone_cannot_make_the_mac_send_somewhere_else() {
    let b = bench().await;
    let cookie = b.pair().await;
    let keys = json!({ "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4", "auth": "BTBZMqHH6r4Tts7J_aSIgg" });
    let address = json!({ "address": { "endpoint": b.at, "keys": keys } });

    let (status, why) = b.call(&cookie, "push_on", address).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (_, state) = b.call(&cookie, "push", json!({})).await;
    assert!(state.contains("\"on\":false"), "{state}");
}
