//! Tells the user's phone that an agent waits or is done, while they are away from the Mac. It is
//! the web's own way (RFC 8030, 8291, 8292): Apple or Google carry the message and cannot read it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aes_gcm::aead::Aead;
use aes_gcm::{Aes128Gcm, KeyInit, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use tokio::time::Instant;

use super::{Event, Notice, Runtime, lock, now};
use crate::types::{Item, Member, Review};

/// Who carries messages to phones and browsers. Nothing is sent to any other address.
const CARRIERS: [&str; 4] =
    ["push.apple.com", "fcm.googleapis.com", "push.services.mozilla.com", "notify.windows.com"];
/// The user is away when they have not touched the Mac for so long.
const AWAY: Duration = Duration::from_secs(60);
/// A shorter answer was waited for.
const LONG: Duration = Duration::from_secs(30);

/// What the phone's browser gives to be reached with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Address {
    endpoint: String,
    keys: Keys,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Keys {
    p256dh: String,
    auth: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct News {
    pub title: String,
    pub body: String,
    /// What to open.
    pub chat: String,
}

#[derive(Default)]
pub(super) struct Push {
    http: std::sync::OnceLock<reqwest::Client>,
    /// Questions the phone was told of.
    told: Mutex<HashSet<String>>,
    /// Questions the user was told of at the Mac.
    shown: Mutex<HashSet<String>>,
    began: Mutex<HashMap<String, Instant>>,
    /// Chats whose work is over, and since when.
    ended: Mutex<Vec<(String, Instant)>>,
}

/// What an item asks the user, if it waits for them.
fn question(item: &Item, agent: &str) -> Option<String> {
    let changed = |m: &&Member| m.change.as_ref().is_some_and(|c| c.review == Review::Waiting);
    if let Some(member) = item.member.as_ref().filter(changed) {
        return Some(format!("{} changed files: bring them in?", member.agent));
    }
    let asks = item.tool.as_ref().is_some_and(|t| t.approval.is_some());
    asks.then(|| format!("{agent} waits for your yes"))
}

impl Push {
    pub(super) fn hear(&self, notice: &Notice) {
        let Event::Running { running } = notice.event else { return };
        let mut began = lock(&self.began);
        if running {
            began.insert(notice.chat.clone(), Instant::now());
        } else if began.remove(&notice.chat).is_some_and(|at| at.elapsed() >= LONG) {
            lock(&self.ended).push((notice.chat.clone(), Instant::now()));
        }
    }
}

fn bytes(text: &str) -> Result<Vec<u8>, String> {
    BASE64.decode(text.trim_end_matches('=')).map_err(|_| "the phone's keys are not right".into())
}

/// The part `https://host` of an address one of the carriers has.
fn origin(endpoint: &str) -> Option<&str> {
    let host = endpoint.strip_prefix("https://")?.split('/').next()?;
    let theirs = |c: &str| host == c || host.strip_suffix(c).is_some_and(|h| h.ends_with('.'));
    let plain = host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    (plain && CARRIERS.iter().any(|c| theirs(c))).then(|| &endpoint[..8 + host.len()])
}

/// RFC 8291: only the phone can read it. `own` and `salt` are used for this one message.
fn encrypt(text: &[u8], keys: &Keys, own: &SecretKey, salt: [u8; 16]) -> Result<Vec<u8>, String> {
    let wrong = |_| "the phone's keys are not right".to_owned();
    let theirs = bytes(&keys.p256dh)?;
    let public = PublicKey::from_sec1_bytes(&theirs).map_err(|_| wrong(()))?;
    let ours = own.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(own.to_nonzero_scalar(), public.as_affine());
    let about = [b"WebPush: info\0", theirs.as_slice(), ours.as_bytes()].concat();
    let mut secret = [0; 32];
    let first = Hkdf::<Sha256>::new(Some(&bytes(&keys.auth)?), shared.raw_secret_bytes());
    first.expand(&about, &mut secret).map_err(|_| wrong(()))?;
    let second = Hkdf::<Sha256>::new(Some(&salt), &secret);
    let (mut key, mut nonce) = ([0; 16], [0; 12]);
    second.expand(b"Content-Encoding: aes128gcm\0", &mut key).map_err(|_| wrong(()))?;
    second.expand(b"Content-Encoding: nonce\0", &mut nonce).map_err(|_| wrong(()))?;
    let cipher = Aes128Gcm::new(&key.into());
    let hidden = cipher
        .encrypt(Nonce::from_slice(&nonce), [text, &[2]].concat().as_slice())
        .map_err(|_| "it could not be encrypted")?;
    Ok([&salt, 4096_u32.to_be_bytes().as_slice(), &[65], ours.as_bytes(), &hidden].concat())
}

/// RFC 8292: says to the carrier that this is the Slave the phone agreed to.
fn signed(origin: &str, key: &SecretKey, now: i64) -> String {
    let part = |value: serde_json::Value| BASE64.encode(value.to_string());
    // whom to ask when it misbehaves is required; the user's own address is nobody's business
    let claims =
        json!({ "aud": origin, "exp": now / 1000 + 43_200, "sub": "mailto:slave@example.com" });
    let text = format!("{}.{}", part(json!({ "typ": "JWT", "alg": "ES256" })), part(claims));
    let signature: Signature = SigningKey::from(key).sign(text.as_bytes());
    let public = BASE64.encode(key.public_key().to_encoded_point(false).as_bytes());
    format!("vapid t={text}.{}, k={public}", BASE64.encode(signature.to_bytes()))
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
}

/// How long nobody has touched this Mac.
fn untouched() -> Duration {
    // SAFETY: takes two numbers, here "this login session" and "any input"
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
    Duration::try_from_secs_f64(seconds).unwrap_or_default()
}

impl Runtime {
    fn addresses(&self) -> Result<HashMap<String, Address>, String> {
        Ok(lock(&self.store).setting("push")?.unwrap_or_default())
    }

    /// Slave's own key, made once: a phone's address belongs to it.
    fn push_secret(&self) -> Result<SecretKey, String> {
        let store = lock(&self.store);
        if let Some(kept) = store.setting::<String>("push_key")? {
            return SecretKey::from_slice(&bytes(&kept)?).map_err(|e| e.to_string());
        }
        let key = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        store.set_setting("push_key", &BASE64.encode(key.to_bytes()))?;
        Ok(key)
    }

    pub(super) fn push_key(&self) -> Result<String, String> {
        let public = self.push_secret()?.public_key().to_encoded_point(false);
        Ok(BASE64.encode(public.as_bytes()))
    }

    /// Keeps where a phone is reached, once a first message was taken there.
    pub(super) async fn push_on(&self, phone: &str, address: Address) -> Result<(), String> {
        origin(&address.endpoint).ok_or("this browser's messages go a way Slave does not know")?;
        let news = News {
            title: "Slave".into(),
            body: "You will be told here when an agent waits for you or is done.".into(),
            chat: String::new(),
        };
        self.push(&address, &news).await.map_err(|(_, why)| why)?;
        let mut addresses = self.addresses()?;
        addresses.insert(phone.into(), address);
        lock(&self.store).set_setting("push", &addresses)
    }

    pub(super) fn push_off(&self, phone: &str) -> Result<(), String> {
        let mut addresses = self.addresses()?;
        if addresses.remove(phone).is_some() {
            lock(&self.store).set_setting("push", &addresses)?;
        }
        Ok(())
    }

    pub(super) fn push_is_on(&self, phone: &str) -> Result<bool, String> {
        Ok(self.addresses()?.contains_key(phone))
    }

    /// The error comes with whether the address is gone for good.
    async fn push(&self, to: &Address, news: &News) -> Result<(), (bool, String)> {
        let kept = |why: String| (false, why);
        let origin = origin(&to.endpoint).ok_or((true, "not an address of a carrier".into()))?;
        let once = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let text = serde_json::to_vec(news).map_err(|e| kept(e.to_string()))?;
        let salt = uuid::Uuid::new_v4().into_bytes();
        let body = encrypt(&text, &to.keys, &once, salt).map_err(kept)?;
        let secret = self.push_secret().map_err(kept)?;
        let http = self.push.http.get_or_init(|| {
            // the carrier's own address, and no other it might point to
            let none = reqwest::redirect::Policy::none();
            reqwest::Client::builder().redirect(none).build().unwrap_or_default()
        });
        let mut request = http
            .post(&to.endpoint)
            .timeout(Duration::from_secs(20))
            .header("authorization", signed(origin, &secret, now()))
            .header("content-encoding", "aes128gcm")
            .header("content-type", "application/octet-stream")
            .header("ttl", "14400")
            .header("urgency", "high");
        if !news.chat.is_empty() {
            // a later one of the same chat takes the place of one not brought yet
            request = request.header("topic", news.chat.replace('-', ""));
        }
        let answer = request
            .body(body)
            .send()
            .await
            .map_err(|e| kept(format!("the message could not be sent: {}", e.without_url())))?;
        let status = answer.status();
        if status.is_success() {
            return Ok(());
        }
        let why = answer.text().await.unwrap_or_default();
        let why: String = why.chars().take(200).collect();
        Err((
            matches!(status.as_u16(), 404 | 410),
            format!("the message was refused: {status} {why}"),
        ))
    }

    /// What to tell the user at the Mac when this item comes to wait for them, once.
    pub(super) fn waits(&self, chat: &str, item: &Item) -> Option<News> {
        let key = format!("{chat} {}", item.id);
        // the question alone: whose it is takes a look at the store, and most items ask nothing
        if question(item, "").is_none() {
            lock(&self.push.shown).remove(&key);
            return None;
        }
        if !lock(&self.push.shown).insert(key) {
            return None;
        }
        let store = lock(&self.store);
        let chat = store.chat(chat).ok()?;
        let top = match &chat.parent {
            Some(top) => store.chat(top).ok()?,
            None => chat.clone(),
        };
        drop(store);
        if self.is_exam(&chat.project) {
            return None;
        }
        let config = self.config();
        let agent = config.agent(&chat.agent).map_or(chat.agent.as_str(), |a| &a.name);
        let title = if top.title.is_empty() { "Slave".into() } else { top.title };
        Some(News { title, body: question(item, agent)?, chat: top.id })
    }

    /// What the phone is to be told now, each thing once. Nothing while the user is at the Mac: a
    /// question waits until they are not, and so does an answer that came after they had left.
    pub fn news(&self, untouched: Duration) -> Result<Vec<News>, String> {
        let waiting = self.at_work()?.waiting;
        let id = |w: &super::phone::Waiting| format!("{} {}", w.chat, w.item.id);
        let mut told = lock(&self.push.told);
        told.retain(|old| waiting.iter().any(|w| id(w) == *old));
        let mut ended = lock(&self.push.ended);
        // one that came while they were there, they have seen
        ended.retain(|(_, at)| untouched >= at.elapsed());
        if untouched < AWAY {
            return Ok(vec![]);
        }
        let ended = std::mem::take(&mut *ended);
        let mut news: Vec<News> = vec![];
        for w in &waiting {
            if !told.insert(id(w)) {
                continue;
            }
            let Some(body) = question(&w.item, &w.agent) else { continue };
            news.push(News { title: w.title.clone(), body, chat: w.top.clone() });
        }
        let config = self.config();
        for (id, _) in ended {
            // deleted, or an exercise
            let Ok(chat) = lock(&self.store).chat(&id) else { continue };
            if chat.parent.is_some() || self.is_exam(&chat.project) {
                continue;
            }
            let who = config.agent(&chat.agent).map_or(chat.agent.clone(), |a| a.name.clone());
            news.push(News { title: chat.title, body: format!("{who} is done"), chat: id });
        }
        Ok(news)
    }

    /// Looks whether there is something to tell the phones, and tells them, each on its own: a slow
    /// line holds nothing up.
    pub(super) fn tell_phones(self: &Arc<Self>) -> Result<(), String> {
        let addresses = self.addresses()?;
        if addresses.is_empty() || !self.wanted()?.on {
            lock(&self.push.ended).clear();
            return Ok(());
        }
        for news in self.news(untouched())? {
            for (phone, address) in addresses.clone() {
                let (runtime, news) = (self.clone(), news.clone());
                tokio::spawn(async move { runtime.tell_phone(&phone, &address, &news).await });
            }
        }
        Ok(())
    }

    /// Something the user is to know now, wherever they are: at the Mac, that tells them.
    pub(super) fn tell_away(self: &Arc<Self>, news: &News) -> Result<(), String> {
        let addresses = self.addresses()?;
        if addresses.is_empty() || !self.wanted()?.on || untouched() < AWAY {
            return Ok(());
        }
        for (phone, address) in addresses {
            let (runtime, news) = (self.clone(), news.clone());
            tokio::spawn(async move { runtime.tell_phone(&phone, &address, &news).await });
        }
        Ok(())
    }

    /// The network may be away for a moment, as when the Mac just woke up.
    async fn tell_phone(&self, phone: &str, address: &Address, news: &News) {
        for wait in [0, 30, 120] {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            match self.push(address, news).await {
                Ok(()) => return,
                Err((true, _)) => {
                    eprintln!("a phone does not want to be told any more");
                    let _ = self.push_off(phone);
                    return;
                }
                Err((false, why)) => eprintln!("phone not told: {why}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_encrypted_as_the_standard_shows_it() {
        // RFC 8291, section 5
        let own = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
        let keys = Keys {
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
            auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
        };
        let own = SecretKey::from_slice(&bytes(own).unwrap()).unwrap();
        let salt = bytes("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();

        let body = encrypt(b"When I grow up, I want to be a watermelon", &keys, &own, salt);

        assert_eq!(
            BASE64.encode(body.unwrap()),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn messages_go_to_the_carriers_only() {
        let apple = "https://web.push.apple.com/QGu/x?y";
        assert_eq!(origin(apple), Some("https://web.push.apple.com"));
        for other in [
            "http://web.push.apple.com/x",
            "https://evilpush.apple.com.example.com/x",
            "https://notpush.apple.com/x",
            "https://user@fcm.googleapis.com/x",
            "https://127.0.0.1/x",
            "https://fcm.googleapis.com:8443/x",
        ] {
            assert_eq!(origin(other), None, "{other}");
        }
    }

    #[test]
    fn the_carrier_can_check_who_signed() {
        use p256::ecdsa::signature::Verifier;
        let key = SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);

        let header = signed("https://web.push.apple.com", &key, 1_000_000);

        let (token, public) = header.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        let (text, signature) = token.rsplit_once('.').unwrap();
        let public = p256::ecdsa::VerifyingKey::from_sec1_bytes(&bytes(public).unwrap()).unwrap();
        let signature = Signature::from_slice(&bytes(signature).unwrap()).unwrap();
        assert!(public.verify(text.as_bytes(), &signature).is_ok());
        let claims = bytes(text.split_once('.').unwrap().1).unwrap();
        assert!(String::from_utf8(claims).unwrap().contains("\"exp\":44200"));
    }
}
