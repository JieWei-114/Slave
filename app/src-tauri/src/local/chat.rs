//! The model's server: `/v1/chat/completions`, streamed. Nothing in it is specific to mlx-lm but
//! the progress lines, so another server that speaks it will do.

use std::time::Duration;

use serde_json::{Value, json};

use crate::types::Spent;

/// How an error begins after which the server is of no more use.
pub const LOST: &str = "The model's server";

pub enum Piece {
    Text(String),
    Status(String),
}

#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub reasoning: String,
    /// The field it came in, and what some send along to have it back as it was.
    pub reasoning_as: String,
    pub details: Vec<Value>,
    pub calls: Vec<Value>,
    /// The whole conversation's tokens, this answer included.
    pub tokens: Option<u64>,
    pub spent: Spent,
}

pub async fn healthy(port: u16, pass: &str) -> bool {
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build();
    let Ok(client) = client else { return false };
    let answer =
        client.get(format!("http://127.0.0.1:{port}/health")).bearer_auth(pass).send().await;
    let Some(answer) = answer.ok().filter(|a| a.status().is_success()) else { return false };
    // one answers before its model is there
    let said = answer.bytes().await.unwrap_or_default();
    let said: Value = serde_json::from_slice(&said).unwrap_or_default();
    said["model_ready"] != false
}

