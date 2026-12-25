//! The model studio's own rules, against a stand-in for the program that trains.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use slave_core::runtime::{Event, Notice, Runtime, Timing};
use tokio::sync::mpsc;

/// Its last argument is the job. A model whose folder is called "better" does the exam well.
const PROGRAM: &str = r#"#!/bin/sh
job=$(cat "$4")
port=$(echo "$job" | sed -n 's/.*"port":\([0-9]*\).*/\1/p')
model=$(echo "$job" | sed -n 's/.*"model":"\([^"]*\)".*/\1/p')
out=$(echo "$job" | sed -n 's/.*"out":"\([^"]*\)".*/\1/p')
case "$job" in
  *'"do":"about"'*) echo '{"kind":"done","model":"who/model"}' ;;
  *'"do":"look"'*) echo '{"kind":"done","type":"qwen3","grows":true}' ;;
  *'"do":"grow"'*) mkdir -p "$out"; echo '{}' > "$out/config.json"; echo x > "$out/model.safetensors"
    echo '{"kind":"done","same":{"exact":{"kl":0}}}' ;;
  *'"do":"exam"'*) case "$model" in
      *studio/models*) echo '{"kind":"done","right":9,"wrong":0,"unknown":0,"doubtful":0,"marks":"rrrrrrrrr","answers":[]}' ;;
      *) echo '{"kind":"done","right":0,"wrong":9,"unknown":0,"doubtful":0,"marks":"wwwwwwwww","answers":[]}' ;;
    esac ;;
  *'"do":"train"'*)
    echo '{"kind":"step","step":1,"hard":2.5}'
    while read -r order; do
      case "$order" in
        *stop*) mkdir -p "$out/step-0000001"; echo '{"kind":"saved","step":1,"best":{"step":1,"loss":2}}'
          echo '{"kind":"done","step":1,"stopped":true}'; exit 0 ;;
        *) echo "{\"kind\":\"state\",\"state\":\"paused\",\"net\":\"$(curl -s -m 2 http://127.0.0.1:$port 2>&1; echo $?)\"}" ;;
      esac
    done ;;
esac
"#;

struct Bench {
    runtime: Arc<Runtime>,
    notices: mpsc::UnboundedReceiver<Notice>,
    dir: tempfile::TempDir,
}

fn open(dir: &tempfile::TempDir) -> (Arc<Runtime>, mpsc::UnboundedReceiver<Notice>) {
    let (sender, notices) = mpsc::unbounded_channel();
    let sink = Box::new(move |n| drop(sender.send(n)));
    let runtime = Runtime::new(&dir.path().join("data"), Timing::default(), sink).unwrap();
    (runtime, notices)
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("data/studio");
    std::fs::create_dir_all(home.join("env/bin")).unwrap();
    let program = home.join("env/bin/python");
    std::fs::write(&program, PROGRAM).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(home.join("programs"), "mlx-lm==0.32.2").unwrap();
    let given = dir.path().join("given");
    std::fs::create_dir_all(&given).unwrap();
    std::fs::write(given.join("config.json"), "{}").unwrap();
    std::fs::write(given.join("model.safetensors"), "x").unwrap();
    let (runtime, notices) = open(&dir);
    Bench { runtime, notices, dir }
}

impl Bench {
    async fn call(&self, what: Value) -> Result<Value, String> {
        self.runtime.studio_do(serde_json::from_value(what).unwrap()).await
    }

    /// Until what there is looks like this.
    async fn until(&mut self, good: impl Fn(&Value) -> bool) -> Value {
        let wait = async {
            loop {
                let state = self.runtime.studio().unwrap();
                if good(&state) {
                    return state;
                }
                while !matches!(self.notices.recv().await.unwrap().event, Event::Studio) {}
            }
        };
        let done = tokio::time::timeout(Duration::from_secs(20), wait).await;
        done.unwrap_or_else(|_| panic!("it never came: {}", self.runtime.studio().unwrap()))
    }

    async fn idle(&mut self) -> Value {
        let state = self.until(|s| s["job"].is_null()).await;
        assert_eq!(state["problem"], "", "{state}");
        state
    }

    async fn given(&mut self) -> String {
        let folder = self.dir.path().join("given").display().to_string();
        self.call(json!({ "do": "add", "model": folder })).await.unwrap();
        self.idle().await["models"][0]["id"].as_str().unwrap().into()
    }

