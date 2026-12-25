//! A discussion: several agents answer the same question on their own, then read each other's
//! answers and argue, and the chat's agent writes the conclusion. Slave leads it, not an agent, so
//! nobody has seen another's answer before giving their own.
//!
//! Or the user has another of their chats asked, whose agent knows what was said there, and this
//! chat's own goes on with the answer.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::team::{Job, Outcome, report};
use super::{Ask, Event, Runtime, lock, now, pictures, title};
use crate::handover;
use crate::store::Chat;
use crate::types::{ChatFile, Item, ItemKind, Member, Spent, ToolStatus};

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

const ASKED: &str = "The user asks you this from another chat of theirs, where another assistant \
works on something else. They ask you because of what was said and done in this conversation, which \
that one does not know. Answer from that; look a thing up where you are not sure, but change \
nothing. Your last message is passed on to that chat: the answer first, then how you know it (file \
and line, or when it was decided here), and what you do not know. Under 4000 characters, in the \
user's language.";

const GO_ON: &str = "The record above ends with what the user had asked in another chat of theirs, \
whose assistant knows things from there that you do not, and its answer. Answer the user's question \
with it, for your work here. Do not repeat what it said; say where you see it differently and why. \
That it said so does not make it true: check what matters. Change nothing. Short, in the user's \
language.";

/// What the other chat is given of the last answer in this one: a question often means that.
const LAST: usize = 3_000;

/// Far from the turns of a chat, which count from 1.
static NEXT: AtomicU64 = AtomicU64::new(1 << 40);

impl Runtime {
    pub async fn discuss_all(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        pictures: &[String],
        files: &[i64],
    ) -> Result<(), String> {
        let (files, about) = self.with_files(id, text, files, true).await?;
        self.discuss_what(id, text, &about, pictures, files)
    }

