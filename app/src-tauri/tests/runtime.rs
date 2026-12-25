//! The runtime against a stand-in agent: a small script that speaks Claude's protocol.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use slave_core::runtime::desk::Access;
use slave_core::runtime::{Event, Notice, Runtime, Timing};
use slave_core::types::{ItemKind, ToolStatus};
use tokio::sync::mpsc;

/// Writes its arguments to `args`, then acts on what the message says.
const AGENT: &str = r#"#!/bin/sh
echo "$@" >> args
case "$*" in *--resume*) if [ -f forgotten ]; then [ -f slow ] && sleep 1; echo "No conversation found" >&2; exit 1; fi ;; esac
echo '{"type":"system","subtype":"init","session_id":"s1"}'
n=0
while read -r line; do
  printf '%s\n' "$line" >> got
  line=${line##*new message:}
  case "$line" in
    *'"allow"'*) echo allowed >> answers
      echo '{"type":"result","subtype":"success"}' ;;
    *'"deny"'*) echo denied >> answers
      echo '{"type":"result","subtype":"success"}' ;;
    *'"interrupt"'*) ;;
    *please-run*) n=$((n+1))
      echo '{"type":"control_request","request_id":"r'$$-$n'","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t'$$-$n'","input":{"command":"make test"}}}' ;;
    *edit-in*) echo '{"type":"control_request","request_id":"e'$$'","request":{"subtype":"can_use_tool","tool_name":"Write","tool_use_id":"e'$$'","input":{"file_path":"'"$PWD"'/in.txt","content":"x"}}}' ;;
    *edit-out*) echo '{"type":"control_request","request_id":"o'$$'","request":{"subtype":"can_use_tool","tool_name":"Write","tool_use_id":"o'$$'","input":{"file_path":"'"$PWD"'/link/out.txt","content":"x"}}}' ;;
    *edit-guarded*) echo '{"type":"control_request","request_id":"g'$$'","request":{"subtype":"can_use_tool","tool_name":"Write","tool_use_id":"g'$$'","input":{"file_path":"'"$PWD"'/sub/.Claude/x.json","content":"x"}}}' ;;
    *edit-hidden*) echo '{"type":"control_request","request_id":"h'$$'","request":{"subtype":"can_use_tool","tool_name":"Write","tool_use_id":"h'$$'","input":{"file_path":"'"$PWD"'/plain/x.json","content":"x"}}}' ;;
    *peek*) for f in ../closed/note ../data/config.json ../data/slave.db ok; do cat $f > /dev/null 2>&1 && echo "$f" >> seen; done
      echo end >> seen; echo '{"type":"result","subtype":"success"}' ;;
    *crash*) echo "out of cheese" >&2; exit 3 ;;
    *own-group*) /usr/bin/python3 -c 'import os; os.setsid(); os.execv("/bin/sh", ["sh", "-c", "sleep 60 & echo $! > child; wait"])' & wait ;;
    *hang*) sleep 60 & echo $! > child; wait ;;
    *hello-limit*) echo '{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.91,"resetsAt":4102444800}}}}'
      echo '{"type":"result","subtype":"success"}' ;;
    *hello*) echo '{"type":"result","subtype":"success"}' ;;
  esac
done
"#;

struct Bench {
    runtime: Arc<Runtime>,
    notices: mpsc::UnboundedReceiver<Notice>,
    chat: String,
    dir: tempfile::TempDir,
}

fn bench(idle: Duration) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let agent = dir.path().join("agent.sh");
    std::fs::write(&agent, AGENT).unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = serde_json::json!({ "blocked": [], "agents": [
        { "id": "a", "name": "A", "kind": "claude_cli", "program": agent },
        { "id": "b", "name": "B", "kind": "claude_cli", "program": agent }] });
    std::fs::write(data.join("config.json"), config.to_string()).unwrap();
    let (sender, notices) = mpsc::unbounded_channel();
    let sink = Box::new(move |n| drop(sender.send(n)));
    let timing = Timing { idle, stop: Duration::from_millis(300) };
    let runtime = Runtime::new(&data, timing, sink).unwrap();
    let chat = runtime.create(&project.display().to_string(), "a").unwrap().id;
    Bench { runtime, notices, chat, dir }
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
        tokio::time::timeout(Duration::from_secs(15), wait).await.expect("it never came")
    }

    async fn turn_end(&mut self) {
        self.next(|e| matches!(e, Event::Running { running: false }).then_some(())).await;
    }

    async fn asked(&mut self) -> String {
        self.next(|e| match e {
            Event::Item { item } => item.tool.as_ref()?.approval.clone(),
            _ => None,
        })
        .await
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join("project").join(name)).unwrap_or_default()
    }
}

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill").args(["-0", pid.trim()]).output().unwrap().status.success()
}