/// Fills `answer` as it comes, so what came before an interruption is there.
pub async fn ask(
    port: u16,
    pass: &str,
    request: &Value,
    answer: &mut Answer,
    mut show: impl FnMut(Piece),
) -> Result<(), String> {
    let client = reqwest::Client::builder().no_proxy().build().map_err(|e| e.to_string())?;
    let mut response = client
        .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .header("content-type", "application/json")
        .header(crate::runtime::relay::PASS, pass)
        .bearer_auth(pass)
        .body(request.to_string())
        .send()
        .await
        .map_err(|e| format!("{LOST} does not answer: {e}"))?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(format!("The model: {status} {}", response.text().await.unwrap_or_default()));
    }
    let mut buffer = Vec::new();
    let mut finished = false;
    while let Some(bytes) = response.chunk().await.map_err(|e| format!("{LOST} broke off: {e}"))? {
        buffer.extend_from_slice(&bytes);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if let Some(progress) = line.strip_prefix(": keepalive ") {
                show(Piece::Status(format!("Reading {progress} tokens…")));
            } else if let Some(data) = line.strip_prefix("data:") {
                if data.trim() == "[DONE]" {
                    finished = true;
                    continue;
                }
                let data: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
                finished |= take(&data, answer, &mut show)?;
            }
        }
    }
    whole(&mut answer.calls);
    if finished { Ok(()) } else { Err(format!("{LOST} ended in the middle of an answer")) }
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
    for part in delta["reasoning_details"].as_array().into_iter().flatten() {
        add_detail(&mut answer.details, part);
    }
    let named = |name: &'static str| Some((name, delta[name].as_str().filter(|t| !t.is_empty())?));
    if let Some((name, text)) = named("reasoning").or_else(|| named("reasoning_content")) {
        answer.reasoning_as = name.into();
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
    for part in delta["tool_calls"].as_array().into_iter().flatten() {
        add_call(&mut answer.calls, part);
    }
    match choice["finish_reason"].as_str() {
        Some("length") if answer.calls.is_empty() => {
            Err("The answer grew too long and was cut. Ask for a smaller step.".into())
        }
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

/// A thought that goes on is one again; order and all else stay as they came.
fn add_detail(details: &mut Vec<Value>, part: &Value) {
    let last =
        details.last_mut().filter(|d| d["type"] == part["type"] && d["index"] == part["index"]);
    let Some((old, new)) = last.and_then(|d| Some((d.as_object_mut()?, part.as_object()?))) else {
        details.push(part.clone());
        return;
    };
    for (name, value) in new.iter().filter(|(_, value)| !value.is_null()) {
        match (old.get_mut(name), value) {
            (Some(Value::String(all)), Value::String(more))
                if ["text", "summary", "data"].contains(&&**name) =>
            {
                all.push_str(more);
            }
            _ => drop(old.insert(name.clone(), value.clone())),
        }
    }
}

/// A call comes whole, or in pieces that say by `index` which one they go on with.
fn add_call(calls: &mut Vec<Value>, part: &Value) {
    let more = part.pointer("/function/arguments").and_then(Value::as_str).unwrap_or_default();
    let id = part["id"].as_str().filter(|id| !id.is_empty());
    let goes_on = part["index"].as_u64().and_then(|index| {
        calls.iter_mut().rev().find(|c| c["index"] == index && id.is_none_or(|id| c["id"] == id))
    });
    // one with a name, after a whole one, is the next: some number them all 0 and give no id
    let named = part["function"]["name"].as_str().is_some_and(|name| !name.is_empty());
    let goes_on = goes_on.filter(|call| id.is_some() || !named || !is_whole(call));
    if let Some(call) = goes_on {
        if let Some(Value::String(arguments)) = call.pointer_mut("/function/arguments") {
            arguments.push_str(more);
        }
        return;
    }
    // with all else it brings: Gemini wants its signature back
    let mut call = part.clone();
    call["type"] = json!("function");
    call["id"] = json!(id.map_or_else(|| uuid::Uuid::new_v4().to_string(), Into::into));
    call["function"] = json!({ "name": part["function"]["name"], "arguments": more });
    calls.push(call);
}

fn is_whole(call: &Value) -> bool {
    let arguments = call["function"]["arguments"].as_str().unwrap_or_default();
    serde_json::from_str::<Value>(arguments).is_ok_and(|a| a.is_object())
}

/// Written back to the server as text it parses again: broken text would fail every turn.
fn whole(calls: &mut [Value]) {
    for call in calls {
        if let Some(fields) = call.as_object_mut() {
            fields.remove("index");
        }
        if !is_whole(call) {
            call["function"]["arguments"] = json!("{}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_in_pieces_are_put_together_and_what_they_bring_is_kept() {
        let part = |index: u64, id: Value, name: Value, arguments: &str| {
            json!({ "index": index, "id": id,
                "function": { "name": name, "arguments": arguments } })
        };
        let mut first = part(0, json!("a"), json!("read"), "");
        first["extra_content"] = json!({ "google": { "thought_signature": "s" } });
        let mut calls = vec![];
        for part in [
            first,
            part(0, Value::Null, Value::Null, "{\"path\":"),
            part(1, json!("b"), json!("list"), "{}"),
            part(0, Value::Null, Value::Null, "\"x\"}"),
            // some send whole ones that all say 0; and this one broke off
            part(0, json!("c"), json!("list"), "{\"a"),
            part(2, Value::Null, json!("list"), "{}"),
            part(2, Value::Null, json!("list"), "{\"n\":2}"),
        ] {
            add_call(&mut calls, &part);
        }
        whole(&mut calls);

        let arguments: Vec<_> = calls.iter().map(|c| &c["function"]["arguments"]).collect();
        assert_eq!(arguments, ["{\"path\":\"x\"}", "{}", "{}", "{}", "{\"n\":2}"]);
        assert_eq!(calls[0]["extra_content"]["google"]["thought_signature"], "s");
        assert!(calls[0].get("index").is_none());
    }

    #[test]
    fn a_thought_goes_back_as_it_came() {
        let part = |more: Value| {
            let mut part = json!({ "type": "reasoning.text", "index": 0 });
            part.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            part
        };
        let secret = json!({ "type": "reasoning.encrypted", "index": 1, "data": "x" });
        let mut details = vec![];
        for part in [
            part(json!({ "text": "It " })),
            part(json!({ "text": "is", "signature": null })),
            part(json!({ "signature": "s" })),
            secret.clone(),
        ] {
            add_detail(&mut details, &part);
        }

        assert_eq!(details, [part(json!({ "text": "It is", "signature": "s" })), secret]);
    }
}
