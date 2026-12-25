// SPDX-License-Identifier: GPL-3.0-or-later
//! Chrome DevTools Protocol over `--remote-debugging-pipe`.
//!
//! The browser reads commands from file descriptor 3 and writes replies and
//! events to descriptor 4, each message a JSON object followed by a NUL
//! byte. The pipe is used instead of `--remote-debugging-port` because a
//! debugging port on localhost accepts connections from every local user,
//! and this browser holds a login; a pipe is reachable only by the
//! process that created it.

use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{CallError, Incoming, OpenOptions, Page};

/// The descriptors `--remote-debugging-pipe` uses.
const COMMAND_FD: RawFd = 3;
const EVENT_FD: RawFd = 4;

/// The browser's command line, without the program.
pub(crate) fn arguments(options: &OpenOptions) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", options.profile_dir.display()),
        "--remote-debugging-pipe".to_owned(),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        // The desktop keyring would otherwise be asked (and may prompt) for
        // a key for this throw-away profile; its files are private (0700)
        // and short-lived anyway.
        "--password-store=basic".to_owned(),
        "--new-window".to_owned(),
    ];
    if options.headless {
        args.push("--headless=new".to_owned());
    }
    args.push(options.url.clone());
    args
}

/// Makes the child see `read` as descriptor 3 and `write` as descriptor 4.
pub(crate) fn attach_pipe(command: &mut Command, read: &PipeReader, write: &PipeWriter) {
    let (read, write) = (read.as_raw_fd(), write.as_raw_fd());
    // SAFETY: the closure runs in the forked child just before exec. It only
    // calls fcntl and dup2, which are async-signal-safe, and allocates
    // nothing. The descriptors stay open in the parent until after spawn.
    unsafe {
        command.pre_exec(move || {
            // Copied above 4 first, so that neither dup2 below can overwrite
            // the other end when it happens to be descriptor 3 or 4. The
            // copies are close-on-exec; the dup2 targets are not.
            let read = check(libc::fcntl(read, libc::F_DUPFD_CLOEXEC, 10))?;
            let write = check(libc::fcntl(write, libc::F_DUPFD_CLOEXEC, 10))?;
            check(libc::dup2(read, COMMAND_FD))?;
            check(libc::dup2(write, EVENT_FD))?;
            Ok(())
        });
    }
}

fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

pub(crate) fn encode(id: u64, method: &str, params: &Value, session: Option<&str>) -> Vec<u8> {
    let mut message = json!({ "id": id, "method": method, "params": params });
    if let Some(session) = session {
        message["sessionId"] = session.into();
    }
    let mut bytes = message.to_string().into_bytes();
    bytes.push(0);
    bytes
}

pub(crate) fn decode(frame: &[u8]) -> Result<Incoming, String> {
    let mut message: Value =
        serde_json::from_slice(frame).map_err(|_| "malformed message from the browser".to_owned())?;
    // Events carry a method and no id.
    let Some(id) = message.get("id") else {
        return Ok(Incoming::Event);
    };
    let id = id.as_u64().ok_or("reply with a malformed id")?;
    if let Some(error) = message.get("error") {
        let text = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Ok(Incoming::Reply {
            id,
            outcome: Err(text.to_owned()),
        });
    }
    match message.get_mut("result") {
        Some(result) => Ok(Incoming::Reply {
            id,
            outcome: Ok(result.take()),
        }),
        None => Err("reply without a result".to_owned()),
    }
}

/// Splits the byte stream from the browser into NUL-terminated messages.
#[derive(Default)]
pub(crate) struct Framer {
    pending: Vec<u8>,
}

impl Framer {
    /// The messages `data` completes; an unfinished tail is kept for the
    /// next call.
    pub(crate) fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        let mut rest = data;
        while let Some(end) = rest.iter().position(|&byte| byte == 0) {
            self.pending.extend_from_slice(&rest[..end]);
            let frame = std::mem::take(&mut self.pending);
            if !frame.is_empty() {
                frames.push(frame);
            }
            rest = &rest[end + 1..];
        }
        self.pending.extend_from_slice(rest);
        frames
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Targets {
    target_infos: Vec<TargetInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TargetInfo {
    target_id: String,
    #[serde(rename = "type")]
    kind: String,
    url: String,
}

/// Open pages from a `Target.getTargets` result.
pub(crate) fn pages(result: Value) -> Result<Vec<Page>, String> {
    let targets: Targets = serde_json::from_value(result)
        .map_err(|_| "malformed Target.getTargets reply".to_owned())?;
    Ok(targets
        .target_infos
        .into_iter()
        .filter(|target| target.kind == "page")
        .map(|target| Page { id: target.target_id, url: target.url })
        .collect())
}

/// The parent's ends of the debugging pipe.
pub(crate) struct Connection {
    commands: PipeWriter,
    /// Complete messages, read by a thread; disconnected once the browser
    /// closes its end.
    messages: Receiver<Vec<u8>>,
    next_id: u64,
}

impl Connection {
    pub(crate) fn new(commands: PipeWriter, mut events: PipeReader) -> Connection {
        let (sender, messages) = mpsc::channel();
        // A thread rather than non-blocking reads, so a wait for a reply can
        // simply time out on the channel.
        thread::spawn(move || {
            let mut framer = Framer::default();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let read = match events.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(read) => read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                };
                for frame in framer.push(&buffer[..read]) {
                    if sender.send(frame).is_err() {
                        return;
                    }
                }
            }
        });
        Connection {
            commands,
            messages,
            next_id: 1,
        }
    }

