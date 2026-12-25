// SPDX-License-Identifier: GPL-3.0-or-later
//! WebDriver BiDi, for Firefox-based browsers.
//!
//! Unlike Chromium, Firefox offers no pipe transport: BiDi is only served
//! as a WebSocket on a localhost TCP port, which other local users can
//! reach too. To keep that window small the port is picked by Firefox at
//! random (`--remote-debugging-port 0`), and the session is created right
//! after start-up; Firefox serves one BiDi session at a time, so a later
//! `session.new` from anyone else is refused.
//!
//! Firefox reports the port it picked in `WebDriverBiDiServer.json` in the
//! profile (and as `WebDriver BiDi listening on ws://…` on stderr); the file
//! is used because it needs no output parsing.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use tungstenite::{HandshakeError, Message, WebSocket};

use crate::{CallError, Incoming, OpenOptions, Page};

/// Where Firefox writes the address of its BiDi server, in the profile.
pub(crate) const SERVER_FILE: &str = "WebDriverBiDiServer.json";

/// Preferences for the fresh profile, so the page asked for is what the
/// user sees: no welcome, what's-new, default-browser or data-reporting
/// pages or bars, and no session restore of earlier tabs.
pub(crate) const USER_JS: &str = r#"// Written by OpenUbi for a throw-away sign-in profile.
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.startup.firstrunSkipsHomepage", true);
user_pref("startup.homepage_welcome_url", "");
user_pref("startup.homepage_welcome_url.additional", "");
user_pref("startup.homepage_override_url", "");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("browser.tabs.warnOnClose", false);
user_pref("datareporting.policy.dataSubmissionPolicyBypassNotification", true);
user_pref("datareporting.policy.firstRunURL", "");
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
"#;

/// The browser's command line, without the program.
pub(crate) fn arguments(options: &OpenOptions) -> Vec<String> {
    let mut args = vec![
        "--profile".to_owned(),
        options.profile_dir.display().to_string(),
        // Both, so that a running Firefox with the user's own profile is
        // neither handed the URL nor asked to open the window.
        "--new-instance".to_owned(),
        "--no-remote".to_owned(),
        "--remote-debugging-port".to_owned(),
        "0".to_owned(),
    ];
    if options.headless {
        args.push("--headless".to_owned());
    }
    args.push(options.url.clone());
    args
}

#[derive(Deserialize)]
struct ServerFile {
    ws_host: String,
    ws_port: u16,
}

/// The address in `WebDriverBiDiServer.json`. Only loopback addresses are
/// accepted: nothing else would be a browser we started.
pub(crate) fn server_address(contents: &str) -> Result<SocketAddr, String> {
    let server: ServerFile =
        serde_json::from_str(contents).map_err(|error| format!("malformed {SERVER_FILE}: {error}"))?;
    let ip = match server.ws_host.as_str() {
        "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        host => host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse()
            .map_err(|_| format!("{SERVER_FILE} names an unexpected host {host:?}"))?,
    };
    if !ip.is_loopback() || server.ws_port == 0 {
        return Err(format!("{SERVER_FILE} names an unexpected address {ip}:{}", server.ws_port));
    }
    Ok(SocketAddr::new(ip, server.ws_port))
}

pub(crate) fn encode(id: u64, method: &str, params: &Value) -> String {
    json!({ "id": id, "method": method, "params": params }).to_string()
}

pub(crate) fn decode(text: &str) -> Result<Incoming, String> {
    let mut message: Value =
        serde_json::from_str(text).map_err(|_| "malformed message from the browser".to_owned())?;
    let kind = message.get("type").and_then(Value::as_str).unwrap_or_default();
    if kind == "event" {
        return Ok(Incoming::Event);
    }
    let id = message.get("id").and_then(Value::as_u64);
    if kind == "error" {
        let error = message.get("error").and_then(Value::as_str).unwrap_or("unknown error");
        let text = match message.get("message").and_then(Value::as_str) {
            Some(detail) if !detail.is_empty() => format!("{error}: {detail}"),
            _ => error.to_owned(),
        };
        return match id {
            Some(id) => Ok(Incoming::Reply { id, outcome: Err(text) }),
            // An error with a null id answers no command: the browser could
            // not even parse one of ours.
            None => Err(text),
        };
    }
    match (id, message.get_mut("result")) {
        (Some(id), Some(result)) => Ok(Incoming::Reply {
            id,
            outcome: Ok(result.take()),
        }),
        _ => Err("message is neither a reply nor an event".to_owned()),
    }
}

