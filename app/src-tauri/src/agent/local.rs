//! Slave's own agent (`crate::local`), which already speaks in steps.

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
        // not among the arguments, which every program can read
        write(&Input::Pass { pass: self.0.pass.clone(), model: self.0.served.clone() })
    }

    fn reach(&mut self, port: u16, pass: &str, model: &str) {
        self.0.port = port;
        self.0.pass = pass.into();
        self.0.served = model.into();
    }

    fn send(&mut self, text: &str, pictures: &[Picture]) -> Vec<Step> {
        let url = |p: &Picture| format!("data:{};base64,{}", p.kind, p.data);
        write(&Input::Send { text: text.into(), pictures: pictures.iter().map(url).collect() })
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

    fn conduit(&mut self, id: &str, found: Result<String, String>) -> Vec<Step> {
        write(&Input::Conduit { id: id.into(), found })
    }
}
