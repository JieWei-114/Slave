//! The model's server: `/v1/chat/completions`, streamed. Nothing in it is specific to mlx-lm but
//! the progress lines, so another server that speaks it will do.

use std::time::Duration;

use serde_json::{Value, json};

use crate::types::Spent;

pub enum Piece {
    Text(String),
    Status(String),
}

#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub reasoning: String,
    pub calls: Vec<Value>,
    /// The whole conversation's tokens, this answer included.
    pub tokens: Option<u64>,
    pub spent: Spent,
}

pub async fn healthy(port: u16) -> bool {
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build();
    let Ok(client) = client else { return false };
    let answer = client.get(format!("http://127.0.0.1:{port}/health")).send().await;
    answer.is_ok_and(|a| a.status().is_success())
}

/// Fills `answer` as it comes, so what came before an interruption is there.
pub async fn ask(
    port: u16,
    request: &Value,
    answer: &mut Answer,
    mut show: impl FnMut(Piece),
) -> Result<(), String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let mut response = client
        .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .header("content-type", "application/json")
        .body(request.to_string())
        .send()
        .await
        .map_err(|e| format!("The model's server does not answer: {e}"))?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(format!("The model: {status} {}", response.text().await.unwrap_or_default()));
    }
    let mut buffer = Vec::new();
    let mut finished = false;
    while let Some(bytes) =
        response.chunk().await.map_err(|e| format!("The model's server broke off: {e}"))?
    {
        buffer.extend_from_slice(&bytes);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if let Some(progress) = line.strip_prefix(": keepalive ") {
                show(Piece::Status(format!("Reading {progress} tokens…")));
            } else if line == "data: [DONE]" {
                finished = true;
            } else if let Some(data) = line.strip_prefix("data: ") {
                let data: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
                finished |= take(&data, answer, &mut show)?;
            }
        }
    }
    if finished {
        Ok(())
    } else {
        Err("The model's server ended in the middle of an answer".into())
    }
}

/// One chunk. True once the model said why it stopped.
fn take(data: &Value, answer: &mut Answer, show: &mut impl FnMut(Piece)) -> Result<bool, String> {
    if !data["error"].is_null() {
        return Err(format!("The model: {}", data["error"]));
    }
    if let Some(total) = data["usage"]["total_tokens"].as_u64() {
        answer.tokens = Some(total);
        let count = |pointer| data["usage"].pointer(pointer).and_then(Value::as_u64).unwrap_or(0);
        let cached = count("/prompt_tokens_details/cached_tokens");
        answer.spent = Spent {
            fresh: count("/prompt_tokens").saturating_sub(cached),
            cached,
            written: count("/completion_tokens"),
        };
    }
    let choice = &data["choices"][0];
    let delta = &choice["delta"];
    if let Some(text) = delta["reasoning"].as_str().filter(|t| !t.is_empty()) {
        if answer.reasoning.is_empty() {
            show(Piece::Status("Thinking…".into()));
        }
        answer.reasoning.push_str(text);
    }
    if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
        // the model starts with empty lines before a tool call; they are not an answer
        if !(answer.text.is_empty() && text.trim().is_empty()) {
            answer.text.push_str(text);
            show(Piece::Text(text.into()));
        }
    }
    for call in delta["tool_calls"].as_array().into_iter().flatten() {
        let function = &call["function"];
        let arguments = function["arguments"].as_str().unwrap_or("{}");
        // written back to the server as text it parses again: broken text would fail every turn
        let arguments = if serde_json::from_str::<Value>(arguments).is_ok_and(|a| a.is_object()) {
            arguments
        } else {
            "{}"
        };
        answer.calls.push(json!({ "id": call["id"], "type": "function",
            "function": { "name": function["name"], "arguments": arguments } }));
    }
    match choice["finish_reason"].as_str() {
        Some("length") if answer.calls.is_empty() => {
            Err("The answer grew too long and was cut. Ask for a smaller step.".into())
        }
        Some(_) => Ok(true),
        None => Ok(false),
    }
}
