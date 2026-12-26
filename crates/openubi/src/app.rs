// SPDX-License-Identifier: GPL-3.0-or-later
//! What the window shows and what happens on a click.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use iced::keyboard::{self, key::Named};
use iced::widget::image::Handle;
use iced::{Subscription, Task, window};
use openubi_engine::games::{self, Game, Library};
use openubi_engine::store::{Install, Installs, Settings};
use openubi_engine::{cli, config, connect, login, proton, session, steam_login};

use crate::jobs::{self, Speed};
use crate::media::{self, Slot};
use crate::{shortcuts, theme, view};

pub fn run() -> iced::Result {
    iced::application(App::boot, App::update, view::view)
        .title("OpenUbi")
        .font(theme::REGULAR)
        .font(theme::BOLD)
        .default_font(theme::FONT)
        .theme(|_: &App| theme::theme())
        .subscription(App::subscription)
        .window(window::Settings {
            size: iced::Size::new(1280.0, 800.0),
            min_size: Some(iced::Size::new(860.0, 560.0)),
            icon: window::icon::from_rgba(theme::icon_pixels(64), 64, 64).ok(),
            platform_specific: window::settings::PlatformSpecific {
                application_id: "openubi".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Library,
    Game(u32),
    Downloads,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Installed,
    Favorites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Running,
    Paused,
}

/// A download, update or check.
#[derive(Debug, Clone)]
pub struct Download {
    pub id: u32,
    pub name: String,
    pub verify: bool,
    pub phase: Phase,
    pub pid: Option<u32>,
    pub done: u64,
    pub total: u64,
    pub speed: Speed,
    pub error: Option<String>,
}

/// Something other than a download that runs: a game, its settings
/// program, or the official client.
#[derive(Debug, Clone)]
pub struct Running {
    pub what: Work,
    pub line: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Play(u32),
    GameSettings(u32),
    Connect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginVia {
    Steam,
    Browser,
    Ticket,
}

/// Whether there is an account. Everything but the sign-in page is only shown
/// with one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    In,
    /// The stored session has run out and is being renewed.
    Checking,
    /// `expired`: Ubisoft ended the session, rather than the user.
    Out { expired: bool },
}

pub struct App {
    pub settings: Settings,
    pub installs: Installs,
    pub library: Library,
    pub signed_in: Account,
    /// Counts sign-ins and sign-outs, to tell late answers for an earlier one.
    session: u32,
    pub refreshing: bool,
    /// The sign-in that is under way.
    pub signing_in: Option<LoginVia>,
    pub steam_login: bool,
    pub browser: Option<String>,
    pub ticket: String,
    pub page: Page,
    pub filter: Filter,
    pub search: String,
    pub covers: HashMap<u32, Handle>,
    pub background: Option<(u32, Handle)>,
    pub downloads: Vec<Download>,
    pub running: Option<Running>,
    pub connect_installed: bool,
    pub connect_signed_in: bool,
    pub protons: Vec<String>,
    pub notice: Option<Notice>,
    pub confirm_remove: Option<u32>,
    pub removing: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub bad: bool,
}

/// Errors as text: they pass between threads, and only two are told apart.
#[derive(Debug, Clone)]
pub enum Failure {
    SignIn,
    Other(String),
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Failure {
        if error.downcast_ref::<session::SignInNeeded>().is_some() {
            Failure::SignIn
        } else {
            Failure::Other(format!("{error:#}"))
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Open(Page),
    Back,
    Filter(Filter),
    Search(String),
    Refresh,
    Refreshed(u32, Result<Library, Failure>),
    Cover(u32, Option<Handle>),
    Background(u32, Option<Handle>),
    LoginWays { steam: bool, browser: Option<String> },
    SignIn(LoginVia),
    Ticket(String),
    SignedIn(Result<String, Failure>),
    SignOut,
    Install(u32),
    Verify(u32),
    Pause(u32),
    Resume(u32),
    Drop(u32),
    Job(u32, jobs::Event),
    Play(u32),
    GameSettings(u32),
    ConnectSignIn,
    ConnectOpen,
    ConnectFromFile,
    InstallConnect(PathBuf),
    Work(Work, jobs::Event),
    Favorite(u32),
    LaunchOptions(u32, String),
    AskRemove(Option<u32>),
    Remove(u32),
    Removed(u32, Result<Option<PathBuf>, String>),
    OpenFolder(u32),
    AddToSteam(u32),
    Locate,
    Located(Option<PathBuf>),
    Language(&'static str),
    PickRoot,
    Root(Option<PathBuf>),
    Proton(String),
    GameLanguage(view::GameLanguage),
    Dismiss,
    Key(keyboard::Event),
    Close(window::Id),
    Nothing,
}

impl App {
    pub fn new(settings: Settings, installs: Installs, library: Library, signed_in: Account) -> App {
        // Whatever was not finished waits for the user.
        let downloads = installs
            .0
            .iter()
            .filter(|(_, install)| !install.complete)
            .map(|(id, install)| Download::new(*id, &install.name, false, Phase::Paused))
            .collect();
        App {
            settings,
            installs,
            library,
            signed_in,
            session: 0,
            refreshing: false,
            signing_in: None,
            steam_login: false,
            browser: None,
            ticket: String::new(),
            page: Page::Library,
            filter: Filter::All,
            search: String::new(),
            covers: HashMap::new(),
            background: None,
            downloads,
            running: None,
            connect_installed: false,
            connect_signed_in: false,
            protons: Vec::new(),
            notice: None,
            confirm_remove: None,
            removing: None,
        }
    }

    fn boot() -> (App, Task<Message>) {
        let signed_in = match config::load_auth().ok().flatten().filter(|auth| !auth.ticket.is_empty()) {
            Some(auth) if auth.is_expired() => Account::Checking,
            Some(_) => Account::In,
            None => Account::Out { expired: false },
        };
        let library = match signed_in {
            Account::Out { .. } => Library::default(),
            _ => Library::cached().unwrap_or_default(),
        };
        let mut app = App::new(Settings::load(), Installs::load(), library, signed_in);
        app.protons = proton::installed().into_iter().map(|proton| proton.name).collect();
        app.look_at_connect();
        let first = if matches!(signed_in, Account::Out { .. }) { login_ways() } else { app.refresh() };
        let covers = app.load_covers();
        (app, Task::batch([first, covers]))
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            keyboard::listen().map(Message::Key),
            window::close_requests().map(Message::Close),
        ])
    }

    /// `ru` or `en`, whichever is chosen.
    pub fn t<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        if self.settings.language == "ru" { ru } else { en }
    }

    pub fn game(&self, id: u32) -> Option<&Game> {
        self.library.games.iter().find(|game| game.product_id == id)
    }

    pub fn name(&self, id: u32) -> String {
        self.game(id)
            .map(|game| game.name.clone())
            .or_else(|| self.installs.0.get(&id).map(|install| install.name.clone()))
            .unwrap_or_else(|| format!("#{id}"))
    }

    pub fn installed(&self, id: u32) -> Option<&Install> {
        self.installs.0.get(&id).filter(|install| install.complete)
    }

    pub fn has_update(&self, id: u32) -> bool {
        match (self.installed(id), self.game(id).and_then(|game| game.manifest.as_ref())) {
            (Some(install), Some(latest)) => !install.manifest.eq_ignore_ascii_case(latest),
            _ => false,
        }
    }

    pub fn download(&self, id: u32) -> Option<&Download> {
        self.downloads.iter().find(|download| download.id == id)
    }

    /// Nothing may touch the game's files or start it now.
    pub fn is_busy(&self, id: u32) -> bool {
        self.download(id).is_some_and(|d| d.phase != Phase::Paused)
            || self.removing == Some(id)
            || self.running.as_ref().is_some_and(|r| matches!(r.what, Work::Play(of) | Work::GameSettings(of) if of == id))
    }

    /// The games the library page shows: the account's, and installed ones
    /// that it no longer lists.
    pub fn shown(&self) -> Vec<Game> {
        let search = self.search.trim().to_lowercase();
        let orphans = self
            .installs
            .0
            .iter()
            .filter(|(id, _)| self.game(**id).is_none())
            .map(|(id, install)| Game { product_id: *id, name: install.name.clone(), ..Default::default() });
        self.library
            .games
            .iter()
            .cloned()
            .chain(orphans)
            .filter(|game| search.is_empty() || game.name.to_lowercase().contains(&search))
            .filter(|game| match self.filter {
                // Copies without a build cannot be installed: only found by searching.
                Filter::All => game.manifest.is_some() || self.installs.0.contains_key(&game.product_id) || !search.is_empty(),
                Filter::Installed => self.installs.0.contains_key(&game.product_id),
                Filter::Favorites => self.settings.favorites.contains(&game.product_id),
            })
            .collect()
    }

    fn look_at_connect(&mut self) {
        self.connect_installed = connect::is_installed();
        self.connect_signed_in = connect::prefix().is_ok_and(|prefix| connect::has_login(&prefix));
    }

    fn refresh(&mut self) -> Task<Message> {
        self.refreshing = true;
        let session = self.session;
        Task::perform(async { games::refresh().await.map_err(Failure::from) }, move |result| Message::Refreshed(session, result))
    }

    fn load_covers(&self) -> Task<Message> {
        // A few at a time, in the order they show.
        let mut lanes: Vec<Vec<(u32, String)>> = vec![Vec::new(); 6];
        let wanted = self.library.games.iter().filter(|game| !self.covers.contains_key(&game.product_id));
        for (i, (id, url)) in wanted.filter_map(|game| Some((game.product_id, game.cover.clone()?))).enumerate() {
            lanes[i % 6].push((id, url));
        }
        Task::batch(lanes.into_iter().filter(|lane| !lane.is_empty()).map(|lane| {
            let loads = iced::futures::stream::iter(lane);
            let loads = iced::futures::StreamExt::then(loads, |(id, url)| async move {
                Message::Cover(id, media::load(url, Slot::Cover).await)
            });
            Task::stream(loads)
        }))
    }

    fn fail(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), bad: true });
    }

    fn say(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), bad: false });
    }

    fn save(&mut self) {
        if let Err(error) = self.settings.save() {
            self.fail(format!("{error:#}"));
        }
    }

    /// Back to the sign-in page, with nothing of the account left to see.
    pub fn need_sign_in(&mut self, expired: bool) -> Task<Message> {
        self.signed_in = Account::Out { expired };
        self.session += 1;
        self.refreshing = false;
        self.library = Library::default();
        self.covers.clear();
        self.background = None;
        self.page = Page::Library;
        self.search.clear();
        self.filter = Filter::All;
        self.confirm_remove = None;
        self.notice = None;
        self.pause_all();
        login_ways()
    }

    fn pause_all(&mut self) {
        for download in &mut self.downloads {
            download.phase = Phase::Paused;
            if let Some(pid) = download.pid {
                jobs::stop(pid);
            }
        }
    }

    /// Queues a download, or starts it when nothing else loads.
    fn queue(&mut self, id: u32, verify: bool) -> Task<Message> {
        let name = self.name(id);
        match self.downloads.iter_mut().find(|download| download.id == id) {
            Some(download) if download.phase == Phase::Paused => {
                download.phase = Phase::Queued;
                download.error = None;
            }
            Some(_) => return Task::none(),
            None => self.downloads.push(Download::new(id, &name, verify, Phase::Queued)),
        }
        self.start_next()
    }

    fn start_next(&mut self) -> Task<Message> {
        if self.downloads.iter().any(|download| download.phase == Phase::Running) {
            return Task::none();
        }
        let Some(next) = self.downloads.iter_mut().find(|download| download.phase == Phase::Queued) else {
            return Task::none();
        };
        next.phase = Phase::Running;
        next.speed = Speed::default();
        let id = next.id;
        let mut args = vec!["install".to_owned(), id.to_string()];
        if next.verify {
            args.push("--verify".to_owned());
        }
        Task::stream(jobs::run(&format!("install-{id}"), args, true)).map(move |event| Message::Job(id, event))
    }

    fn work(&mut self, what: Work, name: &str, args: &[&str]) -> Task<Message> {
        if self.running.is_some() {
            self.fail(self.t("Сначала дождитесь завершения запущенной игры", "Wait for what is running to end first").to_owned());
            return Task::none();
        }
        self.notice = None;
        self.running = Some(Running { what, line: String::new() });
        let args = args.iter().map(|arg| arg.to_string()).collect();
        Task::stream(jobs::run(name, args, false)).map(move |event| Message::Work(what, event))
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Open(page) => {
                self.page = page;
                self.confirm_remove = None;
                if let Page::Game(id) = page
                    && self.background.as_ref().is_none_or(|(of, _)| *of != id)
                    && let Some(url) = self.game(id).and_then(|game| game.background.clone())
                {
                    return Task::perform(media::load(url, Slot::Background), move |art| Message::Background(id, art));
                }
            }
            Message::Back => {
                self.confirm_remove = None;
                self.page = Page::Library;
            }
            Message::Filter(filter) => self.filter = filter,
            Message::Search(text) => self.search = text,
            Message::Refresh if self.signed_in == Account::In && !self.refreshing => return self.refresh(),
            Message::Refresh => {}
            // Asked for before a sign-out: not this account's any more.
            Message::Refreshed(session, _) if session != self.session => {}
            Message::Refreshed(_, result) => {
                self.refreshing = false;
                if !matches!(result, Err(Failure::SignIn)) {
                    // Without a connection the last list serves: Ubisoft has
                    // not turned the session down.
                    self.signed_in = Account::In;
                }
                match result {
                    Ok(library) => {
                        self.library = library;
                        return self.load_covers();
                    }
                    Err(Failure::SignIn) => return self.need_sign_in(true),
                    Err(Failure::Other(error)) => {
                        let text = self.t("Не удалось обновить библиотеку", "The library could not be refreshed");
                        self.fail(format!("{text}: {error}"));
                    }
                }
            }
            Message::Cover(id, cover) => {
                if let Some(cover) = cover
                    && self.game(id).is_some()
                {
                    self.covers.insert(id, cover);
                }
            }
            Message::Background(id, art) => {
                if let Some(art) = art
                    && self.page == Page::Game(id)
                {
                    self.background = Some((id, art));
                }
            }
            Message::LoginWays { steam, browser } => {
                self.steam_login = steam;
                self.browser = browser;
            }
            Message::SignIn(via) => {
                self.signing_in = Some(via);
                self.notice = None;
                let ticket = std::mem::take(&mut self.ticket);
                return Task::perform(
                    async move {
                        let session = match via {
                            LoginVia::Steam => steam_login::run(true).await?,
                            LoginVia::Browser => login::via_browser().await?,
                            LoginVia::Ticket => cli::sign_in_with_ticket(&ticket).await?,
                        };
                        cli::sign_in(&session)?;
                        Ok(session.name_on_platform)
                    },
                    |result: anyhow::Result<String>| Message::SignedIn(result.map_err(Failure::from)),
                );
            }
            Message::Ticket(text) => self.ticket = text,
            Message::SignedIn(result) => {
                self.signing_in = None;
                match result {
                    Ok(_) => {
                        self.signed_in = Account::In;
                        self.session += 1;
                        self.notice = None;
                        return self.refresh();
                    }
                    Err(Failure::Other(error)) => {
                        let text = self.t("Войти не удалось", "Signing in failed");
                        self.fail(format!("{text}: {error}"));
                    }
                    Err(Failure::SignIn) => {}
                }
            }
            Message::SignOut => {
                let result = cli::sign_out();
                let task = self.need_sign_in(false);
                if let Err(error) = result {
                    self.fail(format!("{error:#}"));
                }
                return task;
            }
            Message::Install(id) => return self.queue(id, false),
            Message::Verify(id) => return self.queue(id, true),
            Message::Resume(id) => return self.queue(id, false),
            Message::Pause(id) => {
                if let Some(download) = self.downloads.iter_mut().find(|download| download.id == id) {
                    let was_running = download.phase == Phase::Running;
                    download.phase = Phase::Paused;
                    // The next one starts when this one's process has ended.
                    if was_running && let Some(pid) = download.pid {
                        jobs::stop(pid);
                    }
                }
            }
            Message::Drop(id) => self.downloads.retain(|d| d.id != id || d.phase == Phase::Running || d.pid.is_some()),
            Message::Job(id, event) => return self.on_job(id, event),
            Message::Play(id) => return self.work(Work::Play(id), &format!("play-{id}"), &["play", &id.to_string()]),
            Message::GameSettings(id) => {
                return self.work(Work::GameSettings(id), &format!("settings-{id}"), &["settings", &id.to_string()]);
            }
            Message::ConnectSignIn => return self.work(Work::Connect, "connect", &["connect", "signin"]),
            Message::ConnectOpen => return self.work(Work::Connect, "connect", &["connect", "open"]),
            Message::ConnectFromFile => {
                return Task::perform(
                    async {
                        let picked = rfd::AsyncFileDialog::new().add_filter("UbisoftConnectInstaller.exe", &["exe"]).pick_file().await;
                        picked.map(|file| file.path().to_path_buf())
                    },
                    |file| file.map_or(Message::Nothing, |file| Message::InstallConnect(file)),
                );
            }
            Message::InstallConnect(file) => {
                return self.work(Work::Connect, "connect", &["connect", "setup", "--installer", &file.to_string_lossy()]);
            }
            Message::Work(what, event) => self.on_work(what, event),
            Message::Favorite(id) => {
                if !self.settings.favorites.remove(&id) {
                    self.settings.favorites.insert(id);
                }
                self.save();
            }
            Message::LaunchOptions(id, line) => {
                if line.is_empty() {
                    self.settings.launch_options.remove(&id);
                } else {
                    self.settings.launch_options.insert(id, line);
                }
                self.save();
            }
            Message::AskRemove(id) => self.confirm_remove = id,
            Message::Remove(id) => {
                self.confirm_remove = None;
                self.removing = Some(id);
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || cli::remove(id))
                            .await
                            .map_err(|error| error.to_string())?
                            .map(|(path, gone)| (!gone).then_some(path))
                            .map_err(|error| format!("{error:#}"))
                    },
                    move |result| Message::Removed(id, result),
                );
            }
            Message::Removed(id, result) => {
                self.removing = None;
                self.installs = Installs::load();
                match result {
                    Ok(left) => {
                        self.downloads.retain(|download| download.id != id);
                        shortcuts::remove(id);
                        self.say(match left {
                            None => self.t("Игра удалена", "The game was removed").to_owned(),
                            Some(path) => format!(
                                "{} {}",
                                self.t("Игра удалена. Чужие файлы (сохранения, моды) остались в", "The game was removed. Other files (saves, mods) remain in"),
                                path.display()
                            ),
                        });
                    }
                    Err(error) => self.fail(error),
                }
            }
            Message::OpenFolder(id) => {
                if let Some(install) = self.installs.0.get(&id) {
                    shortcuts::open_folder(&install.path);
                }
            }
            Message::AddToSteam(id) => {
                let icon = self.game(id).and_then(|game| media::cache_file(game.cover.as_deref()?));
                match shortcuts::add_to_steam(id, &self.name(id), icon) {
                    Ok(()) => self.say(self.t("Игра передана в Steam и добавлена в меню приложений", "Handed to Steam and added to the application menu").to_owned()),
                    Err(error) => self.fail(format!("{error:#}")),
                }
            }
            Message::Locate => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().pick_folder().await.map(|folder| folder.path().to_path_buf()) },
                    Message::Located,
                );
            }
            Message::Located(None) => {}
            Message::Located(Some(path)) => match self.adopt(path) {
                Ok(name) => self.say(format!("{} {name}", self.t("Найдена игра:", "Found:"))),
                Err(error) => self.fail(format!("{error:#}")),
            },
            Message::Language(language) => {
                self.settings.language = language.to_owned();
                self.save();
            }
            Message::PickRoot => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().pick_folder().await.map(|folder| folder.path().to_path_buf()) },
                    Message::Root,
                );
            }
            Message::Root(None) => {}
            Message::Root(Some(root)) => {
                self.settings.install_root = root;
                self.save();
            }
            Message::Proton(name) => {
                self.settings.proton = self.protons.contains(&name).then_some(name);
                self.save();
            }
            Message::GameLanguage(language) => {
                self.settings.game_language = language.0.to_owned();
                self.save();
            }
            Message::Dismiss => self.notice = None,
            Message::Key(keyboard::Event::KeyPressed { key: keyboard::Key::Named(key), .. }) => match key {
                Named::Escape | Named::BrowserBack => return self.update(Message::Back),
                Named::F5 => return self.update(Message::Refresh),
                _ => {}
            },
            Message::Key(_) | Message::Nothing => {}
            Message::Close(id) => {
                for pid in self.downloads.iter().filter_map(|download| download.pid) {
                    jobs::stop(pid);
                }
                return window::close(id);
            }
        }
        Task::none()
    }

    fn adopt(&mut self, path: PathBuf) -> anyhow::Result<String> {
        let (id, manifest) = cli::identify(&path)?;
        let name = self.name(id);
        let install = Install { path, name: name.clone(), manifest, complete: true };
        Installs::update(|installs| {
            installs.0.insert(id, install);
        })?;
        self.installs = Installs::load();
        self.downloads.retain(|download| download.id != id);
        Ok(name)
    }

    fn on_job(&mut self, id: u32, event: jobs::Event) -> Task<Message> {
        let Some(at) = self.downloads.iter().position(|download| download.id == id) else {
            return Task::none();
        };
        let download = &mut self.downloads[at];
        match event {
            jobs::Event::Started(pid) => {
                download.pid = Some(pid);
                // Paused before it had even started.
                if download.phase == Phase::Paused {
                    jobs::stop(pid);
                }
            }
            jobs::Event::Progress { done, total } => {
                (download.done, download.total) = (done, total);
                download.speed.add(Instant::now(), done);
            }
            jobs::Event::Line(_) => {}
            jobs::Event::Ended { status, error } => {
                download.pid = None;
                self.installs = Installs::load();
                if status == 0 {
                    let name = self.downloads.remove(at).name;
                    self.say(format!("{} {name}", self.t("Готово к игре:", "Ready to play:")));
                } else if download.phase == Phase::Running {
                    download.phase = Phase::Paused;
                    let text = if error.is_empty() { format!("exit status {status}") } else { error };
                    download.error = Some(text.clone());
                    let name = download.name.clone();
                    if status == cli::EXIT_SIGN_IN {
                        return self.need_sign_in(true);
                    }
                    self.fail(format!("{name}: {text}"));
                }
                return self.start_next();
            }
        }
        Task::none()
    }

    fn on_work(&mut self, what: Work, event: jobs::Event) {
        match event {
            jobs::Event::Line(line) => {
                if let Some(running) = &mut self.running {
                    // `[connect] text`: the tag is for the log.
                    let text = line.split_once("] ").filter(|(tag, _)| tag.starts_with('[')).map_or(&*line, |(_, text)| text);
                    running.line = text.to_owned();
                }
            }
            jobs::Event::Ended { status, error } => {
                self.running = None;
                self.look_at_connect();
                if status != 0 {
                    let title = match what {
                        Work::Play(id) | Work::GameSettings(id) => self.name(id),
                        Work::Connect => "Ubisoft Connect".to_owned(),
                    };
                    let error = if error.is_empty() { format!("exit status {status}") } else { error };
                    self.fail(format!("{title}: {error}"));
                }
            }
            jobs::Event::Started(_) | jobs::Event::Progress { .. } => {}
        }
    }
}

impl Download {
    pub fn new(id: u32, name: &str, verify: bool, phase: Phase) -> Download {
        Download {
            id,
            name: name.to_owned(),
            verify,
            phase,
            pid: None,
            done: 0,
            total: 0,
            speed: Speed::default(),
            error: None,
        }
    }

    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.done as f64 / self.total as f64) as f32 }
    }
}

/// Which ways to sign in this computer has.
fn login_ways() -> Task<Message> {
    Task::perform(
        async {
            let steam = steam_login::available().await;
            let browser = tokio::task::spawn_blocking(login::browser_name).await.ok().flatten();
            (steam, browser)
        },
        |(steam, browser)| Message::LoginWays { steam, browser },
    )
}