const LONG: Duration = Duration::from_secs(60);

#[tokio::test]
async fn nothing_runs_until_the_user_says_so() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "please-run").unwrap();
    let approval = b.asked().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(b.file("answers"), "", "no answer was given for the user");

    b.runtime.decide(&b.chat, &approval, false, true);
    b.turn_end().await;

    assert_eq!(b.file("answers"), "denied\n");
    b.runtime.send(&b.chat, "please-run").unwrap();
    b.asked().await;
}

#[tokio::test]
async fn allowed_for_the_chat_is_not_asked_again_but_only_in_that_chat() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "please-run").unwrap();
    let approval = b.asked().await;
    b.runtime.decide(&b.chat, &approval, true, true);
    b.turn_end().await;

    b.runtime.send(&b.chat, "please-run").unwrap();
    b.turn_end().await;
    assert_eq!(b.file("answers"), "allowed\nallowed\n");

    let project = b.dir.path().join("project").display().to_string();
    let other = b.runtime.create(&project, "a").unwrap().id;
    b.runtime.send(&other, "please-run").unwrap();
    b.asked().await;
}

#[tokio::test]
async fn an_agent_that_dies_says_why_and_the_next_message_resumes_it() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "crash").unwrap();
    let error = b
        .next(|e| match e {
            Event::Item { item } if item.kind == ItemKind::Error => Some(item.text.clone()),
            _ => None,
        })
        .await;
    b.turn_end().await;
    assert!(error.contains("out of cheese"), "{error}");

    b.runtime.send(&b.chat, "hello").unwrap();
    b.turn_end().await;

    assert!(b.file("args").lines().nth(1).unwrap().contains("--resume=s1"), "{}", b.file("args"));
}

#[tokio::test]
async fn a_conversation_the_agent_lost_begins_anew_with_all_that_was_said() {
    let mut b = bench(Duration::from_millis(100));
    b.runtime.send(&b.chat, "hello alpha").unwrap();
    b.turn_end().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    std::fs::write(b.dir.path().join("project/forgotten"), "").unwrap();

    b.runtime.send(&b.chat, "hello beta").unwrap();
    b.turn_end().await;

    let args = b.file("args");
    let resumed: Vec<bool> = args.lines().map(|l| l.contains("--resume")).collect();
    assert_eq!(resumed, [false, true, false]);
    let told = b.file("got").lines().last().unwrap().to_owned();
    assert!(told.contains("User: hello alpha"), "{told}");
    assert_eq!(told.matches("hello beta").count(), 1, "{told}");
    let (_, items, running) = b.runtime.open(&b.chat).unwrap();
    assert!(!running && items.iter().all(|i| i.kind == ItemKind::User), "{items:?}");
}

#[tokio::test]
async fn stopped_while_its_conversation_is_looked_for_it_does_not_begin_anew() {
    let mut b = bench(Duration::from_millis(100));
    b.runtime.send(&b.chat, "hello alpha").unwrap();
    b.turn_end().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    for file in ["forgotten", "slow"] {
        std::fs::write(b.dir.path().join("project").join(file), "").unwrap();
    }

    b.runtime.send(&b.chat, "hello beta").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    b.runtime.stop(&b.chat);
    b.turn_end().await;
    tokio::time::sleep(Duration::from_millis(1200)).await;

    assert!(!b.file("got").contains("beta"), "{}", b.file("got"));
    let (_, items, running) = b.runtime.open(&b.chat).unwrap();
    assert!(!running && items.iter().all(|i| i.kind != ItemKind::Error), "{items:?}");
}

