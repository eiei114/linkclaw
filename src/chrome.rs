//! Read the LinkedIn session from your everyday Chrome over the DevTools protocol,
//! the way spliceclaw and robcli do.
//!
//! Chrome 144+ can "Allow remote debugging" at chrome://inspect/#remote-debugging.
//! Chrome then writes its browser socket to `DevToolsActivePort` in the user data
//! directory, serves no `/json` listing, and asks for permission on every
//! connection. linkclaw reads that file, opens the socket on 127.0.0.1 only, reads
//! Chrome's User-Agent, attaches to one open tab, asks it for the
//! https://www.linkedin.com/ cookies, and detaches. Chrome keeps its own cookie
//! encryption: no other Chrome file is opened, and nothing is saved.

use std::collections::BTreeSet;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use crate::error::AppError;
use crate::firefox::{Browser, Secret, Session};

pub(crate) const ACTIVE_PORT_FILE: &str = "DevToolsActivePort";
const COOKIE_URL: &str = "https://www.linkedin.com/";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Chrome holds the socket while its permission dialog is open.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_MESSAGE: usize = 1 << 20;
const MAX_MESSAGES: usize = 256;

/// Chrome's standard user data directory, where `DevToolsActivePort` appears.
pub(crate) fn user_data_dir(os: &str, env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let var = |key: &str| env(key).filter(|value| !value.as_os_str().is_empty());
    match os {
        "windows" => {
            var("LOCALAPPDATA").map(|root| root.join("Google").join("Chrome").join("User Data"))
        }
        "macos" => var("HOME").map(|home| {
            home.join("Library")
                .join("Application Support")
                .join("Google")
                .join("Chrome")
        }),
        _ => var("HOME").map(|home| home.join(".config").join("google-chrome")),
    }
}

pub(crate) fn unavailable() -> AppError {
    AppError::new(
        "chrome_unavailable",
        "Chrome is not running with remote debugging allowed.",
        "Start Chrome and allow remote debugging at chrome://inspect/#remote-debugging, or select Firefox with --browser firefox.",
    )
}

fn refused() -> AppError {
    AppError::new(
        "chrome_refused",
        "Chrome did not allow the debugging connection.",
        "Click Allow in Chrome's dialog within 60 seconds; Chrome asks on every connection.",
    )
}

fn failed() -> AppError {
    AppError::new(
        "chrome_failed",
        "Chrome did not answer the session request.",
        "Check that remote debugging is allowed in Chrome. Do not retry in a loop.",
    )
}

fn no_page() -> AppError {
    AppError::new(
        "chrome_no_page",
        "Chrome has no open tab to ask for the LinkedIn session.",
        "Open any tab in Chrome, then run once more.",
    )
}

/// The browser socket from `DevToolsActivePort`: a port line, then `/devtools/browser/<id>`.
fn active_socket(dir: &Path) -> Result<(SocketAddr, String), AppError> {
    let mut text = String::new();
    std::fs::File::open(dir.join(ACTIVE_PORT_FILE))
        .and_then(|file| file.take(4_096).read_to_string(&mut text))
        .map_err(|_| unavailable())?;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let port = lines
        .next()
        .and_then(|line| line.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .ok_or_else(failed)?;
    let path = lines
        .next()
        .filter(|path| {
            path.len() <= 200
                && path.strip_prefix("/devtools/browser/").is_some_and(|id| {
                    !id.is_empty()
                        && id
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                })
        })
        .ok_or_else(failed)?;
    Ok((
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        format!("ws://127.0.0.1:{port}{path}"),
    ))
}

/// One browser websocket. Calls are answered by id; events in between are skipped.
struct Cdp {
    socket: WebSocket<TcpStream>,
    next_id: u64,
}

impl Cdp {
    fn open(dir: &Path) -> Result<Self, AppError> {
        let (addr, ws_url) = active_socket(dir)?;
        // A stale file after Chrome exits points at a closed port.
        let stream =
            TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|_| unavailable())?;
        stream
            .set_read_timeout(Some(PROMPT_TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(WRITE_TIMEOUT)))
            .map_err(|_| failed())?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (socket, _) =
            tungstenite::client::client_with_config(ws_url.as_str(), stream, Some(config))
                .map_err(|_| refused())?;
        Ok(Self { socket, next_id: 0 })
    }

    /// Send one command, optionally to an attached session, and return its `result`.
    fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, AppError> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            request["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::text(request.to_string()))
            .map_err(|_| failed())?;
        for _ in 0..MAX_MESSAGES {
            let text = match self.socket.read().map_err(|_| failed())? {
                Message::Text(text) => text,
                Message::Close(_) => return Err(failed()),
                _ => continue,
            };
            let mut message: Value = serde_json::from_str(text.as_str()).map_err(|_| failed())?;
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if message.get("error").is_some() {
                return Err(failed());
            }
            return Ok(message["result"].take());
        }
        Err(failed())
    }
}

