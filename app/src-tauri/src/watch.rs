//! Pages, feeds and numbers Slave looks at again and again by itself. That costs no tokens: an
//! agent is only called when there is something new, or a number has gone where the user said.

use std::collections::BTreeMap;

use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::teams::Team;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Watch {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub on: bool,
    /// An address, or a path of the connection below.
    pub url: String,
    /// The connection whose address and key are used; empty for none.
    #[serde(default)]
    pub connection: String,
    /// Minutes between two looks.
    pub every: u32,
    pub read: Read,
    pub when: When,
    /// Tell the user.
    pub tell: bool,
    /// Give it to an agent.
    #[serde(default)]
    pub work: Option<Work>,
}

/// What stands there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Read {
    /// RSS, Atom, or a list in JSON.
    List {
        /// Where the list is in the JSON, as `/data/items`.
        #[serde(default)]
        at: String,
    },
    /// One number in JSON.
    Number { at: String },
    /// The text of a page.
    Page,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    /// Something is there that was not before.
    New,
    /// Something new holds one of these.
    Words {
        words: Vec<String>,
    },
    /// The number goes above, or below, this: told once, and again after it was back.
    Above {
        limit: f64,
    },
    Below {
        limit: f64,
    },
    /// The number is this many percent from where it was when this was last told.
    Moves {
        percent: f64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub agent: String,
    /// A saved team, whose lead it is then.
    #[serde(default)]
    pub team: String,
    pub project: String,
    pub text: String,
    /// At least so many minutes between two times: what comes in between waits, and goes together.
    pub gap: u32,
}

/// What Slave itself keeps of a watch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Of what this is: another address begins anew.
    pub of: String,
    /// In milliseconds.
    pub looked: i64,
    /// It was read once: the first time only learns what is there.
    pub learned: bool,
    /// Why the last look failed, and how many did in a row.
    pub error: String,
    pub failed: u32,
    pub last: Option<f64>,
    /// The number `Moves` counts from.
    pub from: Option<f64>,
    /// What is still to be given to the agent.
    pub waiting: Vec<i64>,
    /// When the agent was last given something, why it could not be, and its chat of that day.
    pub worked: i64,
    pub problem: String,
    pub chat: String,
    pub day: String,
}

/// Something that was found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Tells it from the others: seen once, it is not new again.
    #[serde(skip)]
    pub key: String,
    pub title: String,
    pub body: String,
    pub link: String,
    pub number: Option<f64>,
}

const MOST: usize = 50;
/// Of one look.
const MOST_ENTRIES: usize = 300;
const LONG: usize = 2_000;

impl Watch {
    pub fn of(&self) -> String {
        format!("{} {} {}", self.connection, self.url, serde_json::json!(self.read))
    }

    pub fn due(&self, state: Option<&State>, now: i64) -> bool {
        let looked = state.filter(|s| s.of == self.of()).map_or(0, |s| s.looked);
        // half a round early rather than a whole one late
        self.on && now - looked >= i64::from(self.every) * 60_000 - 10_000
    }
}

