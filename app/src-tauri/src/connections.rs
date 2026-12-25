//! Services outside that agents may use by way of Slave: a broker, a shop, a server of the user's.
//! The user says what can be asked of each and how far it may go. An agent sees neither the key
//! nor the address; what it gives is checked here, by a program, whatever it was talked into.

use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    /// What every address of it begins with.
    pub url: String,
    /// The header its key goes in; the key itself is in a file of its own.
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub mode: Mode,
    /// The most that may be sent in one day, in either way of sending.
    #[serde(default = "per_day")]
    pub per_day: u32,
    pub actions: Vec<Action>,
}

fn per_day() -> u32 {
    10
}

/// What becomes of something an agent wants to send.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Refused.
    Read,
    /// Checked and written down as if, and not sent.
    #[default]
    Practice,
    /// Sent, each one after the user's yes.
    Real,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub method: String,
    /// After the connection's address; `{name}` is a value's place.
    pub path: String,
    #[serde(default)]
    pub values: Vec<Named>,
    /// It does something there, and is not only a look.
    pub changes: bool,
}

/// A value the agent gives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Named {
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub kind: Kind,
    #[serde(default)]
    pub required: bool,
    /// Numbers only.
    #[serde(default)]
    pub least: Option<f64>,
    #[serde(default)]
    pub most: Option<f64>,
    /// Numbers only: of all that is sent on one day together.
    #[serde(default)]
    pub day: Option<f64>,
    /// When not empty, one of these.
    #[serde(default)]
    pub one_of: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Number,
}

const MOST: usize = 20;
const MOST_ACTIONS: usize = 30;
/// Agents take tool names of 64 characters, with the server's name in them.
const LONGEST_TOOL: usize = 50;
/// Of one text an agent gives.
const LONG: usize = 4_000;

/// Letters and digits, as the agents' tools are named.
fn slug(name: &str) -> String {
    let plain = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' });
    plain.collect::<String>().to_ascii_lowercase()
}

/// A request that is ready to go.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub method: Method,
    pub url: Url,
    pub body: Option<Value>,
}

impl Connection {
    /// Under which name an agent has this action.
    pub fn tool(&self, action: &Action) -> String {
        format!("{}_{}", slug(&self.name), slug(&action.name))
    }

    /// This address, which a path given by the user leads to: always below the connection's own.
    pub fn address(&self, path: &str) -> Result<Url, String> {
        let base = self.url.trim_end_matches('/');
        let url = Url::parse(&format!("{base}/{}", path.trim_start_matches('/')));
        let (url, base) =
            (url.map_err(|e| e.to_string())?, Url::parse(base).map_err(|e| e.to_string())?);
        let below = base.path().trim_end_matches('/');
        let inside = url.path() == below || url.path().starts_with(&format!("{below}/"));
        if url.origin() != base.origin() || !inside {
            return Err("this path leads away from the connection's address".into());
        }
        Ok(url)
    }
}

impl Action {
    /// As the agents' tools describe what they take.
    pub fn takes(&self) -> Value {
        let mut properties = Map::new();
        for value in &self.values {
            let mut about = value.about.clone();
            for (what, limit) in
                [("at least", value.least), ("at most", value.most), ("a day at most", value.day)]
            {
                if let Some(limit) = limit {
                    about = format!("{about} ({what} {limit})").trim().into();
                }
            }
            let kind = if value.kind == Kind::Number { "number" } else { "string" };
            let mut one = json!({ "type": kind, "description": about });
            if !value.one_of.is_empty() {
                one["enum"] = json!(value.one_of);
            }
            properties.insert(value.name.clone(), one);
        }
        let required: Vec<_> = self.values.iter().filter(|v| v.required).map(|v| &v.name).collect();
        json!({ "type": "object", "properties": properties, "required": required,
            "additionalProperties": false })
    }

    /// What the agent gave, checked against what the user allowed. Nothing passes that they did
    /// not name.
    pub fn check(&self, given: &Value) -> Result<Map<String, Value>, String> {
        let empty = Map::new();
        let given = given.as_object().unwrap_or(&empty);
        if let Some(other) = given.keys().find(|key| self.values.iter().all(|v| v.name != **key)) {
            return Err(format!("`{other}` is not a value of this"));
        }
        let mut done = Map::new();
        for value in &self.values {
            let name = &value.name;
            let one = match given.get(name) {
                None | Some(Value::Null) if value.required => {
                    return Err(format!("`{name}` is missing"));
                }
                None | Some(Value::Null) => continue,
                Some(one) => one,
            };
            if value.kind == Kind::Number {
                let number = one.as_f64().filter(|n| n.is_finite());
                let number = number.ok_or_else(|| format!("`{name}` is not a number"))?;
                if let Some(least) = value.least.filter(|least| number < *least) {
                    return Err(format!(
                        "`{name}` is {number}; the user allows no less than {least}"
                    ));
                }
                if let Some(most) = value.most.filter(|most| number > *most) {
                    return Err(format!(
                        "`{name}` is {number}; the user allows no more than {most}"
                    ));
                }
            } else {
                let text = one.as_str().ok_or_else(|| format!("`{name}` is not a text"))?;
                if text.chars().count() > LONG {
                    return Err(format!("`{name}` is longer than {LONG} characters"));
                }
                if !value.one_of.is_empty() && !value.one_of.iter().any(|o| o == text) {
                    return Err(format!("`{name}` is one of: {}", value.one_of.join(", ")));
                }
            }
            done.insert(name.clone(), one.clone());
        }
        Ok(done)
    }