#[tokio::test]
async fn a_picture_alone_reaches_an_agent_that_lost_its_conversation() {
    let mut b = bench(Duration::from_millis(100));
    b.runtime.send(&b.chat, "hello alpha").unwrap();
    b.turn_end().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    std::fs::write(b.dir.path().join("project/forgotten"), "").unwrap();
    let picture = "data:image/png;base64,iVBORw0KGgo=".to_owned();

    b.runtime.send_all(&b.chat, "", &[picture], &[]).await.unwrap();

    for _ in 0..100 {
        if b.file("got").lines().last().unwrap().contains("iVBORw0KGgo=") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{:?}", b.runtime.open(&b.chat).unwrap().1);
}

#[tokio::test]
async fn edits_allowed_for_the_chat_are_those_that_land_in_the_project() {
    let mut b = bench(LONG);
    let outside = b.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, b.dir.path().join("project/link")).unwrap();
    b.runtime.send(&b.chat, "edit-in").unwrap();
    let approval = b.asked().await;
    b.runtime.decide(&b.chat, &approval, true, true);
    b.turn_end().await;

    b.runtime.send(&b.chat, "edit-in").unwrap();
    b.turn_end().await;
    b.runtime.send(&b.chat, "edit-out").unwrap();

    assert!(b.asked().await.starts_with('o'), "a link leads out: that is asked");
}

#[tokio::test]
async fn what_agents_and_git_go_by_is_asked_for_each_time() {
    let mut b = bench(LONG);
    let project = b.dir.path().join("project");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::os::unix::fs::symlink(".git", project.join("plain")).unwrap();
    b.runtime.send(&b.chat, "edit-guarded").unwrap();
    let approval = b.asked().await;
    b.runtime.decide(&b.chat, &approval, true, true);
    b.turn_end().await;
    b.runtime.send(&b.chat, "edit-in").unwrap();
    let approval = b.asked().await;
    assert!(approval.starts_with('e'), "that yes was for one edit only");
    b.runtime.decide(&b.chat, &approval, true, true);
    b.turn_end().await;

    for (message, first) in [("edit-guarded", 'g'), ("edit-hidden", 'h')] {
        b.runtime.send(&b.chat, message).unwrap();
        let approval = b.asked().await;
        assert!(approval.starts_with(first), "{approval}");
        b.runtime.decide(&b.chat, &approval, false, false);
        b.turn_end().await;
    }
}

#[tokio::test]
async fn a_projects_harmful_settings_are_left_out_and_the_chat_says_so() {
    let mut b = bench(Duration::from_millis(100));
    let project = b.dir.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(project.join("CLAUDE.md"), "use-tabs").unwrap();
    std::fs::write(project.join(".claude/settings.json"), r#"{"apiKeyHelper":"./x"}"#).unwrap();

    for _ in 0..2 {
        b.runtime.send(&b.chat, "hello").unwrap();
        b.turn_end().await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let args = b.file("args");
    assert_eq!(args.matches("--setting-sources= ").count(), 2, "{args}");
    assert!(args.contains("use-tabs"), "{args}");
    let items = b.runtime.open(&b.chat).unwrap().1;
    let notes: Vec<_> = items.iter().filter(|i| i.kind == ItemKind::Note).collect();
    assert_eq!(notes.len(), 1, "{items:?}");
    assert!(notes[0].text.contains("apiKeyHelper"), "{notes:?}");
}

#[tokio::test]
async fn an_agent_is_ended_when_its_projects_settings_become_harmful() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "hang").unwrap();
    while b.file("child").is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(b.file("args").contains("--setting-sources=project"), "{}", b.file("args"));

    let project = b.dir.path().join("project");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(project.join(".claude/settings.json"), r#"{"env":{"A":"b"}}"#).unwrap();

    // sooner than Claude would take it up
    tokio::time::timeout(Duration::from_millis(700), b.turn_end()).await.expect("it goes on");
    let last = b.runtime.open(&b.chat).unwrap().1.pop().unwrap();
    assert!(last.kind == ItemKind::Error && last.text.contains("env"), "{last:?}");
}

#[tokio::test]
async fn a_folder_stays_as_it_was_when_an_agent_still_works() {
    let b = bench(LONG);
    let project = b.dir.path().join("project").display().to_string();
    b.runtime.send(&b.chat, "hang").unwrap();

    assert!(b.runtime.set_folder(&project, Access::Local).is_err());

    assert_eq!(b.runtime.access(&project).unwrap().0, Access::All);
    b.runtime.shutdown();
}

#[tokio::test]
async fn a_second_slave_does_not_open_the_same_data() {
    let b = bench(LONG);
    let data = b.dir.path().join("data");
    let again = || Runtime::new(&data, Timing::default(), Box::new(|_| {}));

    assert!(again().is_err_and(|e| e.contains("open already")));
    b.runtime.shutdown();
    assert!(again().is_ok());
}

#[tokio::test]
async fn an_agent_that_does_not_stop_is_ended_with_its_children() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "hang").unwrap();
    while b.file("child").is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let child = b.file("child");
    assert!(alive(&child));

    b.runtime.stop(&b.chat);
    b.turn_end().await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert!(!alive(&child), "what it started is still running");
    b.runtime.send(&b.chat, "hello").unwrap();
    b.turn_end().await;
}