fn hash(text: &str) -> String {
    Sha256::digest(text).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

/// Words of a page or of a part of it, a line for each block.
pub fn plain(html: &str) -> String {
    use std::sync::LazyLock;

    use regex::Regex;
    static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<!--.*?-->|<(script|style|noscript|svg|head)\b.*?</(script|style|noscript|svg|head)>")
            .expect("a fixed pattern")
    });
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)</?(p|div|li|ul|ol|br|tr|h[1-6]|section|article|header|footer|table)\b[^>]*>",
        )
        .expect("a fixed pattern")
    });
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").expect("a fixed pattern"));
    let text = UNSEEN.replace_all(html, " ");
    let text = BLOCK.replace_all(&text, "\n");
    let text = TAG.replace_all(&text, "");
    let named = [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&#8217;", "’"),
        ("&#8216;", "‘"),
        ("&#8220;", "“"),
        ("&#8221;", "”"),
        ("&#8211;", "–"),
        ("&#8212;", "—"),
        ("&#8230;", "…"),
        ("&amp;", "&"),
    ];
    let text = named.iter().fold(text.into_owned(), |text, (name, sign)| text.replace(name, sign));
    let lines = text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "));
    lines.filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn feed(text: &str) -> Result<Vec<Entry>, String> {
    let mut reader = quick_xml::Reader::from_str(text);
    reader.config_mut().check_end_names = false;
    let (mut found, mut one, mut inside) = (vec![], None::<BTreeMap<&str, String>>, vec![]);
    let field = |name: &str| match name {
        "title" => Some("title"),
        "link" => Some("link"),
        "guid" | "id" => Some("key"),
        "description" | "summary" | "content" | "encoded" => Some("body"),
        _ => None,
    };
    loop {
        let event = reader.read_event().map_err(|e| format!("not a feed: {e}"))?;
        match event {
            Event::Start(tag) | Event::Empty(tag)
                if matches!(tag.local_name().as_ref(), "item" | "entry") =>
            {
                one = Some(BTreeMap::new());
                inside.clear();
            }
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                let name = field(tag.local_name().as_ref());
                if let (Some(one), Some("link")) = (&mut one, name) {
                    let of = |key: &str| {
                        let found = tag.try_get_attribute(key).ok().flatten()?;
                        Some(found.value.replace("&amp;", "&"))
                    };
                    // Atom's: the page itself, not its other forms
                    if of("rel").is_none_or(|rel| rel == "alternate")
                        && let Some(href) = of("href")
                    {
                        one.insert("link", href);
                    }
                }
                if matches!(event, Event::Start(_)) {
                    inside.push(name);
                }
            }
            Event::Text(text) => put(&mut one, &inside, &text),
            Event::CData(text) => put(&mut one, &inside, &text),
            Event::GeneralRef(name) => {
                put(&mut one, &inside, &format!("&{};", &*name));
            }
            Event::End(tag) if matches!(tag.local_name().as_ref(), "item" | "entry") => {
                let Some(mut one) = one.take() else { continue };
                let mut take = |name: &str| one.remove(name).unwrap_or_default().trim().to_owned();
                // escaped once more than the page itself is
                let words = |text: String| plain(&plain(&text));
                let (title, link, body) = (words(take("title")), take("link"), words(take("body")));
                let key = Some(take("key")).filter(|k| !k.is_empty());
                let key = key.or(Some(link.clone()).filter(|l| !l.is_empty()));
                let key = hash(&key.unwrap_or_else(|| format!("{title}\n{body}")));
                found.push(Entry {
                    key,
                    title: cut(&title, 300),
                    body: cut(&body, LONG),
                    link,
                    number: None,
                });
            }
            Event::End(_) => drop(inside.pop()),
            Event::Eof => break,
            _ => {}
        }
        if found.len() >= MOST_ENTRIES {
            break;
        }
    }
    Ok(found)
}

