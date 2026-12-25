// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Starkka15 (installing and launching, from Optima)

//! The commands. The interface runs downloads and games through these too,
//! as processes of their own: closing the window does not end a game, and
//! pausing a download is ending its process.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use openubi_runner::options::Options;
use std::path::{Path, PathBuf, MAIN_SEPARATOR_STR};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::store::{folder_for, Install, Installs, Settings};
use crate::{auth, config, connect, demux, games, install, launch, login, session, steam_login};

/// Exit status when the user has to sign in first.
pub const EXIT_SIGN_IN: i32 = 3;

#[derive(Parser)]
#[command(name = "openubi", version, about = "Unofficial Ubisoft Connect launcher. Without a command, `openubi` opens its window.")]
struct Cli {
    /// For programs: answers, progress and errors as one JSON object per
    /// line. Lines that do not start with `{` are only for the log.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Sign in on Ubisoft's page, in Steam's browser or an installed one.
    Login {
        /// Use Steam's browser (works in Game Mode; needs Decky Loader).
        #[arg(long, conflicts_with = "ticket")]
        steam: bool,
        /// With --steam: only announce the page's address, for a plugin that
        /// opens it in Steam itself.
        #[arg(long, requires = "steam")]
        no_open: bool,
        /// Read a `ubi_v1` ticket copied from a browser from standard input.
        #[arg(long)]
        ticket: bool,
    },
    /// Renew the session if it was not used for a while.
    Keepalive,
    /// Forget the session on this computer.
    Logout,
    /// List the account's games.
    List {
        /// The list of the last refresh, without asking Ubisoft.
        #[arg(long)]
        cached: bool,
    },
    /// The account, the official client and what is installed. Works offline.
    Status,
    /// Download, update or repair a game.
    Install {
        product_id: u32,
        /// Folder of the game itself (default: one with its name).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Check every file's contents and replace damaged ones.
        #[arg(long)]
        verify: bool,
    },
    /// Add a game that is already on disk.
    Locate { product_id: u32, path: PathBuf },
    /// Start a game through Ubisoft Connect.
    Play {
        product_id: u32,
        /// Do not ask Ubisoft's servers about the game first; the official
        /// client checks the license in any case.
        #[arg(long)]
        fast: bool,
    },
    /// For a Steam shortcut to the game's own exe, as its launch options:
    /// `openubi-cli steam ID %command%`.
    Steam {
        product_id: u32,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// The game's own exe and what to put in a Steam shortcut to it.
    Resolve { product_id: u32 },
    /// Start the game's own settings program, if it has one.
    Settings { product_id: u32 },
    /// Delete a game's files. Saves and mods in its folder stay.
    Remove { product_id: u32 },
    /// The official client, which starts the games.
    Connect {
        #[command(subcommand)]
        cmd: ConnectCmd,
    },
}

#[derive(Subcommand)]
enum ConnectCmd {
    /// Download and install it into its Proton prefix.
    Setup {
        /// Use this UbisoftConnectInstaller.exe instead of downloading it.
        #[arg(long)]
        installer: Option<PathBuf>,
    },
    /// Open its window.
    Open,
    /// Install it if needed and sign in to it.
    Signin,
    Status,
}

static JSON: AtomicBool = AtomicBool::new(false);

/// Whether a program reads along.
pub(crate) fn json() -> bool {
    JSON.load(Ordering::Relaxed)
}

/// One line for the program that reads along, if one does.
pub(crate) fn emit(value: serde_json::Value) {
    if json() {
        println!("{value}");
    }
}

/// Decky Loader is packed with PyInstaller, which points its children at its
/// own libraries: Python, umu and Steam would load those and fail.
fn leave_decky() {
    let packed = |name: &str| std::env::var(name).is_ok_and(|value| value.contains("/_MEI"));
    if packed("LD_LIBRARY_PATH") {
        // SAFETY: called first thing, before any other thread runs.
        unsafe {
            match std::env::var_os("LD_LIBRARY_PATH_ORIG") {
                Some(before) => std::env::set_var("LD_LIBRARY_PATH", before),
                None => std::env::remove_var("LD_LIBRARY_PATH"),
            }
        }
    }
}

/// Runs the command line and returns the exit status.
pub fn run() -> i32 {
    let cli = Cli::parse();
    leave_decky();
    JSON.store(cli.json, Ordering::Relaxed);
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    match runtime.block_on(dispatch(cli.cmd)) {
        Ok(()) => {
            emit(serde_json::json!({ "event": "done" }));
            0
        }
        Err(e) => {
            let sign_in = e.downcast_ref::<session::SignInNeeded>().is_some();
            emit(serde_json::json!({ "event": "error", "sign_in_needed": sign_in, "message": format!("{e:#}") }));
            eprintln!("Error: {e:#}");
            if sign_in { EXIT_SIGN_IN } else { 1 }
        }
    }
}

async fn dispatch(cmd: Cmd) -> Result<()> {
    // All games share the official client, which is closed after each of
    // them: a second one would lose it under its feet.
    let _client = match &cmd {
        Cmd::Play { .. } | Cmd::Steam { .. } | Cmd::Settings { .. } | Cmd::Connect { cmd: ConnectCmd::Setup { .. } | ConnectCmd::Open | ConnectCmd::Signin } => {
            let file = std::fs::File::create(config::data_dir()?.join("client.lock"))?;
            if file.try_lock().is_err() {
                let error = anyhow::anyhow!("a game or Ubisoft Connect is already running");
                if let Cmd::Steam { product_id, .. } = &cmd {
                    note_launch(*product_id, "ended", Some(&error));
                }
                return Err(error);
            }
            Some(file)
        }
        _ => None,
    };
    match cmd {
        Cmd::Login { steam, no_open, ticket } => {
            let session = if ticket {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                sign_in_with_ticket(&line).await?
            } else if steam {
                steam_login::run(!no_open).await?
            } else {
                login::via_browser().await?
            };
            sign_in(&session)?;
            println!("Signed in as {}", session.name_on_platform);
            Ok(())
        }
        Cmd::Keepalive => {
            let renewed = session::keep_alive().await?;
            emit(serde_json::json!({ "event": "session", "renewed": renewed }));
            Ok(())
        }
        Cmd::Logout => sign_out(),
        Cmd::List { cached } => list(cached).await,
        Cmd::Status => status(),
        Cmd::Install { product_id, path, verify } => do_install(product_id, path, verify).await,
        Cmd::Locate { product_id, path } => locate(product_id, &path).await,
        Cmd::Play { product_id, fast } => play(product_id, fast).await,
        Cmd::Steam { product_id, command } => {
            let result = steam(product_id, &command).await;
            note_launch(product_id, "ended", result.as_ref().err());
            result
        }
        Cmd::Resolve { product_id } => resolve(product_id).await,
        Cmd::Settings { product_id } => game_settings(product_id).await,
        Cmd::Remove { product_id } => {
            let (path, gone) = remove(product_id)?;
            println!("Removed the game{}", if gone { String::new() } else { format!("; other files remain in {}", path.display()) });
            Ok(())
        }
        Cmd::Connect { cmd } => match cmd {
            ConnectCmd::Setup { installer } => connect::setup_from(installer.as_deref()).await,
            ConnectCmd::Open => connect::open(),
            ConnectCmd::Signin => connect::signin().await,
            ConnectCmd::Status => connect::status(),
        },
    }
}

/// Keeps a new session, possibly another account's.
pub fn sign_in(session: &config::Auth) -> Result<()> {
    config::forget_demux_ticket();
    config::save_auth(session)
}

pub fn sign_out() -> Result<()> {
    games::Library::forget();
    config::forget_auth()
}

/// A session from a ticket the user copied: the bare ticket, or the whole
/// `Authorization` header.
pub async fn sign_in_with_ticket(text: &str) -> Result<config::Auth> {
    let text = text.trim();
    let ticket = text.split_once("t=").filter(|(before, _)| before.trim_end().ends_with("ubi_v1")).map_or(text, |(_, t)| t);
    if ticket.len() < 30 || ticket.contains(char::is_whitespace) {
        bail!("this does not look like a ubi_v1 ticket");
    }
    Ok(auth::upgrade_captured_ticket(ticket, "").await)
}

/// `installed`, `update`, `partial`, `available` or `unavailable`.
fn state(game: &games::Game, install: Option<&Install>) -> &'static str {
    match install {
        Some(i) if !i.complete => "partial",
        Some(i) if game.manifest.as_ref().is_some_and(|m| !m.eq_ignore_ascii_case(&i.manifest)) => "update",
        Some(_) => "installed",
        None if game.manifest.is_some() => "available",
        None => "unavailable",
    }
}

