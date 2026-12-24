//! A discussion: several agents answer the same question on their own, then read each other's
//! answers and argue, and the chat's agent writes the conclusion. Slave leads it, not an agent, so
//! nobody has seen another's answer before giving their own.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::team::{Job, Outcome};
use super::{Ask, Event, Runtime, lock, now, pictures, title};
use crate::handover;
use crate::store::Chat;
use crate::types::{Item, ItemKind, ToolStatus};

/// Everyone reads everyone, so the cost grows with the square.
const MOST: usize = 4;

const ALONE: &str = "Several assistants answer the user's question below, each on their own; after \
that you will read each other's answers. Look at the project's files where they matter, but change \
nothing. Give your position, the reasons with evidence (file and line, or how to check it), and \
what you are not sure of, in under 4000 characters and in the user's language. Your last message \
is all the others see.";

const ARGUE: &str = "Below is what the others answered. For each: what is wrong or missing in it, \
checked against the files or by reasoning, not by taste. Say plainly where they are right and you \
were not; do not agree to be polite. Change nothing. End with your position now, in a few lines. \
Under 3000 characters, in the user's language.";

const CONCLUDE: &str = "The record above ends with a discussion of the user's last question: each \
assistant's own answer, then what each said about the others'. Write the conclusion for the user, \
in their language and short: what they agree on, where they still differ and whose evidence is \
better, and what you recommend. If a fact decides it, check that fact yourself. That they agree \
does not make it true. Change nothing.";

/// Far from the turns of a chat, which count from 1.
static NEXT: AtomicU64 = AtomicU64::new(1 << 40);

impl Runtime {
    pub fn discuss(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        pictures: &[String],
    ) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("nothing to discuss".into());
        }
        pictures::check(pictures)?;
        let chat = lock(&self.store).chat(id)?;
        self.config().project(&chat.project)?;
        let mut agents = chat.team.clone();
        // with one helper, the chat's own agent is the other side
        if agents.len() < 2 && !agents.contains(&chat.agent) {
            agents.push(chat.agent.clone());
        }
        if agents.len() < 2 {
            return Err("a discussion needs two different agents: pick helpers first".into());
        }
        if agents.len() > MOST {
            return Err(format!("at most {MOST} agents in a discussion"));
        }
        for agent in agents.iter().chain([&chat.agent]) {
            self.agent_for(agent, &chat.project)?;
        }
        let talk = NEXT.fetch_add(1, Ordering::Relaxed);
        {
            let live = lock(&self.live);
            if self.busy(&live, id) {
                return Err("the agent is still working".into());
            }
            lock(&self.talks).insert(id.into(), talk);
        }
        let before = lock(&self.store).items(id)?;
        let mut item = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::User, text);
        item.pictures = self.keep_pictures(id, pictures)?;
        lock(&self.store).touch(id, &title(text), now())?;
        self.show(id, item);
        self.tell(id, Event::Running { running: true });

        let question = format!("{ALONE}\n\n{}", handover::message(&before, text));
        let (runtime, text, pictures) = (self.clone(), text.to_owned(), pictures.to_vec());
        tokio::spawn(
            async move { runtime.talk(talk, chat, agents, &text, &question, &pictures).await },
        );
        Ok(())
    }

    async fn talk(
        self: &Arc<Self>,
        talk: u64,
        chat: Chat,
        agents: Vec<String>,
        text: &str,
        question: &str,
        pictures: &[String],
    ) {
        let first = agents
            .into_iter()
            .map(|agent| Job {
                agent,
                shown: text.into(),
                told: question.into(),
                changes: false,
                follow_up: None,
                note: "answers on its own".into(),
                copy: None,
                pictures: pictures.to_vec(),
            })
            .collect();
        let mut answers = self.together(talk, &chat, first).await;
        answers.retain(|a| a.status == ToolStatus::Done);
        if answers.len() > 1 {
            let second = answers
                .iter()
                .map(|own| {
                    let others: String = answers
                        .iter()
                        .filter(|other| other.number != own.number)
                        .map(|other| format!("\n\n## {}\n{}", other.name, other.answer))
                        .collect();
                    Job {
                        agent: own.agent.clone(),
                        shown: "Reads the others' answers and argues".into(),
                        told: format!("{ARGUE}{others}"),
                        changes: false,
                        follow_up: Some(own.number),
                        note: "replies to the others".into(),
                        copy: None,
                        pictures: vec![],
                    }
                })
                .collect();
            self.together(talk, &chat, second).await;
        }
        if self.turn(&chat.id) != Some(talk) {
            return;
        }
        let failed = if answers.is_empty() {
            Err("nobody gave an answer; the reasons are above".into())
        } else {
            let ask =
                Ask { shown: None, told: CONCLUDE, pictures: &[], look: true, talk: Some(talk) };
            self.begin(&chat.id, &ask)
        };
        if let Err(e) = failed {
            if self.end_talk(&chat.id) {
                self.show(
                    &chat.id,
                    Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Error, e),
                );
                self.tell(&chat.id, Event::Running { running: false });
            }
        }
    }

    async fn together(self: &Arc<Self>, talk: u64, chat: &Chat, jobs: Vec<Job>) -> Vec<Outcome> {
        // all are shown at once, in their order
        let begun: Vec<_> = jobs.into_iter().map(|job| self.start(chat, job)).collect();
        let mut working = vec![];
        for begun in begun.into_iter().flatten() {
            let runtime = self.clone();
            working.push(tokio::spawn(async move { runtime.finish(talk, begun).await }));
        }
        let mut done = vec![];
        for work in working {
            done.extend(work.await);
        }
        done
    }

    /// True if there was one.
    pub(super) fn end_talk(&self, id: &str) -> bool {
        lock(&self.talks).remove(id).is_some()
    }
}