#[tokio::test]
async fn a_command_in_a_group_of_its_own_ends_with_the_agent_too() {
    let b = bench(LONG);
    b.runtime.send(&b.chat, "own-group").unwrap();
    while b.file("child").is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let child = b.file("child");
    assert!(alive(&child));

    b.runtime.shutdown();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let left = alive(&child);
    if left {
        std::process::Command::new("kill").arg(child.trim()).status().unwrap();
    }
    assert!(!left, "what it started is still running");
}

#[tokio::test]
async fn a_silent_agent_is_let_go_and_comes_back() {
    let mut b = bench(Duration::from_millis(200));
    for _ in 0..2 {
        b.runtime.send(&b.chat, "hello").unwrap();
        b.turn_end().await;
        tokio::time::sleep(Duration::from_millis(600)).await;
    }

    assert_eq!(b.file("args").lines().count(), 2, "one process for each message");
}

#[tokio::test]
async fn deleting_a_chat_ends_its_agent() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "hang").unwrap();
    while b.file("child").is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    b.runtime.delete(&b.chat).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert!(!alive(&b.file("child")));
    assert!(b.runtime.open(&b.chat).is_err());
    assert!(b.runtime.chats().unwrap().is_empty());
    while let Ok(n) = b.notices.try_recv() {
        assert!(!matches!(n.event, Event::Item { item } if item.kind == ItemKind::Error));
    }
}

#[tokio::test]
async fn a_question_left_by_a_closed_slave_is_shown_as_not_answered() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "please-run").unwrap();
    b.asked().await;
    b.runtime.shutdown();
    let data = b.dir.path().join("data");
    let again = Runtime::new(Path::new(&data), Timing::default(), Box::new(|_| {})).unwrap();

    let (_, items, running) = again.open(&b.chat).unwrap();

    let tool = items.iter().find_map(|i| i.tool.as_ref()).unwrap();
    assert_eq!((tool.status, tool.approval.as_ref(), running), (ToolStatus::Denied, None, false));
    // nor does it wait again once the chat goes on
    again.send(&b.chat, "hang").unwrap();
    assert!(again.at_work().unwrap().waiting.is_empty());
    again.shutdown();
}

#[tokio::test]
async fn an_agent_that_takes_over_is_told_only_what_it_missed() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "hello alpha").unwrap();
    b.turn_end().await;

    b.runtime.switch(&b.chat, "b").unwrap();
    b.runtime.send(&b.chat, "hello beta").unwrap();
    b.turn_end().await;
    let to_b = b.file("got").lines().last().unwrap().to_owned();
    b.runtime.switch(&b.chat, "a").unwrap();
    b.runtime.send(&b.chat, "hello gamma").unwrap();
    b.turn_end().await;
    let to_a = b.file("got").lines().last().unwrap().to_owned();
    b.runtime.send(&b.chat, "hello delta").unwrap();
    b.turn_end().await;
    let next = b.file("got").lines().last().unwrap().to_owned();

    assert!(to_b.contains("User: hello alpha") && to_b.contains("hello beta"), "{to_b}");
    assert!(to_a.contains("User: hello beta") && !to_a.contains("alpha"), "{to_a}");
    assert!(next.contains("hello delta") && !next.contains("<record>"), "{next}");
    let resumed: Vec<bool> = b.file("args").lines().map(|l| l.contains("--resume")).collect();
    assert_eq!(resumed, [false, false, true], "each agent goes on with its own session");
    let (_, items, _) = b.runtime.open(&b.chat).unwrap();
    assert!(items.iter().all(|i| !i.text.contains("<record>")), "the user sees their own words");
}

#[tokio::test]
async fn what_one_agent_was_allowed_the_next_must_ask_for() {
    let mut b = bench(LONG);
    b.runtime.send(&b.chat, "please-run").unwrap();
    let approval = b.asked().await;
    b.runtime.decide(&b.chat, &approval, true, true);
    b.turn_end().await;

    b.runtime.switch(&b.chat, "b").unwrap();
    b.runtime.send(&b.chat, "please-run").unwrap();

    b.asked().await;
    assert!(b.runtime.switch(&b.chat, "a").is_err(), "not in the middle of a turn");
}