async fn list(cached: bool) -> Result<()> {
    let library = if cached { games::Library::cached().unwrap_or_default() } else { games::refresh().await? };
    let installs = Installs::load();
    let rows: Vec<_> = library
        .games
        .iter()
        .map(|g| {
            let install = installs.0.get(&g.product_id);
            serde_json::json!({
                "id": g.product_id, "name": g.name, "state": state(g, install),
                "cover": g.cover, "background": g.background, "logo": g.logo,
                "path": install.map(|i| &i.path),
            })
        })
        .collect();
    if json() {
        emit(serde_json::json!({ "event": "library", "account": library.account, "games": rows }));
        return Ok(());
    }
    for g in &library.games {
        println!("{:>7}  {:<50} {}", g.product_id, g.name, state(g, installs.0.get(&g.product_id)));
    }
    Ok(())
}

fn status() -> Result<()> {
    let session = config::load_auth()?.filter(|a| !a.ticket.is_empty());
    let signed_in = connect::prefix().is_ok_and(|prefix| connect::has_login(&prefix));
    let installs = Installs::load();
    if json() {
        let games: Vec<_> = installs
            .0
            .iter()
            .map(|(id, i)| serde_json::json!({ "id": id, "name": i.name, "path": i.path, "complete": i.complete }))
            .collect();
        emit(serde_json::json!({
            "event": "status", "version": env!("CARGO_PKG_VERSION"),
            "signed_in": session.is_some(), "account": session.map(|a| a.name_on_platform),
            "prefix": connect::prefix().ok(), "launch": last_launch(),
            "connect_installed": connect::is_installed(), "connect_signed_in": signed_in,
            "installs": games,
        }));
        return Ok(());
    }
    println!("account: {}", session.map_or("not signed in".into(), |a| a.name_on_platform));
    connect::status()?;
    for (id, i) in installs.0 {
        println!("{id:>7}  {}  {}{}", i.name, i.path.display(), if i.complete { "" } else { "  (not finished)" });
    }
    Ok(())
}

