//! Read the LinkedIn session from the resident Chrome over the DevTools protocol,
//! the browser fabcli, sfabcli, mixamocli, spliceclaw and robcli share.
//!
//! The resident Chrome runs with `--remote-debugging-port` (default 9223) and its
//! own `--user-data-dir`. linkclaw reads its User-Agent from `/json/version`, lists
//! tabs at `/json/list`, opens one tab's socket on the same loopback endpoint, and
//! asks it for the https://www.linkedin.com/ cookies. Chrome keeps its own cookie
//! encryption: no Chrome file is opened or copied, and nothing is saved.

use std::collections::BTreeSet;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use reqwest::Url;
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use crate::error::AppError;
use crate::firefox::{Browser, Secret, Session};

/// The resident-Chrome port fabcli, sfabcli, mixamocli, spliceclaw and robcli share.
pub(crate) const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:9223";
pub(crate) const ENDPOINT_ENV: &str = "LINKCLAW_CDP";
/// Opened by `linkclaw auth open` for a manual sign-in.
pub(crate) const SIGN_IN_URL: &str = "https://www.linkedin.com/login";
const COOKIE_URL: &str = "https://www.linkedin.com/";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BODY: u64 = 1 << 20;
const MAX_MESSAGES: usize = 256;
const CALL_ID: u64 = 1;

/// A validated loopback DevTools address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    /// As written in a URL: `127.0.0.1`, `localhost`, or `[::1]`.
    host: String,
    port: u16,
}

impl Endpoint {
    /// Accept `http://<loopback>:<port>` with no path, query, or credentials.
    pub fn parse(text: &str) -> Option<Self> {
        let url = Url::parse(text.trim()).ok()?;
        if url.scheme() != "http"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !matches!(url.path(), "" | "/")
        {
            return None;
        }
        let host = url.host_str()?;
        let host = if host.eq_ignore_ascii_case("localhost") {
            "localhost".to_owned()
        } else {
            let ip: IpAddr = host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse()
                .ok()?;
            if !ip.is_loopback() {
                return None;
            }
            match ip {
                IpAddr::V4(ip) => ip.to_string(),
                IpAddr::V6(ip) => format!("[{ip}]"),
            }
        };
        Some(Self {
            host,
            port: url.port_or_known_default()?,
        })
    }

    pub fn url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    fn socket_addrs(&self) -> Vec<SocketAddr> {
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        (host, self.port)
            .to_socket_addrs()
            .map(|addrs| addrs.filter(|addr| addr.ip().is_loopback()).collect())
            .unwrap_or_default()
    }
}

/// `LINKCLAW_CDP` (a loopback `http://` address), else `http://127.0.0.1:9223`.
pub(crate) fn endpoint(configured: Option<&str>) -> Result<Endpoint, AppError> {
    let text = configured
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(DEFAULT_ENDPOINT);
    Endpoint::parse(text).ok_or_else(|| {
        AppError::new(
            "chrome_endpoint_invalid",
            "LINKCLAW_CDP must be a loopback http address such as http://127.0.0.1:9223.",
            "Fix or unset LINKCLAW_CDP.",
        )
    })
}

fn unavailable() -> AppError {
    AppError::new(
        "chrome_unavailable",
        "The resident Chrome is not reachable over the DevTools protocol.",
        "Start Chrome with --remote-debugging-port=9223 and its own --user-data-dir (the browser fabcli uses) and sign in there with linkclaw auth open, or select Firefox with --browser firefox. Set LINKCLAW_CDP for another loopback port.",
    )
}

fn failed() -> AppError {
    AppError::new(
        "chrome_failed",
        "The resident Chrome did not answer the session request.",
        "Check that the endpoint is a Chrome DevTools port. Do not retry in a loop.",
    )
}

fn no_page() -> AppError {
    AppError::new(
        "chrome_no_page",
        "The resident Chrome has no open tab to ask for the LinkedIn session.",
        "Open any tab in that Chrome, or run linkclaw auth open.",
    )
}

fn http() -> Result<Client, AppError> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TIMEOUT)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| unavailable())
}

fn body_json(response: Response) -> Result<Value, AppError> {
    if !response.status().is_success() {
        return Err(failed());
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_BODY + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failed())?;
    if bytes.len() as u64 > MAX_BODY {
        return Err(failed());
    }
    serde_json::from_slice(&bytes).map_err(|_| failed())
}