impl Drop for Cdp {
    fn drop(&mut self) {
        let _ = self.socket.close(None);
    }
}

/// Chrome's own User-Agent, so LinkedIn sees the browser that holds the session.
fn user_agent(version: &Value) -> Option<String> {
    let agent = version.get("userAgent").and_then(Value::as_str)?;
    (agent.starts_with("Mozilla/5.0 ")
        && agent.contains("Chrome/")
        && agent.len() <= 512
        && agent.bytes().all(|byte| (0x20..0x7f).contains(&byte)))
    .then(|| agent.to_owned())
}

#[derive(Deserialize)]
struct TargetInfo {
    #[serde(rename = "targetId")]
    id: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    url: String,
}

fn on_linkedin(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| host == "linkedin.com" || host.ends_with(".linkedin.com"))
}

/// Any page answers for any URL. A linkedin.com tab is preferred when one is open.
fn pick_page(targets: &[TargetInfo]) -> Option<&TargetInfo> {
    let pages: Vec<&TargetInfo> = targets
        .iter()
        .filter(|target| target.kind == "page")
        .collect();
    pages
        .iter()
        .find(|page| on_linkedin(&page.url))
        .or_else(|| pages.first())
        .copied()
}

/// The unexpired, unpartitioned values of `name` on www.linkedin.com.
fn pick(cookies: &[Value], name: &str, now_seconds: u64) -> BTreeSet<String> {
    let mut values = BTreeSet::new();
    for cookie in cookies {
        let text = |key: &str| cookie.get(key).and_then(Value::as_str);
        let partitioned = cookie.get("partitionKey").is_some_and(|key| !key.is_null());
        if text("name") != Some(name)
            || !matches!(
                text("domain"),
                Some(".www.linkedin.com" | "www.linkedin.com" | ".linkedin.com")
            )
            || text("path") != Some("/")
            || partitioned
        {
            continue;
        }
        let session = cookie
            .get("session")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let expires = cookie
            .get("expires")
            .and_then(Value::as_f64)
            .unwrap_or(-1.0);
        if !session && expires >= 0.0 && expires <= now_seconds as f64 {
            continue;
        }
        if let Some(value) = text("value") {
            values.insert(value.to_owned());
        }
    }
    values
}

fn pick_session(cookies: &[Value], now_seconds: u64) -> Result<(String, String), AppError> {
    let mut li_at = pick(cookies, "li_at", now_seconds);
    let mut jsessionid = pick(cookies, "JSESSIONID", now_seconds);
    if li_at.len() != 1 || jsessionid.len() != 1 {
        return Err(AppError::new(
            if li_at.is_empty() || jsessionid.is_empty() {
                "session_missing"
            } else {
                "session_ambiguous"
            },
            "No unique unexpired LinkedIn session was found in Chrome.",
            "Sign in to linkedin.com in Chrome. Partitioned cookies are not selected.",
        ));
    }
    Ok((li_at.pop_first().unwrap(), jsessionid.pop_first().unwrap()))
}

/// Read the User-Agent, attach to one tab through the browser socket, ask it, then detach.
pub(crate) fn read_session(dir: &Path, now_seconds: u64) -> Result<Session, AppError> {
    let mut cdp = Cdp::open(dir)?;
    let agent = user_agent(&cdp.call(None, "Browser.getVersion", json!({}))?).ok_or_else(failed)?;
    let mut targets = cdp.call(None, "Target.getTargets", json!({}))?;
    let targets: Vec<TargetInfo> =
        serde_json::from_value(targets["targetInfos"].take()).map_err(|_| failed())?;
    let page = pick_page(&targets).ok_or_else(no_page)?;
    let attached = cdp.call(
        None,
        "Target.attachToTarget",
        json!({ "targetId": page.id, "flatten": true }),
    )?;
    let session = attached
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(failed)?
        .to_owned();
    let cookies = cdp.call(
        Some(&session),
        "Network.getCookies",
        json!({ "urls": [COOKIE_URL] }),
    );
    let _ = cdp.call(
        None,
        "Target.detachFromTarget",
        json!({ "sessionId": session }),
    );
    let mut cookies = cookies?;
    let Value::Array(cookies) = cookies["cookies"].take() else {
        return Err(failed());
    };
    let (li_at, jsessionid) = pick_session(&cookies, now_seconds)?;
    Ok(Session {
        browser: Browser::Chrome,
        location: dir.display().to_string(),
        li_at: Secret::new(li_at)?,
        jsessionid: Secret::new(jsessionid)?,
        user_agent: agent,
    })
}

