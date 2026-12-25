//! One agent asks another: a helper asks a colleague of its team by itself, or the user has one
//! asked. The one who is asked gets the question, what the asker gives it to know, and what it did
//! in this chat before. The user sees who asked whom, and word for word what was given.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::team::{Job, LOOK, Outcome};
use super::{Runtime, lock};
use crate::handover;
use crate::store::Chat;
use crate::types::{ItemKind, ToolStatus};

/// One who was asked may ask another, who may not: each waits for the next, and is a process.
const DEPTH: usize = 2;

const ANSWER: &str = "Another assistant of your team asks you something. Answer from what you know \
and from the project's files; do only that. Your last message is all it will see: the answer \
first, then how you know it (file and line, or where it stands), and what you are not sure of. \
Under 4000 characters.";

#[derive(Deserialize)]
struct Question {
    who: String,
    question: String,
    #[serde(default)]
    context: String,
}

/// By chat: at work on a question, and how many wait in a row before it.
pub(super) type Asked = HashMap<String, usize>;

/// Takes a chat off a list however its work ends.
struct Until<'a>(&'a Runtime, String);

impl Drop for Until<'_> {
    fn drop(&mut self) {
        lock(&self.0.asking).remove(&self.1);
    }
}

fn briefing(question: &Question, record: &str) -> String {
    let mut told = format!("{ANSWER} {LOOK}");
    if !record.is_empty() {
        told += &format!("\n\nWhat happened so far, for you to know:\n\n{record}");
    }
    if !question.context.trim().is_empty() {
        told += &format!("\n\nWhat the one who asks gives you to know:\n\n{}", question.context);
    }
    format!("{told}\n\nThe question:\n\n{}", question.question)
}

impl Runtime {
    /// Whom this helper may ask: the others of its team, and the one who leads.
    pub(super) fn colleagues(&self, helper: &Chat) -> Result<Vec<String>, String> {
        let Some(lead) = &helper.parent else { return Ok(vec![]) };
        // in a discussion each answers on its own
        if lock(&self.talks).contains_key(lead) {
            return Ok(vec![]);
        }
        let lead = lock(&self.store).chat(lead)?;
        if lead.team.is_empty() {
            return Ok(vec![]);
        }
        let mut all = lead.team;
        if !all.contains(&lead.agent) {
            all.push(lead.agent);
        }
        all.retain(|id| *id != helper.agent && self.agent_for(id, &helper.project).is_ok());
        Ok(all)
    }

    pub(super) fn ask_tool(&self, helper: &Chat) -> Result<Value, String> {
        let config = self.config();
        let colleagues = self.colleagues(helper)?;
        let list: String = colleagues
            .iter()
            .filter_map(|id| config.agent(id))
            .map(|a| format!("\n- `{}` ({}): {}", a.id, a.name, a.about))
            .collect();
        Ok(json!({
            "name": "ask",
            "description": format!(
                "Ask a colleague of your team, and get their answer back. For what they know and \
        you do not: what they found or decided, or their judgement in their own field. Not for what stands \
        in a file you can read, and not to have your work done or confirmed. One question at a time; it \
        costs about 10k tokens.\nYour colleagues:{list}"),
            "inputSchema": { "type": "object", "required": ["who", "question"], "properties": {
                "who": { "type": "string", "enum": colleagues },
                "question": { "type": "string" },
                "context": { "type": "string", "description": "What they must know to answer: what \
        you work on, what you found, with file names and numbers. They see nothing of your conversation." }
            } },
        }))
    }

    pub(super) async fn ask(
        self: &Arc<Self>,
        helper: &str,
        args: &Value,
    ) -> Result<String, String> {
        let question: Question = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        if question.question.trim().is_empty() {
            return Err("ask something".into());
        }
        let asker = lock(&self.store).chat(helper)?;
        if !self.colleagues(&asker)?.contains(&question.who) {
            return Err(format!("`{}` is not one you can ask", question.who));
        }
        let lead = asker.parent.clone().ok_or("only a helper asks")?;
        let own = self.turn(helper).ok_or("the user stopped this")?;
        let turn = self.turn(&lead).ok_or("the user stopped this")?;
        let depth = lock(&self.asked).get(helper).copied().unwrap_or(0);
        if depth >= DEPTH {
            return Err("you are being asked yourself: answer from what you know".into());
        }
        if !lock(&self.asking).insert(helper.into()) {
            return Err("one question at a time: wait for the answer to the other".into());
        }
        let _asking = Until(self, helper.into());
        let (lead, items) = {
            let store = lock(&self.store);
            (store.chat(&lead)?, store.items(&lead)?)
        };
        let used = items.iter().rev().take_while(|i| i.kind != ItemKind::User);
        let used = used.filter(|i| i.kind == ItemKind::Member).count();
        let most = self.config().limits.parts_a_message;
        if used >= most {
            return Err(format!("all {most} parts of this message are used; go on yourself"));
        }
        let (follow_up, record) = self.where_they_are(&lead, helper, &question.who)?;
        let config = self.config();
        let name = config.agent(&asker.agent).map_or(asker.agent.clone(), |a| a.name.clone());
        let begun = self.start(
            &lead,
            Job {
                agent: question.who.clone(),
                shown: question.question.clone(),
                told: briefing(&question, &record),
                changes: false,
                follow_up,
                note: format!("asked by {name}"),
                copy: None,
                pictures: vec![],
                // the one who asks does nothing until there is an answer: it lends its place
                lent: true,
            },
        )?;
        let child = begun.chat().to_owned();
        lock(&self.asked).insert(child.clone(), depth + 1);
        let done = self.while_wanted(helper, own, &child, self.finish(turn, begun)).await;
        lock(&self.asked).remove(&child);
        let how = if done.status == ToolStatus::Done { "" } else { " (it did not come to an end)" };
        Ok(format!("{} answers{how}:\n{}", done.name, done.answer))
    }

    /// The asker may be stopped, or give up: then nobody wants the answer any more.
    async fn while_wanted(
        &self,
        asker: &str,
        turn: u64,
        asked: &str,
        work: impl Future<Output = Outcome>,
    ) -> Outcome {
        tokio::pin!(work);
        loop {
            tokio::select! {
                done = &mut work => return done,
                () = tokio::time::sleep(Duration::from_millis(500)) => {
                    if self.turn(asker) != Some(turn) {
                        self.stop(asked);
                    }
                }
            }
        }
    }

    /// The colleague's own conversation when it is at rest. One at work is not disturbed: another
    /// of the same kind answers, and is told what the first did so far.
    fn where_they_are(
        &self,
        lead: &Chat,
        asker: &str,
        who: &str,
    ) -> Result<(Option<usize>, String), String> {
        let store = lock(&self.store);
        let members = store.members(&lead.id)?;
        for (n, id) in members.iter().enumerate().rev() {
            if id == asker || store.chat(id)?.agent != who {
                continue;
            }
            // one that worked in a copy knows its files as they were there
            let busy = lock(&self.engaged).contains(id) || lock(&self.copies).contains_key(id);
            return Ok(if busy {
                (None, handover::record(&store.items(id)?))
            } else {
                (Some(n + 1), String::new())
            });
        }
        let leads = who == lead.agent;
        Ok((None, if leads { handover::record(&store.items(&lead.id)?) } else { String::new() }))
    }
}