fn get_json(endpoint: &Endpoint, path: &str) -> Result<Value, AppError> {
    let response = http()?
        .get(format!("{}{path}", endpoint.url()))
        .send()
        .map_err(|_| unavailable())?;
    body_json(response)
}

/// Chrome's own User-Agent, so LinkedIn sees the browser that holds the session.
fn user_agent(version: &Value) -> Option<String> {
    let agent = version.get("User-Agent").and_then(Value::as_str)?;
    (agent.starts_with("Mozilla/5.0 ")
        && agent.contains("Chrome/")
        && agent.len() <= 512
        && agent.bytes().all(|byte| (0x20..0x7f).contains(&byte)))
    .then(|| agent.to_owned())
}

#[derive(Deserialize)]
struct ListedPage {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    ws_url: String,
}

fn on_linkedin(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| host == "linkedin.com" || host.ends_with(".linkedin.com"))
}

/// Any page answers for any URL. A linkedin.com tab is preferred when one is open.
fn pick_page(pages: &[ListedPage]) -> Option<&ListedPage> {
    let pages: Vec<&ListedPage> = pages
        .iter()
        .filter(|page| page.kind == "page" && !page.ws_url.is_empty())
        .collect();
    pages
        .iter()
        .find(|page| on_linkedin(&page.url))
        .or_else(|| pages.first())
        .copied()
}

/// The page socket must stay on the endpoint's own host and port.
fn socket_url(endpoint: &Endpoint, ws_url: &str) -> Option<String> {
    let url = Url::parse(ws_url).ok()?;
    let same_host = url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case(&endpoint.host));
    (url.scheme() == "ws"
        && same_host
        && url.port_or_known_default() == Some(endpoint.port)
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.to_string())
}

fn connect(endpoint: &Endpoint, ws_url: &str) -> Result<WebSocket<TcpStream>, AppError> {
    let stream = endpoint
        .socket_addrs()
        .iter()
        .find_map(|addr| TcpStream::connect_timeout(addr, CONNECT_TIMEOUT).ok())
        .ok_or_else(unavailable)?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)))
        .map_err(|_| failed())?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_BODY as usize))
        .max_frame_size(Some(MAX_BODY as usize));
    let (socket, _) = tungstenite::client::client_with_config(ws_url, stream, Some(config))
        .map_err(|_| failed())?;
    Ok(socket)
}

/// One `Network.getCookies` call for https://www.linkedin.com/. Events are skipped.
fn linkedin_cookies(socket: &mut WebSocket<TcpStream>) -> Result<Vec<Value>, AppError> {
    let request = json!({
        "id": CALL_ID,
        "method": "Network.getCookies",
        "params": { "urls": [COOKIE_URL] }
    });
    socket
        .send(Message::text(request.to_string()))
        .map_err(|_| failed())?;
    for _ in 0..MAX_MESSAGES {
        let text = match socket.read().map_err(|_| failed())? {
            Message::Text(text) => text,
            Message::Close(_) => return Err(failed()),
            _ => continue,
        };
        let mut message: Value = serde_json::from_str(text.as_str()).map_err(|_| failed())?;
        if message.get("id").and_then(Value::as_u64) != Some(CALL_ID) {
            continue;
        }
        if message.get("error").is_some() {
            return Err(failed());
        }
        return match message["result"]["cookies"].take() {
            Value::Array(cookies) => Ok(cookies),
            _ => Err(failed()),
        };
    }
    Err(failed())
}

/// The single unexpired, unpartitioned value of `name` on www.linkedin.com.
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
            "No unique unexpired LinkedIn session was found in the resident Chrome.",
            "Run linkclaw auth open and sign in to LinkedIn in that Chrome. Partitioned cookies are not selected.",
        ));
    }
    Ok((li_at.pop_first().unwrap(), jsessionid.pop_first().unwrap()))
}

pub(crate) fn read_session(endpoint: &Endpoint, now_seconds: u64) -> Result<Session, AppError> {
    let agent = user_agent(&get_json(endpoint, "/json/version")?).ok_or_else(failed)?;
    let pages: Vec<ListedPage> =
        serde_json::from_value(get_json(endpoint, "/json/list")?).map_err(|_| failed())?;
    let page = pick_page(&pages).ok_or_else(no_page)?;
    let ws_url = socket_url(endpoint, &page.ws_url).ok_or_else(failed)?;
    let mut socket = connect(endpoint, &ws_url)?;
    let cookies = linkedin_cookies(&mut socket);
    let _ = socket.close(None);
    let (li_at, jsessionid) = pick_session(&cookies?, now_seconds)?;
    Ok(Session {
        browser: Browser::Chrome,
        location: endpoint.url(),
        li_at: Secret::new(li_at)?,
        jsessionid: Secret::new(jsessionid)?,
        user_agent: agent,
    })
}

