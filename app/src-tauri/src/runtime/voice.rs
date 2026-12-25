//! Speech on this machine. To text: a model of its own, there only while it is used. The sound goes
//! through a pipe, is never written to disk, and the program that hears it has no network.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::{Event, Programs, Runtime, find, lock};
use crate::{lock as sandbox, model};

const LISTEN: &str = include_str!("voice/listen.py");
/// Changing it sets the programs up again.
const PROGRAMS: &str = "mlx-audio==0.6.13";
const DOWNLOAD: &str =
    "import sys; from huggingface_hub import snapshot_download as d; d(sys.argv[1])";
const SAY: &str = "/usr/bin/say";
const LOAD: Duration = Duration::from_secs(90);
const HEAR: Duration = Duration::from_secs(120);
/// Five minutes of sound, as base64.
const MOST: usize = 13_000_000;

#[derive(Default)]
pub struct Voice {
    /// Held while it hears: one after the other.
    ear: Arc<tokio::sync::Mutex<Option<Ear>>>,
    setup: Mutex<Setup>,
    /// Dropped, it stops what is being read aloud.
    mouth: Mutex<Option<oneshot::Sender<()>>>,
}

/// A voice that reads aloud.
#[derive(Serialize)]
pub struct Reader {
    name: String,
    language: String,
}

#[derive(Default)]
struct Setup {
    step: Option<&'static str>,
    error: Option<String>,
}

#[derive(Serialize)]
pub struct State {
    /// Everything it needs is on this machine.
    ready: bool,
    /// What is being downloaded now.
    step: Option<&'static str>,
    error: Option<String>,
}

impl Voice {
    /// The process that hears, while there is one and it is not busy.
    pub(super) fn process(&self) -> Option<i32> {
        let ear = self.ear.try_lock().ok()?;
        i32::try_from(ear.as_ref()?.child.id()?).ok()
    }

    /// Lets the model go, unless it is hearing. Whether there was one.
    pub(super) fn rest(&self) -> bool {
        self.ear.try_lock().is_ok_and(|mut ear| ear.take().is_some())
    }
}

struct Ear {
    model: PathBuf,
    // ended when this is dropped
    child: Child,
    to: ChildStdin,
    from: Lines<BufReader<ChildStdout>>,
    /// Counts what it heard, to tell whether it was silent since.
    heard: u64,
}

impl Ear {
    async fn open(home: &Path, model: PathBuf) -> Result<Self, String> {
        model::room_for(&model)?;
        let log = File::create(home.join("log")).map_err(|e| format!("voice: {e}"))?;
        let mut child = Command::new(sandbox::PROGRAM)
            .args(["-p", &sandbox::closed()])
            .arg(python(home))
            .args(["-I", "-c", LISTEN])
            .arg(&model)
            .env("HF_HUB_OFFLINE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("The voice model did not start: {e}"))?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("The voice model did not start".into());
        };
        let from = BufReader::new(from).lines();
        let mut ear = Self { model, child, to, from, heard: 0 };
        ear.answer(LOAD).await?;
        Ok(ear)
    }

    async fn answer(&mut self, most: Duration) -> Result<String, String> {
        let line = match timeout(most, self.from.next_line()).await {
            Ok(Ok(Some(line))) => line,
            Ok(_) => {
                return Err("The voice model ended. Its log is in Slave's data, voice/log".into());
            }
            Err(_) => return Err("The voice model took too long".into()),
        };
        let answer: Value = serde_json::from_str(&line).map_err(|e| format!("voice: {e}"))?;
        match answer["text"].as_str() {
            Some(text) => Ok(text.into()),
            None => Err(format!("voice: {}", answer["error"].as_str().unwrap_or(&line))),
        }
    }

    async fn hear(&mut self, sound: &str, words: &str) -> Result<String, String> {
        let line = format!("{}\n", json!({ "sound": sound, "words": words }));
        self.to.write_all(line.as_bytes()).await.map_err(|e| format!("voice: {e}"))?;
        self.answer(HEAR).await
    }
}

/// A line of `say -v ?`: "Tingting            zh_CN    # 你好！"
fn reader(line: &str) -> Option<Reader> {
    let (name, language) = line.split('#').next()?.trim().rsplit_once(' ')?;
    Some(Reader { name: name.trim().into(), language: language.into() })
}

fn python(home: &Path) -> PathBuf {
    home.join("env/bin/python")
}

/// Runs a program to its end; what it said last is why it failed.
pub(super) async fn run(programs: &Programs, command: &mut Command) -> Result<(), String> {
    let command = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = command.process_group(0).kill_on_drop(true).spawn().map_err(|e| e.to_string())?;
    let _held = programs.hold(&child);
    let out = child.wait_with_output().await;
    let out = out.map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let last: Vec<&str> = said.lines().rev().filter(|l| !l.trim().is_empty()).take(3).collect();
    Err(last.into_iter().rev().collect::<Vec<_>>().join(" "))
}

impl Runtime {
    fn voice_home(&self) -> PathBuf {
        self.data.join("voice")
    }

    /// The model's folder, if all is there.
    fn voice_model(&self) -> Option<PathBuf> {
        let home = self.voice_home();
        let programs = std::fs::read_to_string(home.join("programs")).ok()?;
        (programs == PROGRAMS && python(&home).exists())
            .then(|| model::folder(&self.config().voice.model))
            .flatten()
    }