    async fn set(&mut self, kind: &str, line: Value) -> String {
        let text = format!("{line}\n").repeat(20);
        let what = json!({ "do": "import", "name": kind, "kind": kind, "text": text });
        self.call(what).await.unwrap();
        let state = self.runtime.studio().unwrap();
        state["sets"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap().into()
    }
}

#[tokio::test]
async fn a_changed_model_is_used_only_after_it_did_better_and_what_was_given_is_never_deleted() {
    let mut b = bench();
    let old = b.given().await;
    let questions = b.set("questions", json!({ "question": "a", "answers": ["b"] })).await;
    let grow = json!({ "do": "grow", "model": old, "name": "New", "plan": {} });
    b.call(grow.clone()).await.unwrap();
    let state = b.idle().await;
    assert!(b.call(grow).await.unwrap_err().contains("called New already"));
    let new = state["models"][1]["id"].as_str().unwrap().to_owned();
    let made = state["models"][1]["source"].as_str().unwrap().to_owned();
    let using = json!({ "do": "use", "model": new, "name": "Mine" });

    assert!(b.call(using.clone()).await.unwrap_err().contains("same exam first"));
    let exam = json!({ "do": "exam", "models": [new, old], "set": questions, "prompt": "",
        "with_facts": false });
    b.call(exam).await.unwrap();
    let state = b.idle().await;
    assert_eq!(state["verdicts"][&new]["compared"]["gain"], 2.0);
    b.call(using).await.unwrap();

    let agents = b.runtime.config().agents.clone();
    assert_eq!(agents.last().unwrap().model.as_deref(), Some(&*made));
    let remove = |id: &str| json!({ "do": "remove", "what": "model", "id": id });
    assert!(b.call(remove(&new)).await.unwrap_err().contains("an agent uses it"));
    assert!(b.call(remove(&old)).await.unwrap_err().contains("New came from it"));
    let mut config = slave_core::config::Config::clone(&b.runtime.config());
    config.agents.pop();
    b.runtime.set_config(config).unwrap();
    b.call(remove(&new)).await.unwrap();
    assert!(!std::path::Path::new(&made).exists());
    b.call(remove(&old)).await.unwrap();
    assert!(b.dir.path().join("given/model.safetensors").exists(), "the user's own files");
}

#[tokio::test]
async fn the_window_hears_when_the_studio_is_free_again() {
    let mut b = bench();
    b.runtime.studio_about("who/model").await.unwrap();
    // once as it began, and once more as it was over
    let mut heard = 0;
    while b.notices.try_recv().is_ok() {
        heard += 1;
    }
    assert!(b.runtime.studio().unwrap()["job"].is_null());
    assert_eq!(heard, 2);
}

#[tokio::test]
async fn one_job_at_a_time_and_a_stopped_run_keeps_what_it_learned() {
    let mut b = bench();
    let model = b.given().await;
    let set = b.set("examples", json!({ "prompt": "a", "completion": "b" })).await;
    // it takes a call and says nothing: who reaches it waits, and curl then says 28
    let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = open.local_addr().unwrap().port();
    let spec = json!({ "steps": 9, "lr": 0.1, "rules": [], "port": port });
    let train = json!({ "do": "train", "name": "First", "model": model, "set": set, "spec": spec });

    let run = b.call(train.clone()).await.unwrap().as_str().unwrap().to_owned();
    b.until(|s| s["job"]["progress"]["step"] == 1).await;
    assert!(b.call(train).await.unwrap_err().contains("one thing at a time"));
    let remove = json!({ "do": "remove", "what": "run", "id": run });
    assert!(b.call(remove).await.unwrap_err().contains("at work"));
    b.call(json!({ "do": "tell", "order": { "do": "pause" } })).await.unwrap();
    let paused = b.until(|s| s["job"]["progress"]["state"] == "paused").await;
    // 7: it could not reach it
    let net = paused["job"]["progress"]["net"].clone();
    assert_eq!(net, "7", "it has no network");
    b.call(json!({ "do": "stop" })).await.unwrap();
    let state = b.idle().await;

    let one = &state["runs"][0];
    assert_eq!((&one["state"], &one["step"]), (&json!("stopped"), &json!(1)));
    assert_eq!((&one["saved"], &one["best"]["step"]), (&json!([1]), &json!(1)));
    let log = b.runtime.studio_log(&run).unwrap();
    assert!(log.iter().any(|l| l["hard"] == 2.5), "{log:?}");
    let on = json!({ "do": "go_on", "run": run, "step": 1, "steps": 1 });
    assert!(b.call(on).await.unwrap_err().contains("ask for more"));

    // what came after the checkpoint it goes on from is of another way
    let late = b.dir.path().join(format!("data/studio/runs/{run}/step-0000007"));
    std::fs::create_dir(&late).unwrap();
    let on = json!({ "do": "go_on", "run": run, "step": 1, "steps": 5 });
    b.call(on).await.unwrap();
    assert!(!late.exists());
    // stopped before a new step there is no other way yet
    b.call(json!({ "do": "stop" })).await.unwrap();
    assert_eq!(b.idle().await["runs"][0]["saved"], json!([1, 7]));
}

#[tokio::test]
async fn going_on_that_fails_at_its_start_loses_no_checkpoint() {
    let mut b = bench();
    let model = b.given().await;
    let set = b.set("examples", json!({ "prompt": "a", "completion": "b" })).await;
    let spec = json!({ "steps": 9, "rules": [] });
    let train = json!({ "do": "train", "name": "First", "model": model, "set": set, "spec": spec });
    let run = b.call(train).await.unwrap().as_str().unwrap().to_owned();
    b.until(|s| s["job"]["progress"]["step"] == 1).await;
    b.call(json!({ "do": "stop" })).await.unwrap();
    b.idle().await;
    let late = b.dir.path().join(format!("data/studio/runs/{run}/step-0000007"));
    std::fs::create_dir(&late).unwrap();
    std::fs::write(late.join("trained.safetensors"), "x").unwrap();
    let log = b.runtime.studio_log(&run).unwrap();
    let program = b.dir.path().join("data/studio/env/bin/python");
    let fails = r#"#!/bin/sh
echo '{"kind":"error","text":"too little memory"}'; exit 1"#;
    std::fs::write(&program, fails).unwrap();

    let on = json!({ "do": "go_on", "run": run, "step": 1, "steps": 12 });
    b.call(on).await.unwrap();
    let state = b.until(|s| s["job"].is_null()).await;

    let one = &state["runs"][0];
    assert_eq!((&one["state"], &one["problem"]), (&json!("failed"), &json!("too little memory")));
    assert_eq!((&one["saved"], &one["step"]), (&json!([1, 7]), &json!(7)));
    assert!(late.join("trained.safetensors").exists());
    assert_eq!(b.runtime.studio_log(&run).unwrap(), log);
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_slave_names_what_is_trained_and_lets_it_put_down_a_checkpoint() {
    let mut b = bench();
    assert!(b.runtime.goes_on().unwrap().is_empty());
    let model = b.given().await;
    let set = b.set("examples", json!({ "prompt": "a", "completion": "b" })).await;
    let spec = json!({ "steps": 9, "rules": [] });
    let train = json!({ "do": "train", "name": "First", "model": model, "set": set, "spec": spec });
    b.call(train).await.unwrap();
    b.until(|s| s["job"]["progress"]["step"] == 1).await;
    let going = b.runtime.goes_on().unwrap();
    assert!(going.len() == 1 && going[0].contains("First"), "{going:?}");

    b.runtime.end_training(Duration::from_secs(10));
    b.runtime.shutdown();

    let run = &b.runtime.studio().unwrap()["runs"][0];
    assert_eq!((&run["state"], &run["saved"]), (&json!("stopped"), &json!([1])));
}

#[tokio::test]
async fn setting_up_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let (runtime, notices) = open(&dir);
    let mut b = Bench { runtime, notices, dir };
    b.call(json!({ "do": "set_up" })).await.unwrap();

    b.call(json!({ "do": "stop" })).await.unwrap();

    // looking for uv and the network take longer than this
    let free = tokio::time::timeout(Duration::from_millis(300), b.idle()).await;
    assert!(free.is_ok(), "it goes on");
}

#[tokio::test]
async fn a_run_cut_off_by_closing_slave_says_so() {
    let mut b = bench();
    let model = b.given().await;
    let set = b.set("examples", json!({ "text": "a" })).await;
    let spec = json!({ "steps": 9, "rules": [] });
    let train = json!({ "do": "train", "name": "First", "model": model, "set": set, "spec": spec });
    b.call(train).await.unwrap();
    b.until(|s| s["job"]["progress"]["step"] == 1).await;
    // as if it had been killed: what it kept says that the run goes on
    let kept = b.dir.path().join("data/slave.db");
    let copy = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(copy.path().join("data")).unwrap();
    let from = rusqlite::Connection::open(&kept).unwrap();
    let to = copy.path().join("data/slave.db").display().to_string();
    from.execute("VACUUM INTO ?1", [to]).unwrap();
    b.runtime.shutdown();
    let models = copy.path().join("data/studio/models");
    for name in ["a", "b.new", "b.new.making"] {
        std::fs::create_dir_all(models.join(name)).unwrap();
    }

    let (runtime, _notices) = open(&copy);

    let state = runtime.studio().unwrap();
    assert_eq!(state["runs"][0]["state"], "stopped");
    assert!(state["runs"][0]["problem"].as_str().unwrap().contains("Slave was closed"));
    let left: Vec<_> = std::fs::read_dir(models).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["a"], "what was half made is gone, what is finished stays");
}