/// Open the LinkedIn login page in a new tab of the resident Chrome. Nothing is read.
pub(crate) fn open_sign_in(endpoint: &Endpoint) -> Result<(), AppError> {
    let response = http()?
        .put(format!("{}/json/new?{SIGN_IN_URL}", endpoint.url()))
        .send()
        .map_err(|_| unavailable())?;
    let target = body_json(response)?;
    if target.get("id").and_then(Value::as_str).is_none() {
        return Err(failed());
    }
    Ok(())
}

/// For `doctor`: whether the endpoint answers, and the browser version string. No cookie is requested.
pub(crate) fn probe(endpoint: &Endpoint) -> Value {
    match get_json(endpoint, "/json/version") {
        Ok(version) => json!({
            "reachable": true,
            "browser": version.get("Browser").and_then(Value::as_str)
        }),
        Err(_) => json!({ "reachable": false }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    use super::*;

    const NOW: u64 = 1_000;
    pub(crate) const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

    pub(crate) fn cookie(name: &str, domain: &str, value: &str, expires: f64) -> Value {
        json!({
            "name": name,
            "domain": domain,
            "path": "/",
            "value": value,
            "expires": expires,
            "session": expires < 0.0
        })
    }

    pub(crate) fn signed_in() -> Vec<Value> {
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

    fn read_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
            head.push(byte[0]);
        }
        String::from_utf8_lossy(&head).into_owned()
    }

    fn respond(stream: &mut TcpStream, status: &str, body: &Value) {
        let body = body.to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    pub(crate) struct Fake {
        pub cookies: Vec<Value>,
        /// Host and port written into webSocketDebuggerUrl. None uses the fake itself.
        pub ws_host: Option<String>,
        pub pages: bool,
        pub agent: &'static str,
    }

    impl Fake {
        pub fn with(cookies: Vec<Value>) -> Self {
            Self {
                cookies,
                ws_host: None,
                pages: true,
                agent: AGENT,
            }
        }
    }

    /// A fake resident Chrome. Request lines and CDP calls are sent back to the test.
    pub(crate) fn serve(fake: Fake) -> (Endpoint, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let ws_host = fake.ws_host.unwrap_or_else(|| format!("127.0.0.1:{port}"));
        let (seen, requests) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut peek = [0u8; 16];
                let mut read = 0;
                for _ in 0..200 {
                    read = stream.peek(&mut peek).unwrap_or(0);
                    if read == peek.len() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                if peek[..read].starts_with(b"GET /devtools/") {
                    let mut socket = tungstenite::accept(stream).unwrap();
                    let call = socket.read().unwrap().into_text().unwrap();
                    let _ = seen.send(call.as_str().to_owned());
                    let id = serde_json::from_str::<Value>(call.as_str()).unwrap()["id"].clone();
                    let event = json!({ "method": "Network.dataReceived", "params": {} });
                    socket.send(Message::text(event.to_string())).unwrap();
                    let reply = json!({ "id": id, "result": { "cookies": fake.cookies } });
                    socket.send(Message::text(reply.to_string())).unwrap();
                    let _ = socket.read();
                    continue;
                }
                let head = read_head(&mut stream);
                let line = head.lines().next().unwrap_or_default().to_owned();
                let _ = seen.send(line.clone());
                if line.starts_with("GET /json/version ") {
                    respond(
                        &mut stream,
                        "200 OK",
                        &json!({ "Browser": "Chrome/158.0", "User-Agent": fake.agent }),
                    );
                } else if line.starts_with("GET /json/list ") {
                    let mut pages = vec![json!({
                        "type": "service_worker",
                        "url": "https://www.linkedin.com/sw.js",
                        "webSocketDebuggerUrl": format!("ws://{ws_host}/devtools/page/SW")
                    })];
                    if fake.pages {
                        pages.push(json!({
                            "type": "page",
                            "url": "https://www.fab.com/",
                            "webSocketDebuggerUrl": format!("ws://{ws_host}/devtools/page/FAB")
                        }));
                    }
                    respond(&mut stream, "200 OK", &json!(pages));
                } else if line.starts_with("PUT /json/new?") {
                    respond(&mut stream, "200 OK", &json!({ "id": "NEW" }));
                } else {
                    respond(&mut stream, "404 Not Found", &json!({}));
                }
            }
        });
        let endpoint = Endpoint::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        (endpoint, requests)
    }

    pub(crate) fn closed_endpoint() -> Endpoint {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        Endpoint::parse(&format!("http://127.0.0.1:{port}")).unwrap()
    }

    #[test]
    fn endpoint_accepts_loopback_http_only() {
        for good in [
            "http://127.0.0.1:9223",
            "http://127.0.0.1:9223/",
            " http://localhost:9222 ",
            "http://[::1]:9223",
        ] {
            assert!(Endpoint::parse(good).is_some(), "{good}");
        }
        for bad in [
            "https://127.0.0.1:9223",
            "http://192.168.1.10:9223",
            "http://example.com:9223",
            "http://127.0.0.1:9223/json",
            "http://user:pw@127.0.0.1:9223",
            "ws://127.0.0.1:9223",
            "127.0.0.1:9223",
        ] {
            assert!(Endpoint::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(endpoint(None).unwrap().url(), DEFAULT_ENDPOINT);
        assert_eq!(
            endpoint(Some("http://localhost:9333")).unwrap().url(),
            "http://localhost:9333"
        );
        assert_eq!(
            endpoint(Some("http://10.0.0.5:9223")).unwrap_err().code,
            "chrome_endpoint_invalid"
        );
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
    fn reads_the_session_and_chrome_user_agent() {
        let (endpoint, requests) = serve(Fake::with(signed_in()));
        let session = read_session(&endpoint, NOW).unwrap();
        assert_eq!(session.browser, Browser::Chrome);
        assert_eq!(session.location, endpoint.url());
        assert_eq!(session.user_agent, AGENT);
        assert_eq!(session.csrf_token().unwrap(), "ajax:1234567890123456789");
        assert!(!format!("{session:?}").contains("synthetic-li-at"));
        assert_eq!(requests.recv().unwrap(), "GET /json/version HTTP/1.1");
        assert_eq!(requests.recv().unwrap(), "GET /json/list HTTP/1.1");
        let call: Value = serde_json::from_str(&requests.recv().unwrap()).unwrap();
        assert_eq!(call["method"], "Network.getCookies");
        assert_eq!(call["params"]["urls"], json!([COOKIE_URL]));
    }

    #[test]
    fn odd_user_agent_page_and_socket_fail_closed() {
        let mut fake = Fake::with(signed_in());
        fake.agent = "curl/8.0";
        let (endpoint, _requests) = serve(fake);
        assert_eq!(
            read_session(&endpoint, NOW).unwrap_err().code,
            "chrome_failed"
        );

        let mut fake = Fake::with(signed_in());
        fake.ws_host = Some("evil.example:80".to_owned());
        let (endpoint, _requests) = serve(fake);
        assert_eq!(
            read_session(&endpoint, NOW).unwrap_err().code,
            "chrome_failed"
        );

        let mut fake = Fake::with(signed_in());
        fake.pages = false;
        let (endpoint, _requests) = serve(fake);
        assert_eq!(
            read_session(&endpoint, NOW).unwrap_err().code,
            "chrome_no_page"
        );

        let (endpoint, _requests) = serve(Fake::with(vec![]));
        assert_eq!(
            read_session(&endpoint, NOW).unwrap_err().code,
            "session_missing"
        );
    }

    #[test]
    fn closed_port_is_unavailable() {
        let endpoint = closed_endpoint();
        assert_eq!(
            read_session(&endpoint, NOW).unwrap_err().code,
            "chrome_unavailable"
        );
        assert_eq!(
            open_sign_in(&endpoint).unwrap_err().code,
            "chrome_unavailable"
        );
        assert_eq!(probe(&endpoint)["reachable"], false);
    }

    #[test]
    fn open_and_probe_use_the_http_side() {
        let (endpoint, requests) = serve(Fake::with(vec![]));
        open_sign_in(&endpoint).unwrap();
        assert_eq!(
            requests.recv().unwrap(),
            format!("PUT /json/new?{SIGN_IN_URL} HTTP/1.1")
        );
        let report = probe(&endpoint);
        assert_eq!(report["reachable"], true);
        assert_eq!(report["browser"], "Chrome/158.0");
    }
}
