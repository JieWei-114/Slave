//! Slave's own agent for a model on this machine (`crate::local`), which already speaks in steps.

use serde_json::Value;

use super::{Adapter, Picture};
use crate::local::{self, Input, Options};
use crate::types::Step;

pub struct Local(pub Options);

fn write(input: &Input) -> Vec<Step> {
    serde_json::to_value(input).map(Step::Write).into_iter().collect()
}

impl Adapter for Local {
    fn args(&self, _resume: Option<&str>) -> Vec<String> {
        let options = serde_json::to_string(&self.0).unwrap_or_default();
        vec![local::FLAG.into(), options]
    }

    fn start(&mut self) -> Vec<Step> {
        vec![]
    }

    fn send(&mut self, text: &str, _pictures: &[Picture]) -> Vec<Step> {
        write(&Input::Send(text.into()))
    }

    fn receive(&mut self, line: &Value) -> Vec<Step> {
        serde_json::from_value(line.clone()).into_iter().collect()
    }

    fn decide(&mut self, approval: &str, allow: bool) -> Vec<Step> {
        write(&Input::Decide { approval: approval.into(), allow })
    }

    fn interrupt(&mut self) -> Vec<Step> {
        write(&Input::Interrupt)
    }
}