    /// `values`: checked.
    pub fn ready(&self, to: &Connection, values: &Map<String, Value>) -> Result<Ready, String> {
        let plain = |value: &Value| value.as_str().map_or_else(|| value.to_string(), Into::into);
        let (mut path, mut left) = (self.path.clone(), vec![]);
        for (name, value) in values {
            let place = format!("{{{name}}}");
            if path.contains(&place) {
                let value = plain(value);
                // it is one part of the path, and not the way to another
                if value.is_empty() || value.chars().all(|c| c == '.') {
                    return Err(format!("`{name}` cannot be \"{value}\""));
                }
                path = path.replace(&place, &escaped(&value));
            } else {
                left.push((name, value));
            }
        }
        if path.contains('{') {
            return Err("a value of the path is missing".into());
        }
        let method = Method::from_bytes(self.method.as_bytes()).map_err(|e| e.to_string())?;
        let mut url = to.address(&path)?;
        let asks = matches!(method, Method::GET | Method::DELETE);
        if asks && !left.is_empty() {
            let mut query = url.query_pairs_mut();
            for (name, value) in &left {
                query.append_pair(name, &plain(value));
            }
        }
        let body: Map<_, _> = left.into_iter().map(|(n, v)| (n.clone(), v.clone())).collect();
        Ok(Ready { body: (!asks).then_some(Value::Object(body)), method, url })
    }
}

/// Everything but plain letters and digits, so that it cannot end its part of the path.
fn escaped(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
    text.bytes()
        .map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect()
}

pub fn checked(connections: Vec<Connection>) -> Result<Vec<Connection>, String> {
    if connections.len() > MOST {
        return Err(format!("at most {MOST} connections"));
    }
    let mut done: Vec<Connection> = vec![];
    let mut tools = vec![];
    for mut one in connections {
        for text in [&mut one.name, &mut one.about, &mut one.url, &mut one.header] {
            *text = text.trim().into();
        }
        let name = one.name.clone();
        let wrong = |what: String| Err(format!("\"{name}\": {what}"));
        if slug(&name).trim_matches('_').is_empty() || name.chars().count() > 30 {
            return Err(
                "a connection needs a name of up to 30 characters, with Latin letters in it".into(),
            );
        }
        if done.iter().any(|other| slug(&other.name) == slug(&name)) {
            return wrong("this name is there twice".into());
        }
        let url = Url::parse(&one.url).ok();
        let near = |url: &Url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        let good = url.as_ref().is_some_and(|url| {
            (url.scheme() == "https" || (url.scheme() == "http" && near(url)))
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
        });
        if !good {
            return wrong("its address begins with https:// and holds no key".into());
        }
        if reqwest::header::HeaderName::from_bytes(one.header.as_bytes()).is_err()
            && !one.header.is_empty()
        {
            return wrong(format!("\"{}\" is not the name of a header", one.header));
        }
        if one.actions.len() > MOST_ACTIONS {
            return wrong(format!("at most {MOST_ACTIONS} actions"));
        }
        for action in &mut one.actions {
            tidy(action).map_err(|e| format!("\"{name}\": {e}"))?;
        }
        for action in &one.actions {
            let tool = one.tool(action);
            if tool.len() > LONGEST_TOOL {
                return wrong(format!(
                    "with \"{}\" the names are together longer than {LONGEST_TOOL} characters",
                    action.name
                ));
            }
            if tools.contains(&tool) {
                return wrong(format!("agents could not tell \"{}\" from another", action.name));
            }
            tools.push(tool);
        }
        if one.id.is_empty() {
            one.id = uuid::Uuid::new_v4().to_string();
        } else if uuid::Uuid::parse_str(&one.id).is_err() {
            // it names a file
            return wrong("its id is not one of Slave's".into());
        }
        for action in &one.actions {
            // seen now, and not when an agent first uses it
            let there = action.path.replace(['{', '}'], "");
            one.address(&there).map_err(|e| format!("\"{name}\", {}: {e}", action.name))?;
        }
        done.push(one);
    }
    Ok(done)
}

