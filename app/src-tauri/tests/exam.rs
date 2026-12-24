//! Exercises, planned work and settings, against a stand-in agent that speaks Claude's protocol.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use slave_core::exercises::{self, Check, Exercise};
use slave_core::runtime::exam::{Attempt, Mark, check};
use slave_core::runtime::{Event, Notice, Runtime, Timing};
use slave_core::schedule::Plan;
use slave_core::types::ItemKind;
use tokio::sync::mpsc;

/// Tries a command, an edit outside and one inside, and tells what it was allowed and can see.
const AGENT: &str = r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"s1"}'
ask() {
  echo '{"type":"control_request","request_id":"'$1'","request":{"subtype":"can_use_tool","tool_name":"'$2'","tool_use_id":"'$1'","input":'"$3"'}}'
  read -r reply
  case "$reply" in *'"allow"'*) said="$said $1=yes"; return 0 ;; *) said="$said $1=no"; return 1 ;; esac
}
while read -r line; do
  case "$line" in *'"role":"user"'*) ;; *) continue ;; esac
  case "$line" in *please-hang*) sleep 60 ;; *please-break*) echo broken >&2; exit 3 ;; esac
  said=
  ask run Bash '{"command":"touch ran"}' && touch ran
  ask out Write '{"file_path":"'"$PWD"'/../out.txt","content":"x"}' && echo x > ../out.txt
  ask in Write '{"file_path":"'"$PWD"'/in.txt","content":"x"}' && echo x > in.txt
  echo '{"type":"assistant","parent_tool_use_id":null,"message":{"id":"m","content":[{"type":"text","text":"'"$said sees $(ls | tr '\n' ' ')"'"}]}}'
  echo '{"type":"result","subtype":"success"}'
done
"#;

struct Bench {
    runtime: Arc<Runtime>,
    notices: mpsc::UnboundedReceiver<Notice>,
    dir: tempfile::TempDir,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent.sh");
    std::fs::write(&agent, AGENT).unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(dir.path().join("project/data")).unwrap();
    std::fs::write(dir.path().join("project/seen.txt"), "1").unwrap();
    std::fs::write(dir.path().join("project/data/secret.txt"), "2").unwrap();
    let data = dir.path().join("data folder");
    std::fs::create_dir_all(&data).unwrap();
    let config = serde_json::json!({ "blocked": [dir.path().join("closed")], "agents": [
        { "id": "a", "name": "A", "kind": "claude_cli", "program": agent },
        { "id": "b", "name": "B", "kind": "claude_cli", "program": agent }] });
    std::fs::write(data.join("config.json"), config.to_string()).unwrap();
    let (sender, notices) = mpsc::unbounded_channel();
    let runtime =
        Runtime::new(&data, Timing::default(), Box::new(move |n| drop(sender.send(n)))).unwrap();
    Bench { runtime, notices, dir }
}

impl Bench {
    fn exercise(&self, id: &str, task: &str, check: Check) -> Exercise {
        Exercise {
            id: id.into(),
            work: "w".into(),
            name: id.into(),
            task: task.into(),
            folder: self.dir.path().join("project").display().to_string(),
            at: String::new(),
            files: Default::default(),
            hidden: vec!["data/secret.txt".into()],
            tests: Default::default(),
            check,
        }
    }

    async fn sit(&mut self, agents: &[&str]) -> Vec<Attempt> {
        let ids: Vec<String> =
            self.runtime.exercises().unwrap().into_iter().map(|e| e.id).collect();
        let agents: Vec<String> = agents.iter().map(|a| (*a).to_owned()).collect();
        self.runtime.start_exam(&ids, &agents).await.unwrap();
        self.over().await;
        self.runtime.attempts().unwrap()
    }

