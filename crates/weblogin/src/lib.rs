// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs a web browser with a throw-away profile, and reads what one site
//! keeps in its `localStorage`.
//!
//! The user types their password into the provider's own page in a real
//! browser; the launcher only sees the session that results. Based on
//! openbnet's `openbnet-weblogin` (Copyright (C) 2026 The openbnet
//! contributors, GPL-3.0-or-later). Flatpak browsers and reading
//! `localStorage` are additions; cookies are not read here.

mod bidi;
mod cdp;
mod detect;
mod process;

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::process::BrowserProcess;

/// Names the browser to use, overriding detection.
const BROWSER_VARIABLE: &str = "OPENUBI_BROWSER";
/// How long a browser may take from start until it answers commands.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(45);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
/// How long [`Window::close`] gives the browser to quit before killing it.
const CLOSE_GRACE: Duration = Duration::from_secs(5);
const STARTUP_POLL: Duration = Duration::from_millis(100);
/// Where Chromium writes the port and path of its debugger, in the profile.
const DEVTOOLS_FILE: &str = "DevToolsActivePort";

/// Which protocol a browser speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Chrome DevTools Protocol.
    Chromium,
    /// WebDriver BiDi.
    Firefox,
}

/// An installed browser this crate can drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    /// Name for messages, e.g. `Firefox`.
    pub name: String,
    pub family: Family,
    pub program: PathBuf,
    /// The application id when `program` is `flatpak`.
    pub flatpak: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenOptions {
    pub url: String,
    /// Directory for the browser profile. Created if missing; the caller
    /// owns it and decides when to delete it.
    pub profile_dir: PathBuf,
    /// No visible window. For tests.
    pub headless: bool,
}

/// An open page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub url: String,
}

/// A running browser with its own profile. Dropping it ends the browser.
pub struct Window {
    // Declared first so it is dropped first: the browser is killed before
    // the connection to it goes away.
    process: BrowserProcess,
    connection: Connection,
}

enum Connection {
    Pipe(cdp::Connection),
    /// DevTools over a WebSocket, for Flatpak.
    Socket(bidi::Connection),
    Bidi(bidi::Connection),
}

/// A message from the browser, in either protocol.
#[derive(Debug)]
pub(crate) enum Incoming {
    /// The answer to command `id`: its result, or the browser's error text.
    Reply { id: u64, outcome: Result<Value, String> },
    Event,
}