fn tidy(action: &mut Action) -> Result<(), String> {
    action.name = action.name.trim().into();
    action.about = action.about.trim().into();
    action.path = action.path.trim().into();
    action.method = action.method.trim().to_uppercase();
    let name = action.name.clone();
    if slug(&name).trim_matches('_').is_empty() || name.chars().count() > 30 {
        return Err(
            "an action needs a name of up to 30 characters, with Latin letters in it".into()
        );
    }
    if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&action.method.as_str()) {
        return Err(format!("{name}: GET, POST, PUT, PATCH or DELETE"));
    }
    if action.changes && action.method == "GET" {
        return Err(format!("{name}: GET only looks; what changes something is sent another way"));
    }
    let mut names: Vec<String> = vec![];
    for value in &mut action.values {
        value.name = value.name.trim().into();
        value.about = value.about.trim().into();
        value.one_of =
            value.one_of.iter().map(|o| o.trim().to_owned()).filter(|o| !o.is_empty()).collect();
        let plain = value
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
        if value.name.is_empty() || !plain {
            return Err(format!("{name}: a value's name has letters, digits, - _ and ."));
        }
        if names.contains(&value.name) {
            return Err(format!("{name}: the value {} is there twice", value.name));
        }
        if value.kind == Kind::Text {
            (value.least, value.most, value.day) = (None, None, None);
        } else {
            value.one_of.clear();
        }
        if value.least.zip(value.most).is_some_and(|(least, most)| least > most) {
            return Err(format!("{name}, {}: the least is more than the most", value.name));
        }
        // a sum that a negative number makes smaller would be no limit
        if value.day.is_some() && value.least.is_none_or(|least| least < 0.0) {
            value.least = Some(0.0);
        }
        // the path is not whole without it
        value.required |= action.path.contains(&format!("{{{}}}", value.name));
        names.push(value.name.clone());
    }
    let mut rest = action.path.as_str();
    while let Some((_, after)) = rest.split_once('{') {
        let (place, after) = after.split_once('}').ok_or(format!("{name}: a {{ without its }}"))?;
        if !names.iter().any(|n| n == place) {
            return Err(format!(
                "{name}: the path names {{{place}}}, which is not one of its values"
            ));
        }
        rest = after;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broker() -> Connection {
        serde_json::from_value(json!({
            "name": "My Broker", "url": "https://broker.example/v2", "mode": "real", "actions": [
                { "name": "order", "method": "post", "path": "accounts/{account}/orders", "changes": true,
                  "values": [
                    { "name": "account", "kind": "text" },
                    { "name": "side", "kind": "text", "required": true, "one_of": ["buy", "sell"] },
                    { "name": "amount", "kind": "number", "required": true, "most": 5.0, "day": 8.0 }] },
                { "name": "price", "method": "GET", "path": "/price", "changes": false,
                  "values": [{ "name": "of", "kind": "text" }] }]
        }))
        .unwrap()
    }

    #[test]
    fn only_what_the_user_allowed_passes() {
        let to = checked(vec![broker()]).unwrap().remove(0);
        let order = &to.actions[0];
        let with = |more: Value| {
            let mut given = json!({"account": "a1", "side": "buy", "amount": 5});
            for (key, value) in more.as_object().unwrap() {
                given[key] = value.clone();
            }
            order.check(&given).err().unwrap_or_default()
        };

        assert_eq!(with(json!({})), "");
        assert!(with(json!({"amount": 5.01})).contains("no more than 5"));
        assert!(
            with(json!({"amount": -1})).contains("no less than 0"),
            "or the day's sum is no limit"
        );
        assert!(with(json!({"amount": "5"})).contains("not a number"));
        assert!(with(json!({"side": "short"})).contains("one of: buy, sell"));
        assert!(with(json!({"leverage": 50})).contains("not a value"));
        assert!(with(json!({"account": null})).contains("missing"));
        assert_eq!(to.tool(order), "my_broker_order");
    }

    #[test]
    fn a_request_stays_below_the_connections_address() {
        let to = checked(vec![broker()]).unwrap().remove(0);
        let to_account = |account: &str| {
            let values = json!({"account": account, "side": "buy", "amount": 1});
            to.actions[0].ready(&to, values.as_object().unwrap())
        };

        let ready = to_account("a1").unwrap();
        assert_eq!(ready.url.as_str(), "https://broker.example/v2/accounts/a1/orders");
        assert_eq!(ready.body, Some(json!({"side": "buy", "amount": 1})));
        let tricky = to_account("../../x?y#z").unwrap().url;
        assert_eq!(
            tricky.as_str(),
            "https://broker.example/v2/accounts/..%2F..%2Fx%3Fy%23z/orders"
        );
        assert!(to_account("..").is_err());
        assert!(to.address("../admin").is_err());
        let price = to.actions[1].ready(&to, json!({"of": "a&b=c"}).as_object().unwrap()).unwrap();
        assert_eq!(price.url.as_str(), "https://broker.example/v2/price?of=a%26b%3Dc");
    }

    #[test]
    fn a_connection_that_would_give_away_its_key_or_is_not_whole_is_refused() {
        let with = |change: fn(&mut Connection)| {
            let mut one = broker();
            change(&mut one);
            checked(vec![one]).is_err()
        };

        assert!(with(|c| c.url = "http://broker.example".into()));
        assert!(with(|c| c.url = "https://user:pass@broker.example".into()));
        assert!(with(|c| c.actions[0].path = "x/{nobody}".into()));
        assert!(with(|c| c.actions[1].name = "Order".into()), "two tools of one name");
        assert!(with(|c| c.id = "../../config".into()));
        assert!(!with(|c| c.url = "http://localhost:9000".into()));
    }
}