    pub(crate) fn call(&mut self, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, CallError> {
        let id = self.next_id;
        self.next_id += 1;
        self.commands
            .write_all(&encode(id, method, &params, session))
            .map_err(|error| match error.kind() {
                io::ErrorKind::BrokenPipe => CallError::Gone,
                _ => CallError::Failed(error.to_string()),
            })?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = match self.messages.recv_timeout(left) {
                Ok(frame) => frame,
                Err(RecvTimeoutError::Timeout) => return Err(CallError::TimedOut),
                Err(RecvTimeoutError::Disconnected) => return Err(CallError::Gone),
            };
            match decode(&frame).map_err(CallError::Failed)? {
                Incoming::Reply { id: reply, outcome } if reply == id => {
                    return outcome.map_err(CallError::Failed);
                }
                // Events, and late replies to commands that timed out.
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn encodes_commands_with_a_terminating_nul() {
        let bytes = encode(7, "Target.getTargets", &json!({}), None);
        assert_eq!(bytes.last(), Some(&0));
        let message: Value = serde_json::from_slice(&bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(message, json!({"id": 7, "method": "Target.getTargets", "params": {}}));
    }

    #[test]
    fn decodes_replies_errors_and_events() {
        match decode(br#"{"id":3,"result":{"a":1}}"#).unwrap() {
            Incoming::Reply { id, outcome } => {
                assert_eq!(id, 3);
                assert_eq!(outcome.unwrap(), json!({"a": 1}));
            }
            Incoming::Event => panic!("reply decoded as event"),
        }
        match decode(br#"{"id":4,"error":{"code":-32601,"message":"'X.y' wasn't found"}}"#).unwrap() {
            Incoming::Reply { id, outcome } => {
                assert_eq!(id, 4);
                assert_eq!(outcome.unwrap_err(), "'X.y' wasn't found");
            }
            Incoming::Event => panic!("error decoded as event"),
        }
        assert!(matches!(
            decode(br#"{"method":"Target.targetCreated","params":{}}"#).unwrap(),
            Incoming::Event
        ));
        assert!(decode(b"{not json").is_err());
        assert!(decode(br#"{"id":"x","result":{}}"#).is_err());
        assert!(decode(br#"{"id":1}"#).is_err());
    }

    #[test]
    fn frames_split_on_nul_across_reads() {
        let mut framer = Framer::default();
        assert!(framer.push(b"{\"id\":1,").is_empty());
        assert_eq!(framer.push(b"\"result\":{}}\0{\"a\""), [b"{\"id\":1,\"result\":{}}".to_vec()]);
        assert_eq!(framer.push(b":1}\0{\"b\":2}\0\0{\"c\":3}\0"), [
            b"{\"a\":1}".to_vec(),
            b"{\"b\":2}".to_vec(),
            b"{\"c\":3}".to_vec(),
        ]);
        assert!(framer.push(b"").is_empty());
        assert_eq!(framer.push(b"x\0"), [b"x".to_vec()]);
    }

    #[test]
    fn lists_only_pages() {
        let result = json!({"targetInfos": [
            {"targetId": "A", "type": "page", "title": "", "url": "https://example.test/a", "attached": false},
            {"targetId": "B", "type": "service_worker", "title": "", "url": "https://example.test/sw.js", "attached": false},
            {"targetId": "C", "type": "page", "title": "", "url": "about:blank", "attached": true, "canAccessOpener": false},
            {"targetId": "D", "type": "browser", "title": "", "url": "", "attached": true},
        ]});
        let pages = pages(result).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!((pages[0].id.as_str(), pages[0].url.as_str()), ("A", "https://example.test/a"));
    }

    #[test]
    fn builds_an_isolated_command_line() {
        let options = OpenOptions {
            url: "https://example.test/login".into(),
            profile_dir: PathBuf::from("/tmp/profile"),
            headless: true,
        };
        let args = arguments(&options);
        assert_eq!(args[0], "--user-data-dir=/tmp/profile");
        assert!(args.contains(&"--remote-debugging-pipe".to_owned()));
        assert!(args.contains(&"--headless=new".to_owned()));
        assert_eq!(args.last().unwrap(), "https://example.test/login");
        assert!(!args.iter().any(|arg| arg.starts_with("--remote-debugging-port")));
    }
}