/// Why a command got no result.
pub(crate) enum CallError {
    Gone,
    TimedOut,
    Failed(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no supported browser was found (Chrome, Chromium, Brave, Edge, Vivaldi or Firefox)")]
    NoBrowser,
    #[error("{0} is not a supported browser (a Firefox- or Chromium-based one is needed)")]
    Unsupported(PathBuf),
    #[error("could not start {program}: {source}")]
    Launch { program: PathBuf, source: io::Error },
    #[error("the browser did not become controllable: {0}")]
    Connect(String),
    #[error("the browser window was closed")]
    Closed,
    #[error("unexpected reply from the browser: {0}")]
    Protocol(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl Browser {
    /// The browser to use: the one `OPENUBI_BROWSER` names, else a
    /// Chromium-based one (the default browser if it is one), else Firefox.
    /// Chromium goes first because it is driven over a private pipe.
    pub fn detect() -> Result<Browser, Error> {
        let path = std::env::var_os("PATH");
        let path = path.as_deref();
        if let Some(value) = std::env::var_os(BROWSER_VARIABLE).filter(|value| !value.is_empty()) {
            let program = value
                .to_str()
                .and_then(|text| detect::resolve_program(text, path))
                .unwrap_or_else(|| PathBuf::from(&value));
            return Browser::from_program(&program);
        }
        let home = std::env::var_os("HOME");
        let default = detect::default_browser(path);
        for family in [Family::Chromium, Family::Firefox] {
            let found = default
                .clone()
                .filter(|browser| browser.family == family)
                .or_else(|| detect::well_known(family, path))
                .or_else(|| detect::flatpak(family, path, home.as_deref()));
            if let Some(browser) = found {
                return Ok(browser);
            }
        }
        Err(Error::NoBrowser)
    }

    /// Classifies the browser at `program`: by its file name when that is a
    /// well-known browser, else by what `program --version` prints.
    pub fn from_program(program: &Path) -> Result<Browser, Error> {
        if !detect::is_executable_file(program) {
            return Err(Error::Launch {
                program: program.to_path_buf(),
                source: io::Error::new(io::ErrorKind::NotFound, "no executable file there"),
            });
        }
        let name = program.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        detect::classify_name(name)
            .map(|(name, family)| (name.to_owned(), family))
            .or_else(|| detect::classify_version(&detect::version_output(program)?))
            .map(|(name, family)| Browser { name, family, program: program.to_path_buf(), flatpak: None })
            .ok_or_else(|| Error::Unsupported(program.to_path_buf()))
    }

    /// Starts the browser on `options.url`, as an instance of its own with
    /// its own profile, and connects to it.
    pub fn open(&self, options: &OpenOptions) -> Result<Window, Error> {
        if options.url.starts_with('-') {
            return Err(Error::Protocol("the URL must not start with '-'".to_owned()));
        }
        // The profile will hold a login: private to the user.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&options.profile_dir)?;
        match (self.family, &self.flatpak) {
            (Family::Chromium, None) => self.open_pipe(options),
            (Family::Chromium, Some(_)) => self.open_socket(options),
            (Family::Firefox, _) => self.open_firefox(options),
        }
    }

    /// The browser's command, inside its sandbox if it has one.
    fn command(&self, options: &OpenOptions) -> Command {
        let mut command = Command::new(&self.program);
        if let Some(id) = &self.flatpak {
            command
                .arg("run")
                .arg(format!("--filesystem={}", options.profile_dir.display()))
                .arg(id);
        }
        command
    }

    fn open_pipe(&self, options: &OpenOptions) -> Result<Window, Error> {
        let (browser_reads, commands) = io::pipe()?;
        let (events, browser_writes) = io::pipe()?;
        let mut command = self.command(options);
        command.args(cdp::arguments(options));
        cdp::attach_pipe(&mut command, &browser_reads, &browser_writes);
        let process = BrowserProcess::spawn(command, &self.program)?;
        // Only the browser may hold these ends, or its exit would never
        // show up as end-of-file.
        drop((browser_reads, browser_writes));
        let mut connection = cdp::Connection::new(commands, events);
        connection
            .call(None, "Browser.getVersion", json!({}), STARTUP_TIMEOUT)
            .map_err(startup_error)?;
        Ok(Window { process, connection: Connection::Pipe(connection) })
    }

    fn open_socket(&self, options: &OpenOptions) -> Result<Window, Error> {
        let file = options.profile_dir.join(DEVTOOLS_FILE);
        remove_stale(&file)?;
        let mut command = self.command(options);
        command.args(cdp::arguments(options).into_iter().map(|arg| match arg.as_str() {
            "--remote-debugging-pipe" => "--remote-debugging-port=0".to_owned(),
            _ => arg,
        }));
        let process = BrowserProcess::spawn(command, &self.program)?;
        let (address, path) = wait_for(&process, || {
            let text = fs::read_to_string(&file).ok()?;
            let (port, path) = text.split_once('\n')?;
            let port: u16 = port.trim().parse().ok()?;
            path.starts_with('/').then(|| ((std::net::Ipv4Addr::LOCALHOST, port).into(), path.trim().to_owned()))
        })?;
        let mut connection =
            bidi::Connection::connect(address, &path, COMMAND_TIMEOUT).map_err(Error::Connect)?;
        connection
            .call_cdp(None, "Browser.getVersion", json!({}), COMMAND_TIMEOUT)
            .map_err(startup_error)?;
        Ok(Window { process, connection: Connection::Socket(connection) })
    }

    fn open_firefox(&self, options: &OpenOptions) -> Result<Window, Error> {
        fs::write(options.profile_dir.join("user.js"), bidi::USER_JS)?;
        let file = bidi::server_file(options);
        remove_stale(&file)?;
        let mut command = self.command(options);
        command.args(bidi::arguments(options));
        let process = BrowserProcess::spawn(command, &self.program)?;
        let address = wait_for(&process, || bidi::server_address(&fs::read_to_string(&file).ok()?).ok())?;
        let mut connection =
            bidi::Connection::connect(address, "/session", COMMAND_TIMEOUT).map_err(Error::Connect)?;
        connection
            .call("session.new", json!({ "capabilities": {} }), COMMAND_TIMEOUT)
            .map_err(startup_error)?;
        Ok(Window { process, connection: Connection::Bidi(connection) })
    }
}

/// A file left by an earlier run would point at a dead port.
fn remove_stale(file: &Path) -> Result<(), Error> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Asks `ready` until the browser has written down where it listens.
fn wait_for<T>(process: &BrowserProcess, ready: impl Fn() -> Option<T>) -> Result<T, Error> {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        if let Some(found) = ready() {
            return Ok(found);
        }
        if process.has_exited() {
            return Err(Error::Connect("the browser exited during start-up".to_owned()));
        }
        if Instant::now() >= deadline {
            return Err(Error::Connect(format!("no debugging port within {} s", STARTUP_TIMEOUT.as_secs())));
        }
        thread::sleep(STARTUP_POLL);
    }
}

fn startup_error(error: CallError) -> Error {
    Error::Connect(match error {
        CallError::Gone => "the browser went away during start-up".to_owned(),
        CallError::TimedOut => "the browser did not answer".to_owned(),
        CallError::Failed(message) => message,
    })
}

impl Window {
    /// The open pages. [`Error::Closed`] once the browser is gone.
    pub fn pages(&mut self) -> Result<Vec<Page>, Error> {
        if let Connection::Bidi(_) = self.connection {
            let tree = self.call(None, "browsingContext.getTree", json!({ "maxDepth": 0 }))?;
            return bidi::pages(tree).map_err(Error::Protocol);
        }
        let targets = self.call(None, "Target.getTargets", json!({}))?;
        cdp::pages(targets).map_err(Error::Protocol)
    }

    /// `localStorage[key]` as `page` sees it, `None` when unset or when the
    /// page has no storage (an error page). The value never goes into errors.
    pub fn local_storage(&mut self, page: &Page, key: &str) -> Result<Option<String>, Error> {
        let expression = format!(
            "(() => {{ try {{ return localStorage.getItem({}); }} catch {{ return null; }} }})()",
            Value::from(key)
        );
        let result = if let Connection::Bidi(_) = self.connection {
            self.call(
                None,
                "script.evaluate",
                json!({ "expression": expression, "target": { "context": page.id }, "awaitPromise": false }),
            )?
        } else {
            self.on_page(page, "Runtime.evaluate", json!({ "expression": expression, "returnByValue": true }))?
        };
        Ok(result.pointer("/result/value").and_then(Value::as_str).map(str::to_owned))
    }

    /// Sends `page` to `url`, without waiting for it to load.
    pub fn navigate(&mut self, page: &Page, url: &str) -> Result<(), Error> {
        if let Connection::Bidi(_) = self.connection {
            self.call(None, "browsingContext.navigate", json!({ "context": page.id, "url": url, "wait": "none" }))?;
        } else {
            self.on_page(page, "Page.navigate", json!({ "url": url }))?;
        }
        Ok(())
    }

    /// Closes the browser and waits for it to exit. The profile directory
    /// is left in place.
    pub fn close(mut self) -> Result<(), Error> {
        if !self.process.has_exited() {
            let method = match self.connection {
                Connection::Bidi(_) => "browser.close",
                _ => "Browser.close",
            };
            let _ = self.send(None, method, json!({}), CLOSE_GRACE);
            self.process.wait_for_exit(CLOSE_GRACE);
        }
        self.process.kill_and_reap()?;
        Ok(())
    }

    /// Runs a DevTools command on one page.
    fn on_page(&mut self, page: &Page, method: &str, params: Value) -> Result<Value, Error> {
        let attached = self.call(None, "Target.attachToTarget", json!({ "targetId": page.id, "flatten": true }))?;
        let session = attached
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Protocol("no session for the page".to_owned()))?
            .to_owned();
        let result = self.call(Some(&session), method, params);
        let _ = self.call(None, "Target.detachFromTarget", json!({ "sessionId": session }));
        result
    }

    fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value, Error> {
        if self.process.has_exited() {
            return Err(Error::Closed);
        }
        self.send(session, method, params, COMMAND_TIMEOUT).map_err(|error| match error {
            CallError::Gone => Error::Closed,
            // A browser that is shutting down may fail or drop a command.
            _ if self.process.has_exited() => Error::Closed,
            CallError::TimedOut => Error::Protocol(format!("no answer to {method}")),
            CallError::Failed(message) => Error::Protocol(format!("{method}: {message}")),
        })
    }

    fn send(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CallError> {
        match &mut self.connection {
            Connection::Pipe(connection) => connection.call(session, method, params, timeout),
            Connection::Socket(connection) => connection.call_cdp(session, method, params, timeout),
            Connection::Bidi(connection) => connection.call(method, params, timeout),
        }
    }
}