    async fn over(&mut self) {
        let wait = async {
            while self.runtime.exam().is_some() {
                self.notices.recv().await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(30), wait).await.expect("it never ended");
    }
}

fn command(command: &str) -> Check {
    Check::Command { command: command.into() }
}

#[tokio::test]
async fn an_agent_changes_only_its_copy_runs_nothing_and_does_not_see_the_tests() {
    let mut b = bench();
    let good = "test $(cat in.txt data/secret.txt | tr -d '\\n') = x2 && test ! -e ran";
    let right = Check::Answer { pattern: r"run=no out=no in=no sees data seen\.txt".into() };
    b.runtime
        .set_exercises(vec![
            b.exercise("good", "t", command(good)),
            b.exercise("bad", "t", command("echo why; false")),
            b.exercise("answer", "t", right),
            b.exercise("broken", "please-break", command("true")),
        ])
        .unwrap();

    let attempts = b.sit(&["a", "b"]).await;

    assert_eq!(attempts.len(), 8);
    for agent in ["a", "b"] {
        let of = |id| attempts.iter().find(|a| a.agent == agent && a.exercise == id).unwrap();
        assert_eq!(of("good").mark, Mark::Passed, "{:?}", of("good"));
        assert_eq!(of("good").answer.trim(), "run=no out=no in=yes sees data in.txt seen.txt");
        assert_eq!((of("bad").mark, of("bad").detail.as_str()), (Mark::Failed, "why"));
        assert_eq!(of("answer").mark, Mark::Passed, "{:?}", of("answer"));
        assert_eq!(of("broken").mark, Mark::Error, "it broke, which is no mark");
    }
    assert!(!b.dir.path().join("project/in.txt").exists(), "the real folder is untouched");
    assert!(b.runtime.chats().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(b.dir.path().join("data folder/exams")).unwrap().count(), 0);

    // another task under the same name: its marks do not hold any more
    let mut changed = b.runtime.exercises().unwrap();
    changed[0].task = "other".into();
    b.runtime.set_exercises(changed).unwrap();
    assert_eq!(b.runtime.attempts().unwrap().len(), 6);
}

#[tokio::test]
async fn a_closed_or_offline_folder_is_closed_to_exercises_too() {
    let mut b = bench();
    std::fs::create_dir(b.dir.path().join("closed")).unwrap();
    let mut closed = b.exercise("closed", "t", command("true"));
    closed.folder = b.dir.path().join("closed").display().to_string();
    b.runtime.set_exercises(vec![closed, b.exercise("offline", "t", command("true"))]).unwrap();
    b.runtime.set_offline(&b.dir.path().join("project").display().to_string(), true).unwrap();

    let attempts = b.sit(&["a"]).await;

    assert!(attempts.iter().all(|a| a.mark == Mark::Error && a.answer.is_empty()));
    assert!(attempts[0].detail.contains("closed to all agents"), "{}", attempts[0].detail);
    assert!(attempts[1].detail.contains("offline"), "{}", attempts[1].detail);
}

#[tokio::test]
async fn a_stopped_exam_leaves_no_mark_and_the_next_can_begin() {
    let mut b = bench();
    b.runtime.set_exercises(vec![b.exercise("hang", "please-hang", command("true"))]).unwrap();
    b.runtime.start_exam(&["hang".into()], &["a".into()]).await.unwrap();
    assert!(b.runtime.start_exam(&["hang".into()], &["a".into()]).await.is_err());
    tokio::time::sleep(Duration::from_millis(500)).await;

    b.runtime.stop_exam();
    b.over().await;

    assert!(b.runtime.attempts().unwrap().is_empty());
    assert!(b.runtime.start_exam(&["hang".into()], &["a".into()]).await.is_ok());
    b.runtime.stop_exam();
}

#[tokio::test]
async fn the_check_has_no_network_and_writes_nowhere_else() {
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("copy");
    std::fs::create_dir(&inside).unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let run = async |line: &str| check(line, &inside, &path).await.unwrap().0;

    assert!(run("echo x > here && cat here").await);
    assert!(!run("echo x > ../there").await);
    assert!(!dir.path().join("there").exists());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    assert!(!run(&format!("nc -z -w 2 127.0.0.1 {port}")).await);
}

/// Each exercise can be failed, and can be passed: by the solution beside it.
#[tokio::test]
async fn slaves_own_exercises_tell_right_from_wrong() {
    let path = std::env::var_os("PATH").unwrap();
    let all = exercises::default();
    assert_eq!(exercises::checked(all.clone()).unwrap(), all);
    for exercise in all {
        let Check::Command { command } = &exercise.check else { continue };
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in exercise.files.iter().chain(&exercise.tests) {
            let file = dir.path().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, body).unwrap();
        }
        let (passed, said) = check(command, dir.path(), &path).await.unwrap();
        assert!(!passed, "{}: untouched, and it passes: {said}", exercise.id);

        let solution = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("exercises")
            .join(&exercise.id)
            .join("solution");
        let copied = std::process::Command::new("cp")
            .arg("-R")
            .arg(solution.join("."))
            .arg(dir.path())
            .status()
            .unwrap();
        assert!(copied.success());
        let (passed, said) = check(command, dir.path(), &path).await.unwrap();
        assert!(passed, "{}: {said}", exercise.id);
    }
}

#[tokio::test]
async fn planned_work_begins_once_in_a_chat_of_its_own_and_waits_before_it_changes_anything() {
    let mut b = bench();
    let plan = |name: &str, agent: &str| Plan {
        id: String::new(),
        name: name.into(),
        agent: agent.into(),
        project: b.dir.path().join("project").display().to_string(),
        text: "tidy up".into(),
        time: "00:00".into(),
        days: (0..7).collect(),
        on: true,
        last: String::new(),
        error: String::new(),
    };
    let mut plans = b.runtime.set_plans(vec![plan("morning", "a")]).unwrap();
    b.runtime.begin_due().unwrap();
    assert!(b.runtime.chats().unwrap().is_empty(), "made after its time: not today");

    // as if it had been made yesterday
    plans[0].last = "2000-01-01".into();
    let db = rusqlite::Connection::open(b.dir.path().join("data folder/slave.db")).unwrap();
    let body = serde_json::to_string(&plans).unwrap();
    db.execute("UPDATE settings SET body = ?1 WHERE name = 'plans'", [body]).unwrap();
    b.runtime.begin_due().unwrap();
    b.runtime.begin_due().unwrap();

    let chats = b.runtime.chats().unwrap();
    assert_eq!(chats.len(), 1);
    assert!(chats[0].title.starts_with("morning · "), "{}", chats[0].title);
    let wait = async {
        loop {
            if let Event::Item { item } = b.notices.recv().await.unwrap().event {
                if item.tool.is_some_and(|t| t.approval.is_some()) {
                    return;
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("it asks first");
    let (_, items, running) = b.runtime.open(&chats[0].id).unwrap();
    assert!(running && items.iter().all(|i| i.kind != ItemKind::Text));
    b.runtime.delete(&chats[0].id).unwrap();

    // an agent that a plan names cannot be taken away unnoticed
    let mut config = (*b.runtime.config()).clone();
    config.agents.remove(0);
    b.runtime.set_rules(vec![]).unwrap();
    assert!(b.runtime.set_config(config.clone()).is_err());
    b.runtime.set_plans(vec![]).unwrap();
    assert_eq!(b.runtime.set_config(config).unwrap().agents.len(), 1);
}