    /// Asks another chat of the user's: its own agent answers there, with all it knows from that
    /// conversation, and this chat's goes on with the answer.
    pub async fn ask_chat(
        self: &Arc<Self>,
        id: &str,
        other: &str,
        text: &str,
        pictures: &[String],
        files: &[i64],
    ) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("write what to ask".into());
        }
        // before Conduit is given the files
        self.may_ask(id, other, pictures)?;
        let (files, about) = self.with_files(id, text, files, true).await?;
        let (chat, there) = self.may_ask(id, other, pictures)?;
        let talk = self.take_place(id)?;
        let begun = self.begin_asking(talk, chat, there, text, &about, pictures, files);
        if begun.is_err() {
            self.end_talk(id);
        }
        begun
    }

    /// Both chats, if the one may ask the other.
    fn may_ask(&self, id: &str, other: &str, pictures: &[String]) -> Result<(Chat, Chat), String> {
        pictures::check(pictures)?;
        let (chat, there) = {
            let store = lock(&self.store);
            (store.chat(id)?, store.chat(other)?)
        };
        if id == other {
            return Err("that is this chat".into());
        }
        if chat.parent.is_some() || there.parent.is_some() {
            return Err("only your own chats ask each other, not a helper's".into());
        }
        if there.title.is_empty() {
            return Err("nothing was said in that chat yet".into());
        }
        for chat in [&chat, &there] {
            self.config().project(&chat.project)?;
            self.agent_for(&chat.agent, &chat.project)?;
        }
        // what is said in either stays in the other for good, and its agent may be changed
        if self.offline(&chat.project)? != self.offline(&there.project)? {
            return Err(
                "one of the two is in an offline folder: nothing may pass between them".into()
            );
        }
        let agent = self.agent_for(&there.agent, &there.project)?;
        if !self.sees(&agent) && !pictures.is_empty() {
            return Err(format!("{} cannot see pictures", agent.name));
        }
        if self.busy(&lock(&self.live), other) {
            return Err(format!("“{}” is still working; ask when it is done", there.title));
        }
        Ok((chat, there))
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_asking(
        self: &Arc<Self>,
        talk: u64,
        chat: Chat,
        there: Chat,
        text: &str,
        about: &str,
        pictures: &[String],
        files: Vec<ChatFile>,
    ) -> Result<(), String> {
        let (before, theirs) = {
            let store = lock(&self.store);
            (store.items(&chat.id)?, store.items(&there.id)?)
        };
        let last = before.iter().rfind(|i| i.kind == ItemKind::Text).map(|i| i.text.trim());
        let last: String = last.unwrap_or_default().chars().take(LAST).collect();
        let last = if last.is_empty() {
            last
        } else {
            format!("\n\nThe last answer in that chat, in case the question means it:\n\n{last}")
        };
        let told = format!("{ASKED}{last}\n\nThe question:\n\n{about}{text}");
        self.show_question(&chat.id, text, pictures, files)?;
        let name =
            self.config().agent(&there.agent).map_or(there.agent.clone(), |a| a.name.clone());
        let card = Item::member(Member {
            chat: there.id.clone(),
            turn: theirs.iter().filter(|i| i.kind == ItemKind::User).count() + 1,
            agent: name,
            task: text.into(),
            note: format!("in “{}”", there.title),
            given: told.clone(),
            elsewhere: true,
            changes: false,
            status: ToolStatus::Running,
            spent: Spent::default(),
            change: None,
        });
        // shown before the other begins: its steps are looked for from here on
        self.show(&chat.id, card.clone());
        let (runtime, text, pictures) = (self.clone(), text.to_owned(), pictures.to_vec());
        tokio::spawn(async move {
            let done = runtime.hear_from(talk, &chat, &there, card, &text, &told, &pictures).await;
            runtime.conclude(talk, &chat.id, GO_ON, done);
        });
        Ok(())
    }

    /// The other chat's answer, put into its card here. False if there was none.
    #[allow(clippy::too_many_arguments)]
    async fn hear_from(
        self: &Arc<Self>,
        talk: u64,
        chat: &Chat,
        there: &Chat,
        mut card: Item,
        text: &str,
        told: &str,
        pictures: &[String],
    ) -> bool {
        let ask = Ask {
            shown: Some(text),
            told,
            pictures,
            files: &[],
            look: true,
            talk: None,
            again: None,
        };
        let (status, answer) = match self.begin(&there.id, &ask) {
            Err(e) => (ToolStatus::Failed, e),
            Ok(()) => {
                let here = if chat.title.is_empty() { text } else { &chat.title };
                let from: String = here.chars().take(60).collect();
                let note = format!("Asked from “{from}”");
                self.show(
                    &there.id,
                    Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Note, note),
                );
                let turn = self.turn(&there.id);
                let mut stopped = false;
                while turn.is_some() && self.turn(&there.id) == turn {
                    if !stopped && self.turn(&chat.id) != Some(talk) {
                        self.stop(&there.id);
                        stopped = true;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                let items = lock(&self.store).items(&there.id).unwrap_or_default();
                let nth = card.member.as_ref().map_or(1, |m| m.turn);
                report(asked(&items, nth))
            }
        };
        let spent = lock(&self.store).chat(&there.id).map_or(there.spent, |c| c.spent);
        if let Some(member) = &mut card.member {
            member.status = status;
            member.spent = spent - there.spent;
        }
        card.text = answer;
        // deleted in the meantime
        if lock(&self.store).chat(&chat.id).is_ok() {
            self.show(&chat.id, card);
        }
        status == ToolStatus::Done
    }

    /// The chat is taken: nothing else begins in it until this is over.
    fn take_place(&self, id: &str) -> Result<u64, String> {
        let talk = NEXT.fetch_add(1, Ordering::Relaxed);
        let live = lock(&self.live);
        if self.busy(&live, id) {
            return Err("the agent is still working".into());
        }
        lock(&self.talks).insert(id.into(), talk);
        Ok(talk)
    }

    /// The user's question, in the chat it was written in.
    fn show_question(
        &self,
        id: &str,
        text: &str,
        pictures: &[String],
        files: Vec<ChatFile>,
    ) -> Result<(), String> {
        let mut item = Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::User, text);
        item.pictures = self.keep_pictures(id, pictures)?;
        lock(&self.store).touch(id, &title(text, &files), now())?;
        item.files = files;
        self.show(id, item);
        self.tell(id, Event::Running { running: true });
        Ok(())
    }

    /// The chat's own agent has the last word, if anybody answered.
    fn conclude(self: &Arc<Self>, talk: u64, id: &str, told: &str, answered: bool) {
        if self.turn(id) != Some(talk) {
            return;
        }
        let failed = if answered {
            let ask = Ask {
                shown: None,
                told,
                pictures: &[],
                files: &[],
                look: true,
                talk: Some(talk),
                again: None,
            };
            self.begin(id, &ask)
        } else {
            Err("nobody gave an answer; the reasons are above".into())
        };
        if let Err(e) = failed
            && self.end_talk(id)
        {
            self.show(id, Item::text(uuid::Uuid::new_v4().to_string(), ItemKind::Error, e));
            self.tell(id, Event::Running { running: false });
        }
    }

    fn discuss_what(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        about: &str,
        pictures: &[String],
        files: Vec<ChatFile>,
    ) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("write what to ask".into());
        }
        pictures::check(pictures)?;
        let chat = lock(&self.store).chat(id)?;
        self.config().project(&chat.project)?;
        if chat.parent.is_some() {
            return Err("write to the one it helps".into());
        }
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
        let talk = self.take_place(id)?;
        let begun = self.begin_talk(talk, chat, agents, text, about, pictures, files);
        if begun.is_err() {
            self.end_talk(id);
        }
        begun
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_talk(
        self: &Arc<Self>,
        talk: u64,
        chat: Chat,
        agents: Vec<String>,
        text: &str,
        about: &str,
        pictures: &[String],
        files: Vec<ChatFile>,
    ) -> Result<(), String> {
        let id = &chat.id.clone();
        let before = lock(&self.store).items(id)?;
        self.show_question(id, text, pictures, files)?;
        let question =
            format!("{ALONE}\n\n{}", handover::message(&before, &format!("{about}{text}")));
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
                lent: false,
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
                        lent: false,
                    }
                })
                .collect();
            self.together(talk, &chat, second).await;
        }
        self.conclude(talk, &chat.id, CONCLUDE, !answers.is_empty());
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

/// All that came of the nth question in a chat, from 1.
fn asked(items: &[Item], nth: usize) -> &[Item] {
    let mut questions =
        items.iter().enumerate().filter(|(_, i)| i.kind == ItemKind::User).map(|(at, _)| at);
    let Some(from) = questions.nth(nth.saturating_sub(1)) else { return &[] };
    &items[from..questions.next().unwrap_or(items.len())]
}