    pub fn voice(&self) -> State {
        let setup = lock(&self.voice.setup);
        State { ready: self.voice_model().is_some(), step: setup.step, error: setup.error.clone() }
    }

    /// Downloads what is missing, in the background.
    pub fn set_up_voice(self: &Arc<Self>) {
        {
            let mut setup = lock(&self.voice.setup);
            if setup.step.is_some() {
                return;
            }
            *setup = Setup { step: Some("Downloading the programs"), error: None };
        }
        self.tell("", Event::Voice);
        let runtime = self.clone();
        tokio::spawn(async move {
            let error = runtime.download_voice().await.err();
            *lock(&runtime.voice.setup) = Setup { step: None, error };
            runtime.tell("", Event::Voice);
        });
    }

    async fn download_voice(&self) -> Result<(), String> {
        let home = self.voice_home();
        let python = python(&home);
        std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
        let done = home.join("programs");
        if std::fs::read_to_string(&done).ok().as_deref() != Some(PROGRAMS) || !python.exists() {
            let uv = find("uv", self.path().await)
                .ok_or("uv is not installed. In a terminal: brew install uv")?;
            let mut make = Command::new(&uv);
            run(
                &self.programs,
                make.args(["venv", "--clear", "--python", "3.12"]).arg(home.join("env")),
            )
            .await?;
            let mut fill = Command::new(&uv);
            run(&self.programs, fill.args(["pip", "install", PROGRAMS, "--python"]).arg(&python))
                .await?;
            std::fs::write(&done, PROGRAMS).map_err(|e| format!("{}: {e}", done.display()))?;
        }
        let name = self.config().voice.model.clone();
        if model::folder(&name).is_none() {
            lock(&self.voice.setup).step = Some("Downloading the model");
            self.tell("", Event::Voice);
            run(&self.programs, Command::new(&python).args(["-I", "-c", DOWNLOAD, &name])).await?;
        }
        match model::folder(&name) {
            Some(_) => Ok(()),
            None => Err(format!("{name} is not a whole model")),
        }
    }

    /// What was said. Without sound it only gets ready, which takes as long as the user speaks.
    pub async fn hear(self: &Arc<Self>, sound: Option<&str>) -> Result<String, String> {
        if sound.is_some_and(|s| s.len() > MOST) {
            return Err("At most five minutes at a time".into());
        }
        let model = self.voice_model().ok_or("Voice is not set up (Settings, Voice)")?;
        let words = self.config().voice.words.clone();
        let mut place = self.voice.ear.clone().lock_owned().await;
        // taken out: one that fails, or is given up on halfway, is not used again
        let mut ear = match place.take().filter(|e| e.model == model) {
            Some(ear) => ear,
            None => Ear::open(&self.voice_home(), model).await?,
        };
        let text = match sound {
            Some(sound) => ear.hear(sound, &words).await?,
            None => String::new(),
        };
        ear.heard += 1;
        let heard = ear.heard;
        *place = Some(ear);
        drop(place);
        let (all, idle) = (self.voice.ear.clone(), self.timing.idle);
        tokio::spawn(async move {
            tokio::time::sleep(idle).await;
            let mut place = all.lock().await;
            if place.as_ref().is_some_and(|e| e.heard == heard) {
                *place = None;
            }
        });
        Ok(text)
    }

    pub async fn readers(&self) -> Result<Vec<Reader>, String> {
        let out = Command::new(SAY).args(["-v", "?"]).output().await.map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(reader).collect())
    }

    /// Reads aloud, in place of what is being read. Returns when it is over.
    pub async fn speak(&self, text: &str) -> Result<(), String> {
        self.speak_by(Path::new(SAY), text).await
    }

    /// `speak` by another program, for the tests.
    pub async fn speak_by(&self, program: &Path, text: &str) -> Result<(), String> {
        let (stop, stopped) = oneshot::channel();
        *lock(&self.voice.mouth) = Some(stop);
        let voice = self.config().voice.clone();
        let mut say = Command::new(program)
            .args(["-v", &voice.reader, "-r", &voice.pace.to_string(), "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("reading aloud: {e}"))?;
        if let Some(mut to) = say.stdin.take() {
            // [[ begins a command to the voice
            let text = text.replace("[[", "[ [");
            to.write_all(text.as_bytes()).await.map_err(|e| format!("reading aloud: {e}"))?;
        }
        tokio::select! {
            out = say.wait_with_output() => {
                let out = out.map_err(|e| e.to_string())?;
                if out.status.success() { return Ok(()) }
                Err(format!("reading aloud: {}", String::from_utf8_lossy(&out.stderr).trim()))
            }
            _ = stopped => Ok(()),
        }
    }

    pub fn hush(&self) {
        lock(&self.voice.mouth).take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_with_spaces_in_its_name_is_read_whole() {
        let one = reader("Eddy (Chinese (China mainland)) zh_CN    # 你好！我叫Eddy。").unwrap();

        assert_eq!((&*one.name, &*one.language), ("Eddy (Chinese (China mainland))", "zh_CN"));
    }
}
