//! Slave on the user's phone. It listens on this machine only and is off until the user turns it
//! on; Tailscale carries it to their phone, encrypted. Being in that network is not enough: a phone
//! is paired with a code from the Mac's screen, and may do less than the Mac: it writes, answers
//! what waits, and stops; settings, rules and closed folders are not in its reach.

use std::convert::Infallible;
use std::ffi::OsString;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, Path as Name, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{self, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

use super::{Event, Notice, Runtime, find, lock, now};
use crate::api;
use crate::store::Paired;
use crate::types::Item;

/// The same each time: Tailscale is told of it once.
pub const PORT: u16 = 47_217;
const CODE_TIME: Duration = Duration::from_secs(180);
const WRONG_CODES: u8 = 5;
const COOKIE: &str = "slave_phone";
/// Letters and digits that are not taken for one another.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

type Pages = Box<dyn Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync>;

#[derive(Default)]
pub(super) struct Phone {
    server: Mutex<Option<Open>>,
    code: Mutex<Option<Code>>,
    pages: OnceLock<Pages>,
    /// What the interface is told goes to the phones that listen, too.
    notices: OnceLock<broadcast::Sender<String>>,
    /// Why it is not open although it should be.
    error: Mutex<Option<String>>,
}

struct Open {
    port: u16,
    task: tokio::task::AbortHandle,
    /// Keeps the Mac awake, for as long as it lives.
    awake: Option<tokio::process::Child>,
}

impl Open {
    fn keep_awake(&mut self, on: bool) {
        if !on {
            if let Some(mut awake) = self.awake.take() {
                let _ = awake.start_kill();
            }
        } else if self.awake.is_none() {
            // only while it has power; and never longer than Slave lives
            let args = ["-s", "-w", &std::process::id().to_string()];
            self.awake = Command::new("/usr/bin/caffeinate").args(args).spawn().ok();
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.task.abort();
        self.keep_awake(false);
    }
}

struct Code {
    text: String,
    until: Instant,
    wrong: u8,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(super) struct Wanted {
    pub on: bool,
    awake: bool,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Tailscale {
    pub installed: bool,
    pub running: bool,
    /// Where the phone finds Slave.
    pub url: Option<String>,
    /// It passes that address on to Slave.
    pub serving: bool,
}

#[derive(Serialize)]
pub struct PhoneState {
    on: bool,
    awake: bool,
    port: u16,
    error: Option<String>,
    tailscale: Tailscale,
    phones: Vec<Paired>,
}

#[derive(Serialize)]
pub struct Pairing {
    pub code: String,
    /// The address with the code, as a picture for the camera; empty while there is no address.
    pub picture: String,
    pub seconds: u64,
}

#[derive(Serialize)]
pub struct Waiting {
    pub chat: String,
    pub top: String,
    pub title: String,
    pub agent: String,
    pub item: Item,
}

#[derive(Serialize)]
pub struct AtWork {
    pub running: Vec<String>,
    pub waiting: Vec<Waiting>,
}

impl Phone {
    fn is_on(&self) -> bool {
        lock(&self.server).is_some()
    }

    fn notices(&self) -> &broadcast::Sender<String> {
        self.notices.get_or_init(|| broadcast::channel(4_096).0)
    }

    pub(super) fn hear(&self, notice: &Notice) {
        let Some(notices) = self.notices.get().filter(|n| n.receiver_count() > 0) else { return };
        if let Ok(text) = serde_json::to_string(notice) {
            let _ = notices.send(text);
        }
    }

    pub(super) fn close(&self) {
        lock(&self.server).take();
        lock(&self.code).take();
    }
}

fn hash(token: &str) -> String {
    Sha256::digest(token).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn new_code() -> String {
    let random = uuid::Uuid::new_v4().into_bytes();
    // bytes 6 and 8 are not all chance
    let chance = random[..6].iter().chain(&random[9..11]);
    chance.map(|byte| char::from(LETTERS[usize::from(byte % 32)])).collect()
}

fn tidy(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase()
}

/// What `tailscale status` and `tailscale serve status` say, both as JSON.
fn read_tailscale(status: &Value, serve: &Value, port: u16) -> Tailscale {
    let running = status["BackendState"] == "Running";
    let name = status["Self"]["DNSName"].as_str().unwrap_or_default().trim_end_matches('.');
    let to = [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")];
    let serving = serve["Web"][format!("{name}:443")]["Handlers"]["/"]["Proxy"]
        .as_str()
        .is_some_and(|proxy| to.iter().any(|t| t == proxy.trim_end_matches('/')));
    let url = (running && !name.is_empty()).then(|| format!("https://{name}"));
    Tailscale { installed: true, running, serving, url }
}

async fn tailscale(path: &OsString, port: u16) -> Tailscale {
    let app = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
    let program = find("tailscale", path).or_else(|| find(app, path));
    let Some(program) = program else { return Tailscale::default() };
    let ask = async |args: &[&str]| -> Value {
        let answer = Command::new(&program).args(args).kill_on_drop(true).output();
        match tokio::time::timeout(Duration::from_secs(5), answer).await {
            Ok(Ok(out)) => serde_json::from_slice(&out.stdout).unwrap_or_default(),
            _ => Value::Null,
        }
    };
    let status = ask(&["status", "--json", "--peers=false"]).await;
    let serve = ask(&["serve", "status", "--json"]).await;
    read_tailscale(&status, &serve, port)
}

impl Runtime {
    /// Where the phone's page and what belongs to it come from.
    pub fn serve_pages(&self, pages: Pages) {
        let _ = self.phone.pages.set(pages);
    }

    pub(super) fn wanted(&self) -> Result<Wanted, String> {
        Ok(lock(&self.store).setting("phone")?.unwrap_or_default())
    }

    /// At the start: opens it again if the user left it on.
    pub async fn open_phone(self: Arc<Self>) {
        if let Ok(Wanted { on: true, awake }) = self.wanted() {
            let _ = self.open_port(PORT, awake).await;
        }
    }

    pub async fn set_phone(self: &Arc<Self>, on: bool, awake: bool) -> Result<(), String> {
        lock(&self.store).set_setting("phone", &Wanted { on, awake })?;
        // open already: whoever listens stays
        if let Some(open) = lock(&self.phone.server).as_mut().filter(|_| on) {
            open.keep_awake(awake);
            return Ok(());
        }
        self.phone.close();
        // those that listen see that it is closed
        self.tell("", Event::Phone);
        lock(&self.phone.error).take();
        if on { self.open_port(PORT, awake).await.map(drop) } else { Ok(()) }
    }

    /// Apart from `open_port`: the calls lead back to it, which the compiler cannot follow.
    fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/api/pair", post(pair))
            // pictures
            .route(
                "/api/call/:name",
                post(call)
                    .layer(DefaultBodyLimit::max(32 << 20))
                    .layer(middleware::from_fn_with_state(self.clone(), only_paired)),
            )
            .route("/api/notices", get(notices))
            .fallback(get(page))
            .layer(DefaultBodyLimit::max(1 << 20))
            .layer(middleware::from_fn_with_state(self.clone(), only_while_on))
            .with_state(self)
    }

    /// Opens it on this machine's own address, and gives the port (`0` picks a free one).
    pub async fn open_port(self: &Arc<Self>, port: u16, awake: bool) -> Result<u16, String> {
        let mut bound = TcpListener::bind(("127.0.0.1", port)).await;
        for _ in 0..20 {
            if !bound.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse) {
                break;
            }
            // the one that was just closed lets go of it in a moment
            tokio::time::sleep(Duration::from_millis(50)).await;
            bound = TcpListener::bind(("127.0.0.1", port)).await;
        }
        let bound = bound.and_then(|l| l.local_addr().map(|at| (l, at.port())));
        let (listener, port) = bound.map_err(|e| {
            let error = format!("port {port} cannot be used: {e}");
            *lock(&self.phone.error) = Some(error.clone());
            error
        })?;
        let router = self.clone().router();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        let mut open = Open { port, task: task.abort_handle(), awake: None };
        open.keep_awake(awake);
        *lock(&self.phone.server) = Some(open);
        Ok(port)
    }

    pub async fn phone_state(&self) -> Result<PhoneState, String> {
        let port = lock(&self.phone.server).as_ref().map_or(PORT, |s| s.port);
        let tailscale = tailscale(self.path().await, port).await;
        let Wanted { on, awake } = self.wanted()?;
        let error = lock(&self.phone.error).clone();
        let store = lock(&self.store);
        Ok(PhoneState { on, awake, port, error, tailscale, phones: store.phones()? })
    }

    /// A code for one phone, for a short time. The one before does not work any more.
    pub async fn pair_phone(&self) -> Result<Pairing, String> {
        let port = lock(&self.phone.server).as_ref().map(|s| s.port);
        let port = port.ok_or("turn it on first")?;
        let code = new_code();
        *lock(&self.phone.code) =
            Some(Code { text: code.clone(), until: Instant::now() + CODE_TIME, wrong: 0 });
        let url = tailscale(self.path().await, port).await.url;
        let picture = url.and_then(|url| {
            // behind the #: it is not sent to anyone, not even in a log
            let picture = qrcode::QrCode::new(format!("{url}/#{code}")).ok()?;
            Some(picture.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).build())
        });
        let seconds = CODE_TIME.as_secs();
        Ok(Pairing { code, picture: picture.unwrap_or_default(), seconds })
    }

    pub fn forget_phone(&self, id: &str) -> Result<(), String> {
        self.push_off(id)?;
        lock(&self.store).delete_phone(id)?;
        // those that listen look again whether they still may
        self.tell("", Event::Phone);
        Ok(())
    }

    /// The token of the phone that gave the right code.
    fn admit(&self, code: &str, name: &str) -> Result<String, String> {
        const NO: &str = "This code is wrong or too old. Make a new one on the Mac.";
        {
            let mut current = lock(&self.phone.code);
            let Some(wanted) = current.as_mut() else { return Err(NO.into()) };
            let right = tidy(code) == wanted.text && Instant::now() < wanted.until;
            if !right {
                wanted.wrong += 1;
                if wanted.wrong >= WRONG_CODES {
                    current.take();
                }
                return Err(NO.into());
            }
            current.take();
        }
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        let name: String = name.trim().chars().take(40).collect();
        let phone = Paired {
            id: uuid::Uuid::new_v4().to_string(),
            name: if name.is_empty() { "Phone".into() } else { name },
            added: now(),
            seen: now(),
        };
        lock(&self.store).add_phone(&phone, &hash(&token))?;
        self.log(&phone.name, "", "", "was paired", "")?;
        self.tell("", Event::Phone);
        Ok(token)
    }

    fn known(&self, headers: &HeaderMap) -> Option<Paired> {
        let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
        let token = cookies
            .split(';')
            .filter_map(|cookie| cookie.trim().split_once('='))
            .find_map(|(name, value)| (name == COOKIE).then_some(value))?;
        let store = lock(&self.store);
        let phone = store.phone(&hash(token)).ok()??;
        if now() - phone.seen > 60_000 {
            let _ = store.see_phone(&phone.id, now());
        }
        Some(phone)
    }

    /// The chats with someone at work, and all that waits for the user's yes.
    pub fn at_work(&self) -> Result<AtWork, String> {
        let busy: Vec<String> = {
            let live = lock(&self.live);
            let talks = lock(&self.talks);
            let running = live.iter().filter(|(_, l)| l.running).map(|(id, _)| id);
            running.chain(talks.keys()).cloned().collect()
        };
        let mut at_work = AtWork { running: vec![], waiting: vec![] };
        // a change waits also when the work around it was stopped, or Slave was closed
        let mut asks = self.unsettled()?;
        for id in busy {
            // deleted in the meantime
            let Ok((chat, items, _)) = self.open(&id) else { continue };
            if self.is_exam(&chat.project) {
                continue;
            }
            let asking = |i: &Item| i.tool.as_ref().is_some_and(|t| t.approval.is_some());
            asks.extend(items.into_iter().filter(asking).map(|item| (id.clone(), item)));
            let top = chat.parent.unwrap_or(id);
            if !at_work.running.contains(&top) {
                at_work.running.push(top);
            }
        }
        for (id, item) in asks {
            let store = lock(&self.store);
            let Ok(chat) = store.chat(&id) else { continue };
            let top = chat.parent.clone().unwrap_or(id);
            let Ok(title) = store.chat(&top).map(|top| top.title) else { continue };
            drop(store);
            let config = self.config();
            let agent = config.agent(&chat.agent).map_or(chat.agent, |a| a.name.clone());
            at_work.waiting.push(Waiting { chat: chat.id, top, title, agent, item });
        }
        Ok(at_work)
    }

    /// Looked up once; from then on `show` keeps it, as this is asked for again and again.
    fn unsettled(&self) -> Result<Vec<(String, Item)>, String> {
        let mut unsettled = lock(&self.unsettled);
        if unsettled.is_none() {
            *unsettled = Some(lock(&self.store).changes_waiting()?);
        }
        Ok(unsettled.clone().unwrap_or_default())
    }

    /// What a phone may ask for, and no more.
    async fn phone_call(
        self: &Arc<Self>,
        phone: &Paired,
        name: &str,
        args: Value,
    ) -> Result<Value, String> {
        let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
        let project = |id: &str| lock(&self.store).chat(id).map(|chat| chat.project);
        let id = text("id");
        match name {
            "agents" | "chats" | "open" | "picture" | "commands" | "usage" | "search" | "now"
            | "file_part" | "file_state" | "file_drop" | "file_keep" => {}
            "send" | "discuss" => {
                let what = format!("wrote: {}", text("text"));
                self.log(&phone.name, &id, &project(&id)?, &what, "")?;
            }
            "stop" => self.log(&phone.name, &id, &project(&id)?, "stopped the work", "")?,
            "create" => {
                // a folder the user opened on the Mac before
                let project = text("project");
                if !self.chats()?.iter().any(|chat| chat.project == project) {
                    return Err("open this folder on the Mac first".into());
                }
                self.log(&phone.name, "", &project, "began a chat", "")?;
            }
            "decide" => {
                let approval = text("approval");
                let (chat, what) = self.asked(&id, &approval)?;
                let allow = args["allow"] == true;
                let said = if allow { "allowed" } else { "did not allow" };
                self.log(&phone.name, &id, &chat.project, &format!("{said}: {what}"), "")?;
                // for the rest of a chat only at the Mac
                self.decide(&id, &approval, allow, false);
                return Ok(Value::Null);
            }
            "push" => {
                return Ok(json!({ "key": self.push_key()?, "on": self.push_is_on(&phone.id)? }));
            }
            "push_on" => {
                let address = serde_json::from_value(args["address"].clone());
                self.push_on(&phone.id, address.map_err(|e| e.to_string())?).await?;
                self.log(&phone.name, "", "", "turned its notifications on", "")?;
                return Ok(Value::Null);
            }
            "push_off" => return self.push_off(&phone.id).map(|()| Value::Null),
            "settle" => {
                let (item, take) = (text("item"), args["take"] == true);
                self.settle(&id, &item, take, &phone.name).await?;
                return Ok(Value::Null);
            }
            _ => return Err("this can only be done on the Mac".into()),
        }
        api::call(self, name, args).await
    }
}

/// A page of another origin cannot send this header without asking first, which is refused.
fn own(headers: &HeaderMap) -> bool {
    headers.contains_key("x-slave")
}

fn refused(status: StatusCode, why: &str) -> Response {
    (status, why.to_owned()).into_response()
}

/// A connection outlives the listener it came through, and Tailscale uses one again and again.
async fn only_while_on(
    State(runtime): State<Arc<Runtime>>,
    request: Request,
    next: Next,
) -> Response {
    if runtime.phone.is_on() {
        next.run(request).await
    } else {
        refused(StatusCode::SERVICE_UNAVAILABLE, "turned off on the Mac")
    }
}

/// Before anything of what is sent is read.
async fn only_paired(
    State(runtime): State<Arc<Runtime>>,
    mut request: Request,
    next: Next,
) -> Response {
    let phone = runtime.known(request.headers()).filter(|_| own(request.headers()));
    let Some(phone) = phone else {
        return refused(StatusCode::UNAUTHORIZED, "this phone is not paired");
    };
    request.extensions_mut().insert(phone);
    next.run(request).await
}

#[derive(Deserialize)]
struct Pair {
    code: String,
    name: String,
}

async fn pair(
    State(runtime): State<Arc<Runtime>>,
    headers: HeaderMap,
    Json(asked): Json<Pair>,
) -> Response {
    if !own(&headers) {
        return refused(StatusCode::FORBIDDEN, "not from Slave's page");
    }
    match runtime.admit(&asked.code, &asked.name) {
        Ok(token) => {
            let cookie = format!(
                "{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; Secure; SameSite=Strict"
            );
            ([(header::SET_COOKIE, cookie)], Json(Value::Null)).into_response()
        }
        Err(e) => refused(StatusCode::FORBIDDEN, &e),
    }
}

async fn call(
    State(runtime): State<Arc<Runtime>>,
    Name(name): Name<String>,
    Extension(phone): Extension<Paired>,
    Json(args): Json<Value>,
) -> Response {
    match runtime.phone_call(&phone, &name, args).await {
        Ok(answer) => Json(answer).into_response(),
        Err(e) => refused(StatusCode::BAD_REQUEST, &e),
    }
}

async fn notices(
    State(runtime): State<Arc<Runtime>>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>, StatusCode> {
    runtime.known(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let news = BroadcastStream::new(runtime.phone.notices().subscribe());
    let opening = tokio_stream::once(Ok(sse::Event::default().comment("open")));
    let news = news
        // one that fell behind is cut off: it comes back and reads everything anew
        .take_while(move |notice| {
            notice.is_ok() && runtime.phone.is_on() && runtime.known(&headers).is_some()
        })
        .filter_map(|notice| notice.ok().map(|text| Ok(sse::Event::default().data(text))));
    Ok(Sse::new(opening.chain(news)).keep_alive(KeepAlive::default()))
}

async fn page(State(runtime): State<Arc<Runtime>>, uri: axum::http::Uri) -> Response {
    let path = match uri.path() {
        "/" => "phone.html",
        path => path.trim_start_matches('/'),
    };
    let ours = path.starts_with("phone") || (path.starts_with("assets/") && !path.contains(".."));
    let found = runtime.phone.pages.get().filter(|_| ours).and_then(|pages| pages(path));
    let Some((body, kind)) = found else { return refused(StatusCode::NOT_FOUND, "not found") };
    let mut response = body.into_response();
    let headers = response.headers_mut();
    if let Ok(kind) = HeaderValue::from_str(&kind) {
        headers.insert(header::CONTENT_TYPE, kind);
    }
    let kept = path.starts_with("assets/");
    for (name, value) in [
        (header::CACHE_CONTROL, if kept { "max-age=31536000, immutable" } else { "no-cache" }),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
             frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_is_understood_and_another_service_is_not_taken_for_slave() {
        let status =
            json!({ "BackendState": "Running", "Self": { "DNSName": "mac.tail1.ts.net." } });
        let serve = |to: &str| json!({ "Web": { "mac.tail1.ts.net:443": { "Handlers": { "/": { "Proxy": to } } } } });

        let ready = read_tailscale(&status, &serve("http://127.0.0.1:47217"), PORT);
        assert_eq!(ready.url.as_deref(), Some("https://mac.tail1.ts.net"));
        assert!(ready.serving);
        assert!(!read_tailscale(&status, &serve("http://127.0.0.1:3000"), PORT).serving);
        assert!(!read_tailscale(&status, &Value::Null, PORT).serving);
        let off = json!({ "BackendState": "Stopped", "Self": { "DNSName": "mac.tail1.ts.net." } });
        assert_eq!(read_tailscale(&off, &Value::Null, PORT).url, None);
    }

    #[test]
    fn codes_are_easy_to_read_and_never_the_same() {
        let codes: std::collections::HashSet<String> = (0..1000).map(|_| new_code()).collect();
        assert_eq!(codes.len(), 1000);
        assert!(codes.iter().all(|c| c.len() == 8 && !c.contains(['0', 'O', '1', 'I'])));
        assert_eq!(tidy(" abcd-efgh "), "ABCDEFGH");
    }
}
