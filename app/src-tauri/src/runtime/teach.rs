//! How an agent gets better at its role: a change to it is proposed, by the user or by the agent,
//! then both the old and the new one do the same exercises, side by side. It is taken over only
//! when it did better, and can be taken back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use super::exam::{Exam, Mark};
use super::{Event, Runtime, lock, now};
use crate::config::{Config, MOST_ROLE};

/// A proposed change to an agent's role.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lesson {
    pub id: String,
    pub agent: String,
    /// Who proposed it: the agent's id, or none for the user.
    pub by: Option<String>,
    pub at: i64,
    pub why: String,
    /// The whole role, before and after.
    pub before: String,
    pub after: String,
    pub state: Stage,
    /// Side by side: each exercise in each round.
    #[serde(default)]
    pub tries: Vec<Try>,
    /// The tests went on to their end.
    #[serde(default)]
    pub whole: bool,
    /// Why the tests ended early.
    #[serde(default)]
    pub problem: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Open,
    Taken,
    /// Was taken, and then taken back.
    Back,
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Try {
    pub exercise: String,
    pub before: Mark,
    pub after: Mark,
}

/// The exercises say that the new one is better: more of them passed, and none of them less often.
pub fn better(tries: &[Try]) -> Result<(), String> {
    type Of = fn(&Try) -> Mark;
    // when the old one broke off, there is nothing to compare with; the new one has to manage
    let whole: Vec<_> = tries.iter().filter(|t| t.before != Mark::Error).collect();
    if whole.is_empty() {
        return Err("it was not tested yet".into());
    }
    let passed = |of: &str, mark: Of| {
        whole
            .iter()
            .filter(|t| (of.is_empty() || t.exercise == of) && mark(t) == Mark::Passed)
            .count()
    };
    let (before, after): (Of, Of) = (|t| t.before, |t| t.after);
    let (old, new) = (passed("", before), passed("", after));
    if new <= old {
        return Err(format!("it did not do better: {new} of {} passed, before {old}", whole.len()));
    }
    let worse = whole.iter().find(|t| passed(&t.exercise, after) < passed(&t.exercise, before));
    match worse {
        Some(_) => Err("it did better on the whole, and worse at one of the tests".into()),
        None => Ok(()),
    }
}

/// Whether it may be taken over.
pub fn verdict(lesson: &Lesson) -> Result<(), String> {
    if !lesson.tries.is_empty() && !lesson.whole {
        return Err("its test did not go on to the end".into());
    }
    better(&lesson.tries)
}

const MOST: usize = 200;
const MOST_ROUNDS: usize = 10;

impl Runtime {
    pub fn lessons(&self) -> Result<Vec<Lesson>, String> {
        Ok(lock(&self.store).setting("lessons")?.unwrap_or_default())
    }

    /// The lesson being tested now.
    pub fn testing(&self) -> Option<String> {
        lock(&self.testing).clone()
    }

    /// Reads the lessons, changes them, and keeps them, with nobody in between.
    fn with_lessons<T>(
        &self,
        change: impl FnOnce(&mut Vec<Lesson>) -> Result<T, String>,
    ) -> Result<T, String> {
        let _one = lock(&self.teaching);
        let mut all = self.lessons()?;
        let done = change(&mut all)?;
        lock(&self.store).set_setting("lessons", &all)?;
        self.tell("", Event::Exam);
        Ok(done)
    }

    fn with_lesson<T>(
        &self,
        id: &str,
        change: impl FnOnce(&mut Lesson) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_lessons(|all| {
            change(all.iter_mut().find(|l| l.id == id).ok_or("this lesson is not there any more")?)
        })
    }