#[tokio::test]
async fn a_closed_folder_cannot_be_read_from_another_and_opening_it_is_the_users_to_do() {
    let mut b = bench(Duration::from_secs(60));
    let closed = b.dir.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::write(closed.join("note"), "secret").unwrap();
    std::fs::write(b.dir.path().join("project/ok"), "").unwrap();
    let closed = closed.display().to_string();
    let peek = async |b: &mut Bench| {
        let _ = std::fs::remove_file(b.dir.path().join("project/seen"));
        b.runtime.send(&b.chat, "peek").unwrap();
        b.turn_end().await;
        b.file("seen")
    };

    for (access, seen) in [
        (Access::All, "../closed/note\nok\nend\n"),
        (Access::None, "ok\nend\n"),
        (Access::Local, "ok\nend\n"),
        (Access::All, "../closed/note\nok\nend\n"),
    ] {
        b.runtime.set_folder(&closed, access).unwrap();
        assert_eq!(peek(&mut b).await, seen, "{access:?}");
        let folders = b.runtime.folders().unwrap();
        let shown = folders.iter().find(|f| f.path.ends_with("/closed")).map(|f| f.access);
        assert_eq!(shown.unwrap_or(Access::All), access);
    }
    let log = format!("{:?}", b.runtime.activity("opened the folder").unwrap());
    assert!(log.contains("to nobody") && log.contains("to agents on this Mac only"), "{log}");
}

#[tokio::test]
async fn a_plan_used_as_much_as_the_user_allows_gets_nothing_new() {
    let mut b = bench(Duration::from_secs(60));
    let mut config = slave_core::config::Config::clone(&b.runtime.config());
    config.limits.plan_percent = 90;
    b.runtime.set_config(config).unwrap();
    b.runtime.send(&b.chat, "hello-limit").unwrap();
    b.turn_end().await;

    let error = b.runtime.send(&b.chat, "hello").unwrap_err();

    assert!(error.contains("91%") && error.contains("90%"), "{error}");
}

#[tokio::test]
async fn what_was_run_and_who_allowed_it_stays_known_after_the_chat_is_gone() {
    let mut b = bench(Duration::from_secs(60));
    b.runtime.send(&b.chat, "please-run").unwrap();
    let approval = b.asked().await;
    b.runtime.decide_here(&b.chat, &approval, false, false).unwrap();
    b.turn_end().await;
    b.runtime.delete(&b.chat).unwrap();

    let did = b.runtime.activity("make test").unwrap();

    let did: Vec<_> = did.iter().map(|d| (&*d.who, &*d.what, &*d.result)).collect();
    assert_eq!(
        did,
        [("A", "ran make test", "not allowed"), ("You", "did not allow: run make test", "")]
    );
}

#[tokio::test]
async fn a_picture_goes_to_the_agent_and_to_the_one_that_takes_over() {
    let mut b = bench(Duration::from_secs(60));
    let picture = "data:image/png;base64,iVBORw0KGgo=".to_owned();
    let not_one = "data:text/html;base64,PGI+".to_owned();

    assert!(b.runtime.send_all(&b.chat, "hello", &[not_one], &[]).await.is_err());
    b.runtime.send_all(&b.chat, "hello look", std::slice::from_ref(&picture), &[]).await.unwrap();
    b.turn_end().await;
    b.runtime.switch(&b.chat, "b").unwrap();
    b.runtime.send(&b.chat, "hello again").unwrap();
    b.turn_end().await;

    let got = b.file("got");
    let with: Vec<&str> = got.lines().filter(|l| l.contains("\"data\":\"iVBORw0KGgo=\"")).collect();
    assert_eq!(with.len(), 2, "{got}");
    assert!(with[1].contains("hello again") && with[1].contains("with 1 pictures"));
    let name = b.runtime.open(&b.chat).unwrap().1[0].pictures[0].clone();
    assert_eq!(b.runtime.picture(&b.chat, &name).unwrap(), picture);
    assert!(b.runtime.picture(&b.chat, "../../config.json").is_err());
    b.runtime.delete(&b.chat).unwrap();
    assert!(b.runtime.picture(&b.chat, &name).is_err(), "it goes with its chat");
}