/// Held while a game is being changed, so that two downloads never write the
/// same files.
fn lock(product_id: u32) -> Result<std::fs::File> {
    let file = std::fs::File::create(config::data_dir()?.join(format!("game-{product_id}.lock")))?;
    if file.try_lock().is_err() {
        bail!("this game is already being downloaded or removed");
    }
    Ok(file)
}

/// An owned product from the ownership service.
async fn owned(demux: &mut demux::Demux, product_id: u32) -> Result<crate::proto::ownership::OwnedGame> {
    demux
        .owned_games()
        .await?
        .into_iter()
        .find(|g| g.product_id == product_id && g.owned.unwrap_or(false))
        .ok_or_else(|| NotOwned(product_id).into())
}

async fn do_install(product_id: u32, path: Option<PathBuf>, verify: bool) -> Result<()> {
    let _lock = lock(product_id)?;
    let settings = Settings::load();
    let (mut demux, mut ticket) = session::connect().await?;
    let game = owned(&mut demux, product_id).await?;
    let (name, exe_rel) = games::name_and_exe(game.configuration.as_deref().unwrap_or(""));
    let name = name.unwrap_or_else(|| product_id.to_string());
    let _ = config::save_launch_cache(product_id, &config::LaunchCache { exe_rel: exe_rel.unwrap_or_default(), name: name.clone() });
    let manifest = games::latest_manifest(&mut demux, game.latest_manifest, product_id).await?;

    let known = Installs::load().0.get(&product_id).cloned();
    let dir = match (path, &known) {
        (Some(path), _) => std::path::absolute(path)?,
        (None, Some(known)) => known.path.clone(),
        (None, None) => folder_for(&settings.install_root, product_id, &name),
    };
    if known.as_ref().is_some_and(|known| known.path != dir) {
        bail!("the game is already in {}; remove it first", known.unwrap().path.display());
    }
    if known.is_none() && !is_ours_or_empty(&dir) {
        bail!("{} already has other files in it", dir.display());
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let entry = |complete| Install { path: dir.clone(), name: name.clone(), manifest: manifest.clone(), complete };
    Installs::update(|i| {
        i.0.insert(product_id, entry(false));
    })?;

    // A connection can drop anywhere, not only while files come down, so the
    // whole run is repeated; what is finished is skipped.
    let mut attempt = 0;
    loop {
        let run = install::install_game(
            &mut demux, &ticket, product_id, &manifest, &name, &dir, verify && attempt == 0, false, &settings.game_language,
        );
        let Err(e) = run.await else { break };
        if e.downcast_ref::<install::Fatal>().is_some() {
            return Err(e);
        }
        attempt += 1;
        if attempt > 30 {
            return Err(e.context("the download kept failing"));
        }
        eprintln!("[install] {e:#}; trying again (attempt {attempt})");
        tokio::time::sleep(std::time::Duration::from_secs((3 * attempt).min(30))).await;
        match session::connect().await {
            Ok(new) => (demux, ticket) = new,
            Err(e) if e.downcast_ref::<session::SignInNeeded>().is_some() => return Err(e),
            Err(e) => eprintln!("[install] {e:#}"),
        }
    }
    Installs::update(|i| {
        i.0.insert(product_id, entry(true));
    })
}

/// Whether a game may be installed into `dir`: nothing there yet, or an
/// install of the same kind that is taken up again.
fn is_ours_or_empty(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => {
            entries.next().is_none()
                || [install::PENDING_MANIFEST, "uplay_install.manifest"].iter().any(|n| dir.join(n).exists())
        }
        Err(_) => !dir.exists(),
    }
}

