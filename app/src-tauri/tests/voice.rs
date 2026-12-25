//! Speech to text, with a stand-in for the program that hears.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use slave_core::runtime::{Runtime, Timing};

/// Says which process it is and what it was given; "bad" makes it end.
const EAR: &str = r#"#!/bin/sh
echo '{"text":""}'
while read -r line; do
  case "$line" in
    *'"bad"'*) exit 1 ;;
    *'"net"'*) if nc -z -w1 1.1.1.1 443 2>/dev/null; then echo '{"text":"out"}'; else echo '{"text":"kept in"}'; fi ;;
    *Kestrel*) echo "{\"text\":\"$$ with words\"}" ;;
    *) echo "{\"text\":\"$$\"}" ;;
  esac
done
"#;

fn bench(idle: Duration, ready: bool) -> (Arc<Runtime>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (data, model) = (dir.path().join("data"), dir.path().join("model"));
    let bin = data.join("voice/env/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&model).unwrap();
    std::fs::write(model.join("config.json"), "{}").unwrap();
    std::fs::write(model.join("model.safetensors"), "").unwrap();
    std::fs::write(bin.join("python"), EAR).unwrap();
    std::fs::set_permissions(bin.join("python"), std::fs::Permissions::from_mode(0o755)).unwrap();
    if ready {
        std::fs::write(data.join("voice/programs"), "mlx-audio==0.6.13").unwrap();
    }
    let config = json!({ "blocked": [], "voice": { "model": model, "words": "Kestrel" } });
    std::fs::write(data.join("config.json"), config.to_string()).unwrap();
    let timing = Timing { idle, stop: Duration::from_millis(300) };
    (Runtime::new(&data, timing, Box::new(|_| ())).unwrap(), dir)
}

#[tokio::test]
async fn one_program_hears_all_with_the_users_words_and_has_no_network() {
    let (runtime, _dir) = bench(Duration::from_secs(60), true);

    assert_eq!(runtime.hear(None).await.unwrap(), "");
    let first = runtime.hear(Some("one")).await.unwrap();
    let second = runtime.hear(Some("two")).await.unwrap();

    assert!(first.ends_with("with words"));
    assert_eq!(first, second, "the same process");
    assert_eq!(runtime.hear(Some("net")).await.unwrap(), "kept in");
}

#[tokio::test]
async fn one_that_fails_is_replaced_and_a_silent_one_leaves_the_memory() {
    let (runtime, _dir) = bench(Duration::from_millis(300), true);

    let first = runtime.hear(Some("one")).await.unwrap();
    assert!(runtime.hear(Some("bad")).await.is_err());
    let second = runtime.hear(Some("two")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    let third = runtime.hear(Some("three")).await.unwrap();

    assert!(first != second && second != third);
}

#[tokio::test]
async fn it_says_so_when_it_is_not_set_up() {
    let (runtime, _dir) = bench(Duration::from_secs(60), false);

    assert!(runtime.hear(Some("one")).await.unwrap_err().contains("Settings, Voice"));
}

#[tokio::test]
async fn reading_aloud_stops_when_told_and_the_next_replaces_the_last() {
    let (runtime, dir) = bench(Duration::from_secs(60), false);
    let say = dir.path().join("say.sh");
    let script =
        "#!/bin/sh\ncd \"$(dirname \"$0\")\"\necho \"$2 $4 $(cat)\" >> said\nexec sleep 20\n";
    std::fs::write(&say, script).unwrap();
    std::fs::set_permissions(&say, std::fs::Permissions::from_mode(0o755)).unwrap();
    let begin = std::time::Instant::now();
    let read = |text: &'static str| {
        let (runtime, say) = (runtime.clone(), say.clone());
        tokio::spawn(async move { runtime.speak_by(&say, text).await })
    };

    let said = || std::fs::read_to_string(dir.path().join("said")).unwrap_or_default();
    let begun = async |lines: usize| {
        while said().lines().count() < lines {
            assert!(begin.elapsed() < Duration::from_secs(15), "it did not begin");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };

    let first = read("one [[volm 9]]");
    begun(1).await;
    let second = read("two");
    first.await.unwrap().unwrap();
    begun(2).await;
    runtime.hush();
    second.await.unwrap().unwrap();

    assert!(begin.elapsed() < Duration::from_secs(18), "it was read to its end");
    assert_eq!(said(), "Tingting 200 one [ [volm 9]]\nTingting 200 two\n");
}
