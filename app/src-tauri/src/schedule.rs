//! Work an agent begins by itself at a set time.

use serde::{Deserialize, Serialize};

use crate::config::Config;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub agent: String,
    pub project: String,
    pub text: String,
    /// HH:MM, by this machine's clock.
    pub time: String,
    /// 0 is Sunday.
    pub days: Vec<u8>,
    pub on: bool,
    /// The day (YYYY-MM-DD) it last ran, or was too late for when it was made.
    #[serde(default)]
    pub last: String,
    /// Why it did not begin that day.
    #[serde(default)]
    pub error: String,
}

/// This machine's clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub day: String,
    pub time: String,
    pub weekday: u8,
}

const MOST: usize = 50;

impl Plan {
    /// Once a day, and late when Slave was closed or the machine asleep; not on a later day.
    pub fn due(&self, now: &Now) -> bool {
        self.on && self.days.contains(&now.weekday) && self.time <= now.time && self.last != now.day
    }
}

fn is_time(time: &str) -> bool {
    let Some((hour, minute)) = time.split_once(':') else { return false };
    let below =
        |text: &str, most: u8| text.len() == 2 && text.parse::<u8>().is_ok_and(|n| n < most);
    below(hour, 24) && below(minute, 60)
}

pub fn checked(
    plans: Vec<Plan>,
    old: &[Plan],
    config: &Config,
    now: &Now,
) -> Result<Vec<Plan>, String> {
    if plans.len() > MOST {
        return Err(format!("at most {MOST} plans"));
    }
    let mut done = vec![];
    for mut plan in plans {
        plan.name = plan.name.trim().into();
        plan.text = plan.text.trim().into();
        if plan.name.is_empty() || plan.text.is_empty() {
            return Err("a plan needs a name and what to do".into());
        }
        let wrong = |what: &str| format!("\"{}\": {what}", plan.name);
        if !is_time(&plan.time) {
            return Err(wrong("the time is not like 09:00"));
        }
        if plan.days.is_empty() || plan.days.iter().any(|d| *d > 6) {
            return Err(wrong("pick at least one day"));
        }
        if config.agent(&plan.agent).is_none() {
            return Err(wrong("its agent is not in the list"));
        }
        plan.project = config.project(&plan.project).map_err(|e| wrong(&e))?.display().to_string();
        let before = old.iter().find(|p| !plan.id.is_empty() && p.id == plan.id);
        let same =
            before.is_some_and(|p| p.time == plan.time && p.days == plan.days && p.on == plan.on);
        (plan.last, plan.error) = match before {
            Some(p) => (p.last.clone(), p.error.clone()),
            None => Default::default(),
        };
        // made in the afternoon for the morning: it starts tomorrow
        if !same {
            plan.last = String::new();
            if plan.due(now) || (!plan.on && plan.time <= now.time) {
                plan.last.clone_from(&now.day);
            }
        }
        if before.is_none() {
            plan.id = uuid::Uuid::new_v4().to_string();
        }
        done.push(plan);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_runs_once_a_day_and_not_for_a_time_already_past_when_made() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config { blocked: vec![], ..Config::default() };
        let at =
            |day: &str, time: &str, weekday| Now { day: day.into(), time: time.into(), weekday };
        let plan = Plan {
            id: String::new(),
            name: "n".into(),
            agent: "claude".into(),
            project: dir.path().display().to_string(),
            text: "t".into(),
            time: "09:00".into(),
            days: vec![4, 5],
            on: true,
            last: String::new(),
            error: String::new(),
        };
        let thursday = at("2026-12-24", "15:00", 4);
        let made = checked(vec![plan.clone()], &[], &config, &thursday).unwrap().remove(0);

        assert!(!made.due(&thursday), "09:00 is over");
        assert!(!made.due(&at("2026-12-25", "08:59", 5)));
        assert!(made.due(&at("2026-12-25", "11:30", 5)), "late is better than not");
        assert!(!made.due(&at("2026-12-26", "09:00", 6)), "not a day of it");
        let ran = Plan { last: "2026-12-25".into(), ..made.clone() };
        assert!(!ran.due(&at("2026-12-25", "23:00", 5)));

        // only its words change: it does not run a second time
        let edited = Plan { text: "other".into(), last: String::new(), ..ran.clone() };
        let kept = checked(vec![edited], &[ran], &config, &at("2026-12-25", "12:00", 5)).unwrap();
        assert_eq!(kept[0].last, "2026-12-25");
        let wrong = Plan { time: "9:00".into(), ..plan };
        assert!(checked(vec![wrong], &[], &config, &thursday).is_err());
    }
}