/// Which product and version an install made by Connect, Optima or OpenUbi is.
pub fn identify(dir: &Path) -> Result<(u32, String)> {
    use prost::Message;
    let raw = std::fs::read(dir.join("uplay_install.state")).context("there is no uplay_install.state in that folder")?;
    let state = crate::proto::download_install_state::DownloadInstallState::decode(&raw[..])
        .context("uplay_install.state is damaged")?;
    let id = state.uplay_id.context("uplay_install.state does not name the game")?;
    Ok((id, state.manifest_sha1.unwrap_or_default().to_lowercase()))
}

async fn locate(product_id: u32, path: &Path) -> Result<()> {
    let _lock = lock(product_id)?;
    let path = path.canonicalize().with_context(|| format!("{} does not exist", path.display()))?;
    let (found, manifest) = identify(&path)?;
    if found != product_id {
        bail!("the folder holds product {found}, not {product_id}");
    }
    let name = games::Library::cached()
        .and_then(|l| l.games.into_iter().find(|g| g.product_id == product_id))
        .map_or_else(|| product_id.to_string(), |g| g.name);
    println!("Found {name} in {}", path.display());
    Installs::update(|i| {
        i.0.insert(product_id, Install { path, name, manifest, complete: true });
    })
}

/// Deletes an installed game. Returns its folder and whether that is gone.
pub fn remove(product_id: u32) -> Result<(PathBuf, bool)> {
    let _lock = lock(product_id)?;
    let game = Installs::load().0.remove(&product_id).context("the game is not installed")?;
    let gone = if !game.path.exists() {
        true
    } else if std::fs::read_dir(&game.path)?.next().is_none() {
        std::fs::remove_dir(&game.path).is_ok()
    } else {
        install::remove_game(&game.path)?
    };
    Installs::update(|i| {
        i.0.remove(&product_id);
    })?;
    Ok((game.path, gone))
}

fn installed(product_id: u32) -> Result<Install> {
    let game = Installs::load().0.remove(&product_id).context("the game is not installed")?;
    if !game.complete {
        bail!("the download of {} is not finished", game.name);
    }
    if !game.path.is_dir() {
        bail!("{} is gone", game.path.display());
    }
    Ok(game)
}

/// Ubisoft's live answer that this account does not own the product. Unlike a
/// network failure, it must not fall back to the offline launch cache.
#[derive(Debug)]
struct NotOwned(u32);

impl std::fmt::Display for NotOwned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "this account does not own product {}", self.0)
    }
}

impl std::error::Error for NotOwned {}

async fn configuration(product_id: u32) -> Result<String> {
    let (mut demux, _) = session::connect().await?;
    Ok(owned(&mut demux, product_id).await?.configuration.unwrap_or_default())
}

/// The game's own program.
async fn game_exe(product_id: u32, game: &Install, fast: bool) -> Result<PathBuf> {
    let dir = &game.path;
    // Ownership is Connect's call when it starts the game; this is a quick
    // refusal for a definite "not owned", and tells which exe to follow.
    // Offline, the answer from the last launch serves.
    let known = || config::load_launch_cache(product_id).ok().flatten().map(|c| c.exe_rel).unwrap_or_default();
    let exe_rel = match if fast { None } else { Some(configuration(product_id).await) } {
        None => known(),
        Some(Ok(text)) => {
            // Some games (Watch_Dogs) list no exe: the folder is searched.
            let exe_rel = games::name_and_exe(&text).1.unwrap_or_default();
            let _ = config::save_launch_cache(product_id, &config::LaunchCache { exe_rel: exe_rel.clone(), name: game.name.clone() });
            exe_rel
        }
        Some(Err(e)) if e.downcast_ref::<NotOwned>().is_some() => return Err(e),
        Some(Err(e)) => {
            println!("[launch] Ubisoft cannot be asked ({e:#}); going by the last launch");
            known()
        }
    };
    let mut exe = dir.join(exe_rel.replace('\\', MAIN_SEPARATOR_STR));
    if exe_rel.trim().is_empty() || !exe.is_file() {
        let base = Path::new(&exe).file_name().filter(|_| !exe_rel.trim().is_empty()).map(|f| f.to_owned());
        exe = base
            .and_then(|base| games::find_exe_in(dir, &base))
            .or_else(|| games::find_main_exe(dir))
            .with_context(|| format!("no game program in {}; try checking its files", dir.display()))?;
    }
    Ok(exe)
}