#[derive(Deserialize)]
struct Tree {
    contexts: Vec<Context>,
}

#[derive(Deserialize)]
struct Context {
    context: String,
    url: String,
}

/// Top-level pages from a `browsingContext.getTree` result.
pub(crate) fn pages(result: Value) -> Result<Vec<Page>, String> {
    let tree: Tree = serde_json::from_value(result)
        .map_err(|_| "malformed browsingContext.getTree reply".to_owned())?;
    Ok(tree.contexts.into_iter().map(|context| Page { id: context.context, url: context.url }).collect())
}

/// The path of [`SERVER_FILE`] in a profile.
pub(crate) fn server_file(options: &OpenOptions) -> PathBuf {
    options.profile_dir.join(SERVER_FILE)
}

/// A WebSocket to a browser on loopback: Firefox's BiDi, or the DevTools
/// protocol of a Flatpak Chromium, which cannot be handed a pipe.
pub(crate) struct Connection {
    socket: WebSocket<TcpStream>,
    next_id: u64,
}

impl Connection {
    pub(crate) fn connect(address: SocketAddr, path: &str, timeout: Duration) -> Result<Connection, String> {
        let stream = TcpStream::connect_timeout(&address, timeout)
            .map_err(|error| format!("could not connect to {address}: {error}"))?;
        let configure = |stream: &TcpStream| -> io::Result<()> {
            stream.set_nodelay(true)?;
            stream.set_read_timeout(Some(timeout))?;
            stream.set_write_timeout(Some(timeout))
        };
        configure(&stream).map_err(|error| error.to_string())?;
        let url = format!("ws://{address}{path}");
        let (socket, _) = tungstenite::client(url.as_str(), stream).map_err(|error| match error {
            HandshakeError::Interrupted(_) => "the WebSocket handshake timed out".to_owned(),
            HandshakeError::Failure(error) => format!("the WebSocket handshake failed: {error}"),
        })?;
        Ok(Connection { socket, next_id: 1 })
    }

    pub(crate) fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, CallError> {
        let id = self.next_id;
        self.roundtrip(id, encode(id, method, &params), decode, timeout)
    }

    /// The same for the DevTools protocol, whose messages look a little different.
    pub(crate) fn call_cdp(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let id = self.next_id;
        let mut bytes = crate::cdp::encode(id, method, &params, session);
        bytes.pop(); // the pipe's NUL
        let text = String::from_utf8(bytes).map_err(|error| CallError::Failed(error.to_string()))?;
        self.roundtrip(id, text, |text| crate::cdp::decode(text.as_bytes()), timeout)
    }

    fn roundtrip(
        &mut self,
        id: u64,
        text: String,
        decode: impl Fn(&str) -> Result<Incoming, String>,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        self.next_id += 1;
        self.socket.send(Message::text(text)).map_err(socket_error)?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(CallError::TimedOut);
            }
            self.socket
                .get_ref()
                .set_read_timeout(Some(left))
                .map_err(|error| CallError::Failed(error.to_string()))?;
            let message = match self.socket.read() {
                Ok(message) => message,
                // A timed-out read; tungstenite keeps any partial frame.
                Err(tungstenite::Error::Io(error))
                    if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) =>
                {
                    continue;
                }
                Err(error) => return Err(socket_error(error)),
            };
            let text = match message {
                Message::Text(text) => text,
                Message::Close(_) => return Err(CallError::Gone),
                _ => continue,
            };
            match decode(text.as_str()).map_err(CallError::Failed)? {
                Incoming::Reply { id: reply, outcome } if reply == id => {
                    return outcome.map_err(CallError::Failed);
                }
                // Events, and late replies to commands that timed out.
                _ => {}
            }
        }
    }
}