    /// `after`: the whole role as it would be.
    pub fn propose(
        &self,
        agent: &str,
        by: Option<&str>,
        after: &str,
        why: &str,
    ) -> Result<(), String> {
        let before =
            self.config().agent(agent).ok_or("this agent is not in the list")?.role.clone();
        let after = after.trim();
        if after == before {
            return Err("this is its role already".into());
        }
        if after.chars().count() > MOST_ROLE {
            return Err(format!("a role of more than {MOST_ROLE} characters"));
        }
        self.with_lessons(|all| {
            let open = |l: &&Lesson| l.state == Stage::Open && l.agent == agent;
            if all.iter().filter(open).any(|l| l.after == after) {
                return Err("this was proposed already, and waits for the user".into());
            }
            if by.is_some() && all.iter().filter(open).count() >= 10 {
                return Err("10 lessons wait for the user already".into());
            }
            // the oldest that are over make room
            while all.len() >= MOST {
                let over = all.iter().position(|l| l.state != Stage::Open);
                all.remove(over.ok_or("too many lessons wait; decide about some first")?);
            }
            all.push(Lesson {
                id: uuid::Uuid::new_v4().to_string(),
                agent: agent.into(),
                by: by.map(Into::into),
                at: now(),
                why: why.trim().into(),
                before,
                after: after.into(),
                state: Stage::Open,
                tries: vec![],
                whole: false,
                problem: String::new(),
            });
            Ok(())
        })
    }

    /// One rule an agent learned, added to its role.
    pub(super) fn propose_lesson(
        &self,
        agent: &str,
        lesson: &str,
        why: &str,
    ) -> Result<(), String> {
        const LEARNED: &str = "What you learned:";
        let lesson = lesson.split_whitespace().collect::<Vec<_>>().join(" ");
        if lesson.is_empty() || why.trim().is_empty() {
            return Err("give the rule, and what happened".into());
        }
        let config = self.config();
        let role = &config.agent(agent).ok_or("this agent is not in the list")?.role;
        let after = if role.contains(LEARNED) {
            format!("{role}\n- {lesson}")
        } else {
            format!("{role}\n\n{LEARNED}\n- {lesson}")
        };
        self.propose(agent, Some(agent), &after, why)
    }

    /// Another wording: what was tested before says nothing about it.
    pub fn edit_lesson(&self, id: &str, after: &str) -> Result<(), String> {
        if self.testing().as_deref() == Some(id) {
            return Err("it is being tested now".into());
        }
        if after.chars().count() > MOST_ROLE {
            return Err(format!("a role of more than {MOST_ROLE} characters"));
        }
        self.with_lesson(id, |lesson| {
            if lesson.state != Stage::Open {
                return Err("this is over already".into());
            }
            if lesson.after != after.trim() {
                lesson.after = after.trim().into();
                lesson.tries.clear();
                lesson.whole = false;
            }
            Ok(())
        })
    }

    pub fn drop_lesson(&self, id: &str) -> Result<(), String> {
        if self.testing().as_deref() == Some(id) {
            return Err("it is being tested now; stop that first".into());
        }
        self.with_lesson(id, |lesson| {
            if lesson.state != Stage::Open {
                return Err("this is over already".into());
            }
            lesson.state = Stage::Dropped;
            Ok(())
        })
    }

