// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws the pages without a window, and clicks through them. With
//! `OPENUBI_SNAPSHOT_DIR` the pictures are kept for looking at. After
//! openbnet's snapshot tests.

use iced_test::simulator::Simulator;
use openubi_engine::games::{Game, Library};
use openubi_engine::store::{Install, Installs, Settings};

use crate::app::{App, Download, Message, Notice, Page, Phase};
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
    App::new(settings, installs, Library { account: "DeckPlayer".into(), games }, true)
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
        app.sign_in_open = true;
        app.browser = Some("Google Chrome".into());
        draw(&app, &format!("sign-in-{language}"));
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
