//! How much of each plan is used, asked of the agents' own programs. Costs no tokens: no message is
//! sent to a model.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::Instant;

use super::{Event, Runtime, find, lock, now, unnested};
use crate::config::AgentKind;
use crate::types::Limit;

const FRESH: Duration = Duration::from_secs(300);
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Plans {
    asked: Mutex<Option<Instant>>,
    /// Why there is no answer, by the plan's name.
    problems: Mutex<HashMap<&'static str, String>>,
}

impl Runtime {
    pub(super) fn plan_problems(&self) -> HashMap<&'static str, String> {
        lock(&self.plan.problems).clone()
    }

    /// Asks in the background, unless it was done a moment ago.
    pub fn ask_plans(self: &Arc<Self>) {
        {
            let mut asked = lock(&self.plan.asked);
            if asked.is_some_and(|at| at.elapsed() < FRESH) {
                return;
            }
            *asked = Some(Instant::now());
        }
        for (name, kind) in [("Claude", AgentKind::ClaudeCli), ("Codex", AgentKind::CodexAppServer)]
        {
            let runtime = self.clone();
            tokio::spawn(async move {
                let heard = tokio::time::timeout(PATIENCE, runtime.ask_plan(kind)).await;
                let kept =
                    heard.unwrap_or_else(|_| Err("it did not answer".into())).and_then(|limits| {
                        match limits.is_empty() {
                            true => Err("this account has no plan with limits".into()),
                            false => lock(&runtime.store).set_plan(kind, &limits, now()),
                        }
                    });
                match kept {
                    Ok(()) => lock(&runtime.plan.problems).remove(name),
                    Err(e) => lock(&runtime.plan.problems).insert(name, e),
                };
                runtime.tell("", Event::Plans);
            });
        }
    }

    async fn ask_plan(&self, kind: AgentKind) -> Result<Vec<Limit>, String> {
        let config = self.config();
        let agent = config.agents.iter().find(|a| a.kind == kind).ok_or("not in the list")?;
        let path = self.path().await;
        let program = find(&agent.program, path).ok_or("not installed")?;
        let mut command = Command::new(program);
        command.env("PATH", path).current_dir(std::env::temp_dir());
        if kind == AgentKind::ClaudeCli {
            command.args([
                "--print",
                "--verbose",
                "--input-format=stream-json",
                "--output-format=stream-json",
                "--setting-sources=",
                "--strict-mcp-config",
                "--no-session-persistence",
            ]);
            let ask = |what: &str| {
                json!({ "type": "control_request", "request_id": what,
                    "request": { "subtype": what } })
            };
            let said = converse(command, &[ask("initialize"), ask("get_usage")]).await?;
            let store = lock(&self.store);
            let limit = |(key, label): (&str, &str)| {
                let window = &said["response"]["response"]["rate_limits"][key];
                Some(Limit {
                    label: label.into(),
                    used_percent: window["utilization"].as_f64()?,
                    resets_at: window["resets_at"].as_str().and_then(|at| store.unix(at).ok()),
                })
            };
            Ok([("five_hour", "5h"), ("seven_day", "7d")].into_iter().filter_map(limit).collect())
        } else {
            command.arg("app-server");
            let client = json!({ "name": "slave", "title": "Slave", "version": "0" });
            let said = converse(
                command,
                &[
                    json!({ "id": 1, "method": "initialize", "params": { "clientInfo": client } }),
                    json!({ "method": "initialized" }),
                    // a sign-in some days old is refused below unless it is renewed first
                    json!({ "id": 2, "method": "account/read", "params": { "refreshToken": true } }),
                    json!({ "id": 3, "method": "account/rateLimits/read", "params": null }),
                ],
            )
            .await?;
            Ok(crate::agent::codex_limits(&said["result"]["rateLimits"]))
        }
    }
}

/// Says each line when the one before was answered. Gives the last answer.
async fn converse(mut command: Command, lines: &[Value]) -> Result<Value, String> {
    unnested(&mut command);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no input")?;
    let mut said = BufReader::new(child.stdout.take().ok_or("no output")?).lines();
    let mut last = Value::Null;
    for line in lines {
        stdin.write_all(format!("{line}\n").as_bytes()).await.map_err(|e| e.to_string())?;
        let id = if line["id"].is_null() { &line["request_id"] } else { &line["id"] };
        while !id.is_null() {
            let answer = said.next_line().await.map_err(|e| e.to_string())?;
            let answer = answer.ok_or("it ended without an answer")?;
            let Ok(answer) = serde_json::from_str::<Value>(&answer) else { continue };
            if answer["id"] != *id && answer["response"]["request_id"] != *id {
                continue;
            }
            let error = answer.pointer("/error/message").or(answer.pointer("/response/error"));
            if let Some(error) = error.and_then(Value::as_str) {
                return Err(error.chars().take(300).collect());
            }
            last = answer;
            break;
        }
    }
    Ok(last)
}