fn socket_error(error: tungstenite::Error) -> CallError {
    use tungstenite::error::ProtocolError;
    match error {
        tungstenite::Error::ConnectionClosed
        | tungstenite::Error::AlreadyClosed
        | tungstenite::Error::Io(_)
        | tungstenite::Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => CallError::Gone,
        other => CallError::Failed(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_commands() {
        let text = encode(2, "session.new", &json!({"capabilities": {}}));
        let message: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            message,
            json!({"id": 2, "method": "session.new", "params": {"capabilities": {}}})
        );
    }

    #[test]
    fn decodes_replies_errors_and_events() {
        match decode(r#"{"type":"success","id":5,"result":{"contexts":[]}}"#).unwrap() {
            Incoming::Reply { id, outcome } => {
                assert_eq!(id, 5);
                assert_eq!(outcome.unwrap(), json!({"contexts": []}));
            }
            Incoming::Event => panic!("reply decoded as event"),
        }
        match decode(r#"{"type":"error","id":6,"error":"unknown command","message":"x.y","stacktrace":""}"#)
            .unwrap()
        {
            Incoming::Reply { id, outcome } => {
                assert_eq!(id, 6);
                assert_eq!(outcome.unwrap_err(), "unknown command: x.y");
            }
            Incoming::Event => panic!("error decoded as event"),
        }
        assert!(matches!(
            decode(r#"{"type":"event","method":"browsingContext.load","params":{}}"#).unwrap(),
            Incoming::Event
        ));
        assert_eq!(
            decode(r#"{"type":"error","id":null,"error":"invalid argument","message":""}"#).unwrap_err(),
            "invalid argument"
        );
        assert!(decode("[").is_err());
        assert!(decode(r#"{"type":"success","id":1}"#).is_err());
    }

    #[test]
    fn lists_top_level_contexts() {
        let result = json!({"contexts": [
            {"context": "a", "url": "https://example.test/login", "children": [
                {"context": "b", "url": "https://frame.test/", "children": []}
            ], "parent": null, "userContext": "default", "originalOpener": null, "clientWindow": "w"},
            {"context": "c", "url": "about:blank", "children": null, "parent": null},
        ]});
        let urls: Vec<String> = pages(result).unwrap().into_iter().map(|p| p.url).collect();
        assert_eq!(urls, ["https://example.test/login", "about:blank"]);
        assert!(pages(json!({"contexts": 1})).is_err());
    }

    #[test]
    fn reads_the_server_file() {
        assert_eq!(
            server_address(r#"{"ws_host": "127.0.0.1", "ws_port": 35029}"#).unwrap(),
            "127.0.0.1:35029".parse().unwrap()
        );
        assert_eq!(
            server_address(r#"{"ws_host": "localhost", "ws_port": 9222}"#).unwrap(),
            "127.0.0.1:9222".parse().unwrap()
        );
        assert_eq!(
            server_address(r#"{"ws_host": "[::1]", "ws_port": 9222}"#).unwrap(),
            "[::1]:9222".parse().unwrap()
        );
        assert!(server_address(r#"{"ws_host": "192.0.2.1", "ws_port": 9222}"#).is_err());
        assert!(server_address(r#"{"ws_host": "example.test", "ws_port": 9222}"#).is_err());
        assert!(server_address(r#"{"ws_host": "127.0.0.1", "ws_port": 0}"#).is_err());
        assert!(server_address("{").is_err());
    }

    #[test]
    fn builds_an_isolated_command_line() {
        let options = OpenOptions {
            url: "https://example.test/login".into(),
            profile_dir: PathBuf::from("/tmp/profile"),
            headless: false,
        };
        let args = arguments(&options);
        assert_eq!(&args[..2], ["--profile", "/tmp/profile"]);
        assert!(args.contains(&"--new-instance".to_owned()));
        assert!(args.contains(&"--no-remote".to_owned()));
        assert!(!args.contains(&"--headless".to_owned()));
        assert_eq!(args.last().unwrap(), "https://example.test/login");
    }
}