fn last_launch() -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(config::data_dir().ok()?.join("launch.json")).ok()?).ok()
}

/// Told to a plugin through a file, since a game's launch has no other way to
/// reach it.
fn note_launch(product_id: u32, phase: &str, error: Option<&anyhow::Error>) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let note = serde_json::json!({ "id": product_id, "phase": phase, "at": at, "error": error.map(|e| format!("{e:#}")) });
    if let Ok(dir) = config::data_dir() {
        let _ = config::write_private(&dir.join("launch.json"), &note.to_string());
    }
}

async fn steam(product_id: u32, command: &[String]) -> Result<()> {
    let command = connect::SteamCommand::parse(command)?;
    let game = installed(product_id)?;
    let exe = game_exe(product_id, &game, true).await?;
    note_launch(product_id, if connect::is_installed() { "starting" } else { "first_setup" }, None);
    let mut placed = launch::Deployment::begin(&game.path);
    launch::clean_legacy_shims(&game.path);
    let result = match launch::deploy_eax(&mut placed, exe.parent().unwrap_or(&game.path), &exe) {
        Ok(()) => connect::launch_from_steam(product_id, &game.path, &exe, &command).await,
        Err(e) => Err(e),
    };
    placed.restore();
    result
}

async fn resolve(product_id: u32) -> Result<()> {
    let game = installed(product_id)?;
    let known = config::load_launch_cache(product_id).ok().flatten().is_some();
    let exe = game_exe(product_id, &game, known).await?;
    let start_dir = exe.parent().unwrap_or(&game.path);
    if json() {
        emit(serde_json::json!({ "event": "resolved", "id": product_id, "name": game.name, "exe": exe, "start_dir": start_dir }));
    } else {
        println!("{}", exe.display());
    }
    Ok(())
}

async fn play(product_id: u32, fast: bool) -> Result<()> {
    let game = installed(product_id)?;
    let dir = &game.path;
    let line = Settings::load().launch_options.remove(&product_id).unwrap_or_default();
    let options = Options::parse(&line)?;

    let exe = game_exe(product_id, &game, fast).await?;
    println!("[launch] {}: {}", game.name, exe.display());
    emit(serde_json::json!({ "event": "starting", "id": product_id, "name": game.name }));
    connect::setup().await?;
    with_eax(dir, &exe, || connect::launch_game(product_id, dir, &exe, &options))
}

/// Runs `start` with the EAX audio shim beside `exe` if it needs one, and
/// takes that out again afterwards.
fn with_eax(dir: &Path, exe: &Path, start: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut placed = launch::Deployment::begin(dir);
    launch::clean_legacy_shims(dir);
    let result = launch::deploy_eax(&mut placed, exe.parent().unwrap_or(dir), exe).and_then(|()| start());
    placed.restore();
    result
}

async fn game_settings(product_id: u32) -> Result<()> {
    let game = installed(product_id)?;
    let dir = &game.path;
    let named = configuration(product_id).await.ok().and_then(|text| games::find_settings_exe(&text));
    let exe = named
        .and_then(|rel| games::find_exe_in(dir, Path::new(&rel.replace('\\', "/")).file_name()?))
        .or_else(|| games::find_settings_exe_on_disk(dir))
        .context("this game has no settings program of its own")?;
    with_eax(dir, &exe, || connect::run_tool(product_id, dir, &exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_peoples_folders_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_ours_or_empty(dir.path()));
        assert!(is_ours_or_empty(&dir.path().join("new")));
        std::fs::write(dir.path().join("notes.txt"), "mine").unwrap();
        assert!(!is_ours_or_empty(dir.path()));
        std::fs::write(dir.path().join(install::PENDING_MANIFEST), "").unwrap();
        assert!(is_ours_or_empty(dir.path()));
    }
}