/// For `doctor`: whether Chrome has written `DevToolsActivePort`. No socket is opened.
pub(crate) fn active_port_present(dir: &Path) -> bool {
    dir.join(ACTIVE_PORT_FILE).is_file()
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    use super::*;

    const NOW: u64 = 1_000;
    const BROWSER_PATH: &str = "/devtools/browser/0a1b-2c3d";
    const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

    fn cookie(name: &str, domain: &str, value: &str, expires: f64) -> Value {
        json!({
            "name": name,
            "domain": domain,
            "path": "/",
            "value": value,
            "expires": expires,
            "session": expires < 0.0
        })
    }

    fn signed_in() -> Vec<Value> {
        vec![
            cookie("li_at", ".www.linkedin.com", "synthetic-li-at", 5_000.0),
            cookie(
                "JSESSIONID",
                ".www.linkedin.com",
                "\"ajax:1234567890123456789\"",
                5_000.0,
            ),
            cookie("bcookie", ".linkedin.com", "not-selected", 5_000.0),
        ]
    }

    fn read_head(stream: &mut TcpStream) {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
            head.push(byte[0]);
        }
    }

    /// A fake everyday Chrome: one browser socket, found through DevToolsActivePort.
    /// `refuse` answers the handshake with 403, as when the permission dialog is denied.
    fn serve(
        cookies: Vec<Value>,
        agent: &'static str,
        refuse: bool,
    ) -> (tempfile::TempDir, mpsc::Receiver<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(ACTIVE_PORT_FILE),
            format!(
                "{}\n{BROWSER_PATH}\n",
                listener.local_addr().unwrap().port()
            ),
        )
        .unwrap();
        let (seen, calls) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                if refuse {
                    read_head(&mut stream);
                    let _ = stream.write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    continue;
                }
                let mut socket = tungstenite::accept(stream).unwrap();
                while let Ok(Message::Text(text)) = socket.read() {
                    let call: Value = serde_json::from_str(text.as_str()).unwrap();
                    let _ = seen.send(call.clone());
                    let session = call.get("sessionId").and_then(Value::as_str);
                    let result = match (call["method"].as_str().unwrap(), session) {
                        ("Browser.getVersion", None) => {
                            json!({ "product": "Chrome/158.0", "userAgent": agent })
                        }
                        ("Target.getTargets", None) => json!({ "targetInfos": [
                            { "targetId": "SW", "type": "service_worker", "url": "https://www.linkedin.com/sw.js" },
                            { "targetId": "MAIL", "type": "page", "url": "https://mail.example.com/" },
                            { "targetId": "LINKEDIN", "type": "page", "url": "https://www.linkedin.com/feed/" }
                        ] }),
                        ("Target.attachToTarget", None) => json!({ "sessionId": "S1" }),
                        ("Network.getCookies", Some("S1")) => json!({ "cookies": cookies }),
                        ("Target.detachFromTarget", None) => json!({}),
                        _ => {
                            let error = json!({ "id": call["id"], "error": { "code": -32601 } });
                            socket.send(Message::text(error.to_string())).unwrap();
                            continue;
                        }
                    };
                    let event = json!({ "method": "Target.targetInfoChanged", "params": {} });
                    socket.send(Message::text(event.to_string())).unwrap();
                    let reply = json!({ "id": call["id"], "result": result });
                    socket.send(Message::text(reply.to_string())).unwrap();
                }
            }
        });
        (dir, calls)
    }

    #[test]
    fn standard_directories_follow_the_os() {
        let windows = |key: &str| {
            (key == "LOCALAPPDATA").then(|| PathBuf::from("C:\\Users\\me\\AppData\\Local"))
        };
        assert_eq!(
            user_data_dir("windows", windows),
            Some(
                PathBuf::from("C:\\Users\\me\\AppData\\Local")
                    .join("Google")
                    .join("Chrome")
                    .join("User Data")
            )
        );
        let home = |key: &str| (key == "HOME").then(|| PathBuf::from("/Users/me"));
        assert_eq!(
            user_data_dir("macos", home),
            Some(PathBuf::from(
                "/Users/me/Library/Application Support/Google/Chrome"
            ))
        );
        assert_eq!(user_data_dir("windows", |_| None), None);
    }

    #[test]
    fn picks_one_unexpired_unpartitioned_pair() {
        let (li_at, jsessionid) = pick_session(&signed_in(), NOW).unwrap();
        assert_eq!(li_at, "synthetic-li-at");
        assert_eq!(jsessionid, "\"ajax:1234567890123456789\"");
        let mut cookies = signed_in();
        cookies.push(cookie("li_at", ".www.linkedin.com", "other", 5_000.0));
        assert_eq!(
            pick_session(&cookies, NOW).unwrap_err().code,
            "session_ambiguous"
        );
        let mut partitioned = cookie("li_at", ".www.linkedin.com", "other", 5_000.0);
        partitioned["partitionKey"] = json!({ "topLevelSite": "https://example.com" });
        let mut cookies = signed_in();
        cookies.push(partitioned);
        cookies.push(cookie("li_at", ".example.com", "elsewhere", 5_000.0));
        cookies.push(cookie("li_at", ".www.linkedin.com", "expired", 10.0));
        assert!(pick_session(&cookies, NOW).is_ok());
        assert_eq!(
            pick_session(&signed_in()[1..], NOW).unwrap_err().code,
            "session_missing"
        );
    }

    #[test]
    fn reads_the_session_and_user_agent_then_detaches() {
        let (dir, calls) = serve(signed_in(), AGENT, false);
        let session = read_session(dir.path(), NOW).unwrap();
        assert_eq!(session.browser, Browser::Chrome);
        assert_eq!(session.user_agent, AGENT);
        assert_eq!(session.csrf_token().unwrap(), "ajax:1234567890123456789");
        assert!(!format!("{session:?}").contains("synthetic-li-at"));
        let calls: Vec<Value> = calls.try_iter().collect();
        let methods: Vec<&str> = calls
            .iter()
            .map(|call| call["method"].as_str().unwrap())
            .collect();
        assert_eq!(
            methods,
            [
                "Browser.getVersion",
                "Target.getTargets",
                "Target.attachToTarget",
                "Network.getCookies",
                "Target.detachFromTarget"
            ]
        );
        assert_eq!(calls[2]["params"]["targetId"], "LINKEDIN");
        assert_eq!(calls[3]["sessionId"], "S1");
        assert_eq!(calls[3]["params"]["urls"], json!([COOKIE_URL]));
    }

    #[test]
    fn signed_out_odd_agent_and_denied_dialog_fail_closed() {
        let (dir, _calls) = serve(vec![], AGENT, false);
        assert_eq!(
            read_session(dir.path(), NOW).unwrap_err().code,
            "session_missing"
        );
        let (dir, _calls) = serve(signed_in(), "curl/8.0", false);
        assert_eq!(
            read_session(dir.path(), NOW).unwrap_err().code,
            "chrome_failed"
        );
        let (dir, _calls) = serve(signed_in(), AGENT, true);
        assert_eq!(
            read_session(dir.path(), NOW).unwrap_err().code,
            "chrome_refused"
        );
    }

    #[test]
    fn missing_stale_or_malformed_active_port() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!active_port_present(dir.path()));
        assert_eq!(
            read_session(dir.path(), NOW).unwrap_err().code,
            "chrome_unavailable"
        );
        let closed = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(
            dir.path().join(ACTIVE_PORT_FILE),
            format!("{closed}\n{BROWSER_PATH}\n"),
        )
        .unwrap();
        assert!(active_port_present(dir.path()));
        assert_eq!(
            read_session(dir.path(), NOW).unwrap_err().code,
            "chrome_unavailable"
        );
        for bad in [
            "9223\n/devtools/page/x",
            "0\n/devtools/browser/x",
            "9223\n/devtools/browser/../x",
            "9223",
        ] {
            std::fs::write(dir.path().join(ACTIVE_PORT_FILE), bad).unwrap();
            assert_eq!(
                read_session(dir.path(), NOW).unwrap_err().code,
                "chrome_failed",
                "{bad}"
            );
        }
    }
}
