// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws the pages without a window, and clicks through them. With
//! `OPENUBI_SNAPSHOT_DIR` the pictures are kept for looking at. After
//! openbnet's snapshot tests.

use iced_test::simulator::Simulator;
use openubi_engine::games::{Game, Library};
use openubi_engine::store::{Install, Installs, Settings};

use crate::app::{Account, App, Download, Failure, Message, Notice, Page, Phase};
use crate::{jobs, theme, view};

fn app(language: &str) -> App {
    let names = ["Copper Fleet", "Harbor of Lanterns", "Moth and Moon: The Long Way Home Definitive Edition", "Northwatch", "Red Dune Rally", "Signal Lost", "Тихая гора"];
    let games = names
        .iter()
        .enumerate()
        .map(|(i, name)| Game { product_id: i as u32, name: name.to_string(), manifest: (i != 5).then(|| "b".into()), ..Default::default() })
        .collect();
    let install = |name: &str, manifest: &str, complete| Install {
        path: format!("/home/deck/Games/OpenUbi/{name}").into(),
        name: name.into(),
        manifest: manifest.into(),
        complete,
    };
    let installs = Installs([(0, install("Copper Fleet", "b", true)), (3, install("Northwatch", "a", true)), (4, install("Red Dune Rally", "b", false))].into());
    let settings = Settings { language: language.into(), install_root: "/home/deck/Games/OpenUbi".into(), ..Settings::default() };
    App::new(settings, installs, Library { account: "DeckPlayer".into(), games }, Account::In)
}

fn text() -> iced::Settings {
    iced::Settings {
        fonts: vec![theme::REGULAR.into(), theme::BOLD.into()],
        default_font: theme::FONT,
        ..Default::default()
    }
}

fn draw(app: &App, name: &str) {
    let mut ui = Simulator::with_size(text(), (1280.0, 800.0), view::view(app));
    let picture = ui.snapshot(&theme::theme()).unwrap();
    if let Some(dir) = std::env::var_os("OPENUBI_SNAPSHOT_DIR") {
        picture.matches_image(std::path::Path::new(&dir).join(name)).unwrap();
    }
}

/// Clicks on a text and carries out what that asks for.
fn click(app: &mut App, label: &str) {
    let mut ui = Simulator::with_size(text(), (1280.0, 800.0), view::view(app));
    ui.click(label).unwrap_or_else(|error| panic!("{label}: {error}"));
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(!messages.is_empty(), "nothing happens on {label}");
    for message in messages {
        let _ = app.update(message);
    }
}

#[test]
fn every_page_draws_in_both_languages() {
    for language in ["ru", "en"] {
        let mut app = app(language);
        draw(&app, &format!("library-{language}"));
        app.page = Page::Game(0);
        draw(&app, &format!("game-{language}"));
        app.confirm_remove = Some(0);
        app.notice = Some(Notice { text: "Northwatch: not enough free space".into(), bad: true });
        draw(&app, &format!("game-remove-{language}"));
        app.notice = None;
        app.page = Page::Game(1);
        draw(&app, &format!("game-new-{language}"));
        app.page = Page::Settings;
        draw(&app, &format!("settings-{language}"));
        let mut running = Download::new(1, "Harbor of Lanterns", false, Phase::Running);
        (running.done, running.total) = (12_300_000_000, 48_000_000_000);
        let now = std::time::Instant::now();
        running.speed.add(now, 12_000_000_000);
        running.speed.add(now + std::time::Duration::from_secs(5), 12_300_000_000);
        app.downloads.insert(0, running);
        app.page = Page::Downloads;
        draw(&app, &format!("downloads-{language}"));
        app.browser = Some("Google Chrome".into());
        app.signed_in = Account::Out { expired: false };
        draw(&app, &format!("sign-in-{language}"));
        app.signed_in = Account::Out { expired: true };
        app.steam_login = true;
        draw(&app, &format!("sign-in-expired-{language}"));
        app.signed_in = Account::Checking;
        draw(&app, &format!("checking-{language}"));
    }
}

#[test]
fn clicks_lead_where_they_say() {
    let mut app = app("en");
    click(&mut app, "Copper Fleet");
    assert_eq!(app.page, Page::Game(0));
    click(&mut app, "Remove game");
    assert_eq!(app.confirm_remove, Some(0));
    click(&mut app, "Cancel");
    assert_eq!(app.confirm_remove, None);
    let _ = app.update(Message::Back);
    assert_eq!(app.page, Page::Library);
    click(&mut app, "Installed");
    assert_eq!(app.shown().len(), 3);
    assert!(app.has_update(3) && !app.has_update(0) && !app.has_update(4));
}

fn shows(app: &App, label: &str) -> bool {
    Simulator::with_size(text(), (1280.0, 800.0), view::view(app)).find(label).is_ok()
}

#[test]
fn without_an_account_there_is_only_the_sign_in_page() {
    let mut app = app("en");
    let games = app.library.clone();
    assert!(shows(&app, "Copper Fleet"));
    app.page = Page::Settings;
    app.refreshing = true;
    app.downloads[0].phase = Phase::Queued;
    // What signing out does once the session is deleted.
    let _ = app.need_sign_in(false);
    assert!(shows(&app, "Sign in to your Ubisoft account"));
    for hidden in ["Library", "Settings", "Copper Fleet", "Red Dune Rally"] {
        assert!(!shows(&app, hidden), "{hidden}");
    }
    assert_eq!(app.download(4).unwrap().phase, Phase::Paused);
    // Neither Escape nor a late answer brings the library back.
    let _ = app.update(Message::Back);
    let _ = app.update(Message::Refreshed(0, Ok(games.clone())));
    let _ = app.update(Message::Open(Page::Library));
    assert!(app.library.games.is_empty());
    assert!(shows(&app, "Sign in to your Ubisoft account") && !shows(&app, "Library"));
    // Signing in does.
    let _ = app.update(Message::SignedIn(Ok("DeckPlayer".into())));
    let _ = app.update(Message::Refreshed(2, Ok(games)));
    assert!(shows(&app, "Copper Fleet"));
}

#[test]
fn an_old_session_is_checked_before_anything_shows() {
    let mut app = app("en");
    app.signed_in = Account::Checking;
    assert!(shows(&app, "Checking your sign-in\u{2026}") && !shows(&app, "Copper Fleet"));
    let _ = app.update(Message::Refreshed(0, Err(Failure::Other("offline".into()))));
    assert!(shows(&app, "Copper Fleet"), "no connection is not a sign-out");
    let _ = app.update(Message::Refreshed(0, Err(Failure::SignIn)));
    assert!(shows(&app, "Your session has ended, sign in again") && !shows(&app, "Copper Fleet"));
}

#[test]
fn a_download_pauses_ends_and_fails() {
    let mut app = app("en");
    assert_eq!(app.download(4).unwrap().phase, Phase::Paused, "an unfinished one waits");
    app.downloads[0].phase = Phase::Running;
    let _ = app.update(Message::Job(4, jobs::Event::Progress { done: 1, total: 4 }));
    assert_eq!(app.download(4).unwrap().fraction(), 0.25);
    let _ = app.update(Message::Job(4, jobs::Event::Ended { status: 1, error: "no space".into() }));
    assert_eq!(app.download(4).unwrap().phase, Phase::Paused);
    assert!(app.notice.as_ref().unwrap().bad);
    // Pausing is not a failure.
    app.notice = None;
    app.downloads[0].error = None;
    let _ = app.update(Message::Job(4, jobs::Event::Ended { status: -1, error: String::new() }));
    assert_eq!(app.notice, None);
}