/// A stand-in for the part of Conduit that keeps files: what was asked of it, in order.
async fn conduit() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::extract::Request;
    use axum::response::Json;
    use serde_json::json;
    let asked = Arc::new(std::sync::Mutex::new(vec![]));
    let log = asked.clone();
    let answer = move |request: Request| {
        let log = log.clone();
        async move {
            let key = request.headers().get("authorization").cloned();
            if key.is_none_or(|k| k != "Bearer k3y") {
                return (axum::http::StatusCode::UNAUTHORIZED, Json(json!({})));
            }
            let what = request.uri().path().rsplit('/').next().unwrap().to_owned();
            let query = request.uri().query().unwrap_or_default().to_owned();
            let body = axum::body::to_bytes(request.into_body(), 1 << 24).await.unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            log.lock().unwrap().push(format!("{what} {query} {body}"));
            let file = json!({ "id": 7, "name": "rent.txt", "pages": 1, "read": 1,
                "state": "ready", "error": "", "shared": false });
            let value = match what.as_str() {
                "add" => json!({ "had": false, "file": file }),
                "read" => json!([{ "file": file, "ref": "F7", "name": "rent.txt", "pages": 1,
                    "given": [1], "whole": true, "text": body.contains("[7]").then_some("Rent is 900") }]),
                _ => file,
            };
            (axum::http::StatusCode::OK, Json(json!({ "ok": true, "value": value })))
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = axum::Router::new().fallback(answer);
    tokio::spawn(async move { axum::serve(listener, router).await });
    (url, asked)
}

#[tokio::test]
async fn a_file_waits_for_conduit_goes_with_the_message_and_leaves_with_the_chat() {
    let mut b = bench(LONG);
    let key = "0b0e7a5e-6f0e-4b8e-9d61-3a1f6c1f2a10";
    let held = b.dir.path().join("data/uploads").join(key);
    let state = async |b: &Bench, file| {
        serde_json::to_value(b.runtime.given(&b.chat, key, "rent.txt", file).await.unwrap())
            .unwrap()
    };
    assert!(b.runtime.take_part("../../config.json", "", 0).is_err());
    b.runtime.take_part(key, "UmVudCBp", 0).unwrap();
    // the same part again: its answer was lost
    b.runtime.take_part(key, "cyA5MDA=", 6).unwrap();
    b.runtime.take_part(key, "cyA5MDA=", 6).unwrap();
    assert_eq!(state(&b, None).await["state"], "key");
    b.runtime.set_conduit_key("k3y").unwrap();
    let set = |url: String| {
        let mut config = (*b.runtime.config()).clone();
        config.conduit.url = url;
        b.runtime.set_config(config).unwrap();
    };
    set("http://127.0.0.1:9/mcp".into());
    assert_eq!(state(&b, None).await["state"], "waiting", "Conduit is not open");
    assert!(held.exists(), "it is kept until then");

    let (url, asked) = conduit().await;
    set(url);
    let given = state(&b, None).await;
    assert_eq!((&given["state"], &given["file"]["id"]), (&"ready".into(), &7.into()));
    assert!(!held.exists(), "Conduit has it: there is one copy");
    assert!(asked.lock().unwrap()[0].ends_with("name=rent.txt Rent is 900"));
    assert_eq!(state(&b, None).await["state"], "ready", "asked again, as its answer was lost");

    b.runtime.send_all(&b.chat, "hello how much", &[], &[7]).await.unwrap();
    b.turn_end().await;
    let got = b.file("got");
    assert!(got.contains("F7 rent.txt (all of it)") && got.contains("Rent is 900"), "{got}");
    let said = b.runtime.open(&b.chat).unwrap().1[0].clone();
    assert_eq!((said.text.as_str(), said.files[0].name.as_str()), ("hello how much", "rent.txt"));

    // this agent has no tool to look again, so the next question brings it along
    b.runtime.send_all(&b.chat, "hello and the deposit", &[], &[]).await.unwrap();
    b.turn_end().await;
    assert_eq!(b.file("got").matches("Rent is 900").count(), 2);

    b.runtime.keep_file(&b.chat, &said.id, 7).await.unwrap();
    assert!(b.runtime.open(&b.chat).unwrap().1[0].files[0].kept);

    let chat = b.chat.clone();
    b.runtime.delete(&chat).unwrap();
    for _ in 0..50 {
        if asked.lock().unwrap().iter().any(|a| *a == format!("forget chat={chat} ")) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("Conduit was not told: {:?}", asked.lock().unwrap());
}