    /// Both roles do each of these exercises so many times.
    pub async fn test_lesson(
        self: &Arc<Self>,
        id: &str,
        exercises: &[String],
        rounds: usize,
    ) -> Result<(), String> {
        let lesson = self.lessons()?.into_iter().find(|l| l.id == id && l.state == Stage::Open);
        let lesson = lesson.ok_or("this lesson is not open any more")?;
        let there = self.agents().await;
        let agent = there.into_iter().find(|(a, there)| a.id == lesson.agent && *there);
        let (agent, _) = agent.ok_or("its agent is not installed")?;
        if agent.role != lesson.before {
            return Err("the agent's role was changed since; propose this anew".into());
        }
        let mut chosen = self.exercises()?;
        chosen.retain(|e| exercises.contains(&e.id));
        if chosen.is_empty() || !(1..=MOST_ROUNDS).contains(&rounds) {
            return Err(format!("pick at least one test, and 1 to {MOST_ROUNDS} rounds"));
        }
        let exam = Arc::new(Exam {
            stop: AtomicBool::new(false),
            done: AtomicUsize::new(0),
            total: chosen.len() * rounds,
        });
        {
            let mut current = lock(&self.exam);
            if current.is_some() {
                return Err("the agents are still at their tests".into());
            }
            *current = Some(exam.clone());
            *lock(&self.testing) = Some(id.into());
        }
        let begun = self.with_lesson(id, |lesson| {
            lesson.tries.clear();
            lesson.whole = false;
            lesson.problem.clear();
            Ok(())
        });
        let runtime = self.clone();
        tokio::spawn(async move {
            let id = &lesson.id;
            let mut problem = begun.err().unwrap_or_default();
            'all: for _ in 0..rounds {
                for exercise in &chosen {
                    if !problem.is_empty() || exam.stop.load(Ordering::Relaxed) {
                        break 'all;
                    }
                    // at the same time, so that neither has the quieter machine or the better hour
                    let sit =
                        |role| runtime.sit(&exam, exercise, &agent.id, agent.kind, Some(role));
                    let (before, after) = tokio::join!(sit(&lesson.before), sit(&lesson.after));
                    if exam.stop.load(Ordering::Relaxed) {
                        break 'all;
                    }
                    if before.mark == Mark::Error && after.mark == Mark::Error {
                        problem = after.detail;
                        break 'all;
                    }
                    let one = Try {
                        exercise: exercise.id.clone(),
                        before: before.mark,
                        after: after.mark,
                    };
                    let kept = runtime.with_lesson(id, |lesson| {
                        lesson.tries.push(one);
                        Ok(())
                    });
                    problem = kept.err().unwrap_or_default();
                    exam.done.fetch_add(1, Ordering::Relaxed);
                }
            }
            *lock(&runtime.testing) = None;
            *lock(&runtime.exam) = None;
            let kept = runtime.with_lesson(id, |lesson| {
                lesson.whole = problem.is_empty() && lesson.tries.len() == exam.total;
                lesson.problem = problem;
                Ok(())
            });
            if let Err(e) = kept {
                eprintln!("lesson not kept: {e}");
            }
        });
        Ok(())
    }

    /// Makes it the agent's role, if it was shown to be better.
    pub fn take_lesson(&self, id: &str) -> Result<(), String> {
        if self.testing().as_deref() == Some(id) {
            return Err("it is being tested now".into());
        }
        self.with_lesson(id, |lesson| {
            if lesson.state != Stage::Open {
                return Err("this is over already".into());
            }
            verdict(lesson)?;
            self.set_role(&lesson.agent, &lesson.before, &lesson.after)?;
            lesson.state = Stage::Taken;
            Ok(())
        })?;
        self.log_lesson(id, "taught")
    }

    pub fn take_back_lesson(&self, id: &str) -> Result<(), String> {
        self.with_lesson(id, |lesson| {
            if lesson.state != Stage::Taken {
                return Err("this is not in use".into());
            }
            self.set_role(&lesson.agent, &lesson.after, &lesson.before)?;
            lesson.state = Stage::Back;
            Ok(())
        })?;
        self.log_lesson(id, "took back a lesson of")
    }

    fn set_role(&self, agent: &str, from: &str, to: &str) -> Result<(), String> {
        let mut config = Config::clone(&self.config());
        let one = config.agents.iter_mut().find(|a| a.id == agent);
        let one = one.ok_or("this agent is not in the list any more")?;
        if one.role != from {
            return Err("the agent's role was changed since; edit it under Agents".into());
        }
        one.role = to.into();
        self.set_config(config).map(drop)
    }

    fn log_lesson(&self, id: &str, did: &str) -> Result<(), String> {
        let lesson = self.lessons()?.into_iter().find(|l| l.id == id);
        let agent = lesson.map(|l| l.agent).unwrap_or_default();
        let name = self.config().agent(&agent).map_or(agent, |a| a.name.clone());
        self.log("You", "", "", &format!("{did} {name}"), "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_did_better_and_nowhere_worse_is_taken() {
        use Mark::{Error, Failed, Passed};
        let judge = |tries: &[(&str, Mark, Mark)]| {
            let tries = tries.iter().map(|(exercise, before, after)| Try {
                exercise: (*exercise).into(),
                before: *before,
                after: *after,
            });
            better(&tries.collect::<Vec<_>>()).is_ok()
        };

        assert!(judge(&[("a", Failed, Passed), ("b", Passed, Passed)]));
        assert!(!judge(&[]), "not tested");
        assert!(!judge(&[("a", Passed, Passed)]), "the same is not better");
        assert!(!judge(&[("a", Failed, Passed), ("b", Failed, Passed), ("c", Passed, Failed)]));
        assert!(
            !judge(&[("a", Error, Passed), ("b", Passed, Passed)]),
            "what broke off does not count"
        );
        assert!(
            judge(&[("a", Passed, Failed), ("a", Failed, Passed), ("a", Failed, Passed)]),
            "over all rounds"
        );
    }
}