fn put(one: &mut Option<BTreeMap<&str, String>>, inside: &[Option<&'static str>], text: &str) {
    if let (Some(one), Some(Some(name))) = (one, inside.last()) {
        one.entry(name).or_default().push_str(text);
    }
}

fn json_list(list: &[Value]) -> Vec<Entry> {
    let first = |one: &Value, names: &[&str]| {
        names.iter().find_map(|name| match &one[*name] {
            Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
    };
    let entry = |one: &Value| {
        let whole = one.as_str().map_or_else(|| one.to_string(), Into::into);
        let title = first(one, &["title", "headline", "name", "subject", "text", "message", "id"]);
        let link = first(one, &["url", "link", "html_url", "href"]).unwrap_or_default();
        let key = first(one, &["id", "guid", "uuid", "key", "_id"]);
        let key = key.or(Some(link.clone()).filter(|l| !l.is_empty()));
        Entry {
            key: hash(&key.unwrap_or_else(|| whole.clone())),
            title: cut(&plain(&title.unwrap_or_else(|| whole.clone())), 300),
            body: cut(&whole, LONG),
            link,
            number: None,
        }
    };
    list.iter().take(MOST_ENTRIES).map(entry).collect()
}

fn as_number(value: &Value) -> Option<f64> {
    let number = value.as_f64().or_else(|| value.as_str()?.trim().replace(',', "").parse().ok());
    number.filter(|n| n.is_finite())
}

/// What is there now. A page is one entry: its text, whatever it was before.
pub fn read(how: &Read, text: &str) -> Result<Vec<Entry>, String> {
    let json = || serde_json::from_str::<Value>(text).map_err(|e| format!("not JSON: {e}"));
    let found = match how {
        Read::Page => {
            let text = plain(text);
            if text.is_empty() {
                return Err(
                    "there is no text on this page; it may need a browser to show it".into()
                );
            }
            vec![Entry { key: hash(&text), body: cut(&text, 200_000), ..Entry::default() }]
        }
        Read::Number { at } => {
            let json = json()?;
            let value = json.pointer(at).ok_or(format!("there is nothing at {at} any more"))?;
            let number = as_number(value).ok_or(format!("what stands at {at} is not a number"))?;
            vec![Entry { number: Some(number), title: number.to_string(), ..Entry::default() }]
        }
        Read::List { at } => match text.trim_start().as_bytes().first() {
            Some(b'<') => feed(text)?,
            _ => {
                let json = json()?;
                let list = json.pointer(at).and_then(Value::as_array);
                json_list(list.ok_or(if at.is_empty() {
                    "this is neither a feed nor a list".to_owned()
                } else {
                    format!("there is no list at {at}")
                })?)
            }
        },
    };
    Ok(found)
}

/// How something can be read, for the user to pick from.
#[derive(Debug, PartialEq, Serialize)]
pub struct Offer {
    pub read: Read,
    /// What it finds now.
    pub shows: Vec<String>,
}

pub fn offers(text: &str) -> Vec<Offer> {
    fn look(value: &Value, at: &str, found: &mut Vec<Offer>) {
        if found.len() >= 200 || at.matches('/').count() > 6 {
            return;
        }
        let below = |key: &str| format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
        match value {
            Value::Array(list) if list.iter().any(Value::is_object) => {
                let shows = json_list(list).into_iter().take(3).map(|e| e.title).collect();
                found.push(Offer { read: Read::List { at: at.into() }, shows });
                // the newest is mostly at one of the ends
                look(&list[0], &below("0"), found);
            }
            Value::Array(list) => {
                for (n, one) in list.iter().enumerate().take(10) {
                    look(one, &below(&n.to_string()), found);
                }
            }
            Value::Object(fields) => {
                fields.iter().for_each(|(key, one)| look(one, &below(key), found))
            }
            one => {
                if let Some(number) = as_number(one) {
                    let read = Read::Number { at: at.into() };
                    found.push(Offer { read, shows: vec![number.to_string()] });
                }
            }
        }
    }
    let mut found = vec![];
    if let Ok(json) = serde_json::from_str::<Value>(text) {
        look(&json, "", &mut found);
        return found;
    }
    let titles = |list: Vec<Entry>| list.into_iter().take(3).map(|e| e.title).collect::<Vec<_>>();
    let list = Read::List { at: String::new() };
    if let Ok(entries) = read(&list, text)
        && !entries.is_empty()
    {
        found.push(Offer { read: list, shows: titles(entries) });
    } else if let Ok(entries) = read(&Read::Page, text) {
        let shows = entries[0].body.lines().take(3).map(|l| cut(l, 200)).collect();
        found.push(Offer { read: Read::Page, shows });
    }
    found
}

/// What of a page was not there before, in place of the page.
pub fn changed(before: &str, page: &Entry) -> Entry {
    let old: std::collections::HashSet<&str> = before.lines().collect();
    let new: Vec<&str> = page.body.lines().filter(|line| !old.contains(line)).collect();
    let title = new.first().map_or("Something was taken away".into(), |line| cut(line, 300));
    Entry { title, body: cut(&new.join("\n"), LONG), ..page.clone() }
}

/// Whether this number is one to tell of, and keeps what the next one is compared with.
pub fn crossed(when: &When, number: f64, state: &mut State) -> Option<String> {
    let before = state.last.replace(number);
    match when {
        When::Above { limit } => (number > *limit && before.is_none_or(|b| b <= *limit))
            .then(|| format!("above {limit}")),
        When::Below { limit } => (number < *limit && before.is_none_or(|b| b >= *limit))
            .then(|| format!("below {limit}")),
        When::Moves { percent } => {
            let from = *state.from.get_or_insert(number);
            let moved = if from == 0.0 {
                f64::from(number != 0.0) * 100.0
            } else {
                (number - from) / from.abs() * 100.0
            };
            (moved.abs() >= *percent && number != from).then(|| {
                state.from = Some(number);
                format!("{moved:+.2}% from {from}")
            })
        }
        When::New | When::Words { .. } => {
            before.filter(|b| *b != number).map(|before| format!("was {before}"))
        }
    }
}

pub fn holds(when: &When, entry: &Entry) -> bool {
    let When::Words { words } = when else { return true };
    let text = format!("{}\n{}", entry.title, entry.body).to_lowercase();
    words.iter().any(|word| text.contains(&word.to_lowercase()))
}

/// `connections`: their ids.
pub fn checked(
    watches: Vec<Watch>,
    old: &[Watch],
    config: &Config,
    teams: &[Team],
    connections: &[String],
) -> Result<Vec<Watch>, String> {
    if watches.len() > MOST {
        return Err(format!("at most {MOST}"));
    }
    let mut done = vec![];
    for mut watch in watches {
        watch.name = watch.name.trim().into();
        watch.url = watch.url.trim().into();
        if watch.name.is_empty() || watch.url.is_empty() {
            return Err("each needs a name and an address".into());
        }
        let name = watch.name.clone();
        let wrong = |what: &str| format!("\"{name}\": {what}");
        if watch.connection.is_empty() {
            let url = reqwest::Url::parse(&watch.url).ok();
            if !url.is_some_and(|u| matches!(u.scheme(), "https" | "http") && u.has_host()) {
                return Err(wrong("its address begins with https://"));
            }
        } else if !connections.contains(&watch.connection) {
            return Err(wrong("its connection is not there any more"));
        }
        if !(1..=10_080).contains(&watch.every) {
            return Err(wrong("every 1 minute to every 7 days"));
        }
        let number = matches!(watch.read, Read::Number { .. });
        match &mut watch.when {
            When::Words { words } => {
                *words =
                    words.iter().map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect();
                if number || words.is_empty() {
                    return Err(wrong("give words to look for, in a list or a page"));
                }
            }
            When::Above { .. } | When::Below { .. } | When::Moves { .. } if !number => {
                return Err(wrong("only a number can go above or below something"));
            }
            When::Moves { percent } if percent.is_nan() || *percent <= 0.0 => {
                return Err(wrong("by more than 0 percent"));
            }
            _ => {}
        }
        if let Some(work) = &mut watch.work {
            work.text = work.text.trim().into();
            if work.text.is_empty() {
                return Err(wrong("say what the agent is to do with it"));
            }
            if !work.team.is_empty() {
                let team = teams.iter().find(|t| t.id == work.team);
                work.agent.clone_from(&team.ok_or(wrong("its team is not there any more"))?.lead);
            }
            if config.agent(&work.agent).is_none() {
                return Err(wrong("its agent is not in the list"));
            }
            if !(5..=10_080).contains(&work.gap) {
                return Err(wrong("5 minutes to 7 days between two times of work"));
            }
            let before = old.iter().find(|w| !watch.id.is_empty() && w.id == watch.id);
            let before = before.and_then(|w| w.work.as_ref());
            // one whose folder is away for now does not keep the others from being changed
            if before.is_none_or(|b| b.project != work.project) {
                work.project =
                    config.project(&work.project).map_err(|e| wrong(&e))?.display().to_string();
            }
        }
        if watch.id.is_empty() {
            watch.id = uuid::Uuid::new_v4().to_string();
        }
        done.push(watch);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0"?><rss xmlns:content="x"><channel><title>All</title>
      <link>https://n.example</link>
      <item><title>Gold &amp; silver rise</title><link>https://n.example/1</link><guid>1</guid>
        <description><![CDATA[<p>Up <b>2%</b></p><script>x()</script>]]></description></item>
      <item><title>&lt;i&gt;Oil&lt;/i&gt; falls</title><link>https://n.example/2</link></item>
    </channel></rss>"#;
    const ATOM: &str = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>All</title>
      <entry><id>a</id><title>One</title><link rel="edit" href="https://x/edit"/>
        <link href="https://x/1?a=1&amp;b=2"/><summary>Text</summary></entry></feed>"#;

    #[test]
    fn feeds_and_json_lists_give_the_same_entries_every_time() {
        let list = Read::List { at: String::new() };
        let rss = read(&list, RSS).unwrap();
        assert_eq!(rss.len(), 2);
        assert_eq!((rss[0].title.as_str(), rss[0].body.as_str()), ("Gold & silver rise", "Up 2%"));
        assert_eq!(
            (rss[1].title.as_str(), rss[1].link.as_str()),
            ("Oil falls", "https://n.example/2")
        );
        let atom = read(&list, ATOM).unwrap();
        assert_eq!((atom[0].title.as_str(), atom[0].link.as_str()), ("One", "https://x/1?a=1&b=2"));

        // an entry whose other fields change is still the same one
        let json = |votes: u32| {
            format!(r#"{{"data":{{"items":[{{"id":7,"title":"T","votes":{votes}}}]}}}}"#)
        };
        let at = Read::List { at: "/data/items".into() };
        let (before, after) = (read(&at, &json(1)).unwrap(), read(&at, &json(2)).unwrap());
        assert_eq!((before[0].key.clone(), before[0].title.as_str()), (after[0].key.clone(), "T"));
        assert!(
            read(&list, &json(1)).is_err()
                && read(&list, "<html><p>no feed</p></html>").unwrap().is_empty()
        );
    }

    #[test]
    fn what_can_be_read_is_offered_with_what_it_finds() {
        let json = r#"{"price":"2,650.10","items":[{"title":"A","n":3}],"ok":true,"name":"Gold"}"#;
        let found = offers(json);
        let reads: Vec<_> = found.iter().map(|o| (o.read.clone(), o.shows.join(","))).collect();
        assert_eq!(
            reads,
            [
                (Read::List { at: "/items".into() }, "A".into()),
                (Read::Number { at: "/items/0/n".into() }, "3".into()),
                (Read::Number { at: "/price".into() }, "2650.1".into()),
            ]
        );
        assert!(matches!(offers(RSS)[0].read, Read::List { .. }));
        let page = offers(
            "<html><head><title>x</title></head><body><h1>Hi</h1><p>there</p></body></html>",
        );
        assert_eq!(
            (page[0].read.clone(), page[0].shows.clone()),
            (Read::Page, vec!["Hi".into(), "there".into()])
        );
    }

    #[test]
    fn a_number_is_told_when_it_crosses_and_not_while_it_stays() {
        let told = |when: When, numbers: &[f64]| -> Vec<bool> {
            let mut state = State::default();
            numbers.iter().map(|n| crossed(&when, *n, &mut state).is_some()).collect()
        };

        assert_eq!(
            told(When::Above { limit: 10.0 }, &[9.0, 11.0, 12.0, 10.0, 10.5]),
            [false, true, false, false, true]
        );
        assert_eq!(
            told(When::Below { limit: 10.0 }, &[9.0, 8.0, 11.0, 9.9]),
            [true, false, false, true]
        );
        // small steps add up: it counts from where it was last told
        assert_eq!(
            told(When::Moves { percent: 2.0 }, &[100.0, 101.0, 102.0, 103.0, 99.9]),
            [false, false, true, false, true]
        );
        assert_eq!(told(When::New, &[1.0, 1.0, 2.0]), [false, false, true]);
    }

    #[test]
    fn of_a_page_only_what_is_new_is_told() {
        let page = |html: &str| read(&Read::Page, html).unwrap().remove(0);
        let (before, after) =
            (page("<p>one</p><p>two</p>"), page("<p>one</p><p>two</p><p>three &amp; four</p>"));

        let new = changed(&before.body, &after);

        assert_eq!((new.title.as_str(), new.body.as_str()), ("three & four", "three & four"));
        assert_ne!(before.key, after.key);
        assert!(holds(&When::Words { words: vec!["FOUR".into()] }, &new));
        assert!(!holds(&When::Words { words: vec!["one".into()] }, &new));
    }
}
