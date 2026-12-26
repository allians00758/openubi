// SPDX-License-Identifier: GPL-3.0-or-later
//! The pages.

use iced::widget::{
    button, column, container, grid, image, pick_list, progress_bar, row, scrollable, space, stack, text, text_input,
};
use iced::{Alignment, Color, ContentFit, Element, Fill, Length, Shrink, font};
use openubi_engine::games::Game;

use crate::app::{Account, App, Download, Filter, LoginVia, Message, Page, Phase, Work};
use crate::theme;

type El<'a> = Element<'a, Message>;

const BOLD: iced::Font = iced::Font { weight: font::Weight::Bold, ..theme::FONT };

/// A language games are set up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameLanguage(pub &'static str, &'static str);

const GAME_LANGUAGES: &[GameLanguage] = &[
    GameLanguage("ru-RU", "Русский"),
    GameLanguage("en-US", "English"),
    GameLanguage("de-DE", "Deutsch"),
    GameLanguage("fr-FR", "Français"),
    GameLanguage("es-ES", "Español"),
    GameLanguage("it-IT", "Italiano"),
    GameLanguage("pl-PL", "Polski"),
    GameLanguage("pt-BR", "Português (Brasil)"),
    GameLanguage("ja-JP", "日本語"),
    GameLanguage("ko-KR", "한국어"),
    GameLanguage("zh-CN", "简体中文"),
];

impl std::fmt::Display for GameLanguage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}

pub fn view(app: &App) -> El<'_> {
    match app.signed_in {
        Account::In => {}
        Account::Checking => return checking(app),
        Account::Out { expired } => return with_notice(app, sign_in(app, expired)),
    }
    let page = match app.page {
        Page::Library => library(app),
        Page::Game(id) => game(app, id),
        Page::Downloads => downloads(app),
        Page::Settings => settings(app),
    };
    row![side(app), with_notice(app, page)].into()
}

fn label<'a>(content: impl text::IntoFragment<'a>, size: u32, color: Color) -> iced::widget::Text<'a> {
    text(content).size(size).color(color)
}

fn title<'a>(content: impl text::IntoFragment<'a>, size: u32) -> iced::widget::Text<'a> {
    text(content).size(size).font(BOLD)
}

fn action<'a>(content: &'a str, message: Option<Message>) -> iced::widget::Button<'a, Message> {
    button(text(content).size(15)).padding([10, 16]).style(theme::plain).on_press_maybe(message)
}

fn with_notice<'a>(app: &'a App, page: El<'a>) -> El<'a> {
    let Some(notice) = &app.notice else { return page };
    let mark = if notice.bad { theme::BAD } else { theme::ACCENT };
    let bar = container(
        row![
            container(space()).width(4).height(28).style(theme::filled(mark, 2.0)),
            label(notice.text.as_str(), 15, theme::TEXT).width(Fill),
            button(label(app.t("Закрыть", "Dismiss"), 14, theme::SOFT)).style(theme::link).on_press(Message::Dismiss),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([10, 14])
    .width(Fill)
    .style(theme::filled(theme::RAISED, 10.0));
    column![container(page).height(Fill), container(bar).padding([10, 20])].into()
}

fn side(app: &App) -> El<'_> {
    let entry = |name: String, page: Page| {
        button(text(name).size(16)).width(Fill).padding([12, 14]).style(theme::tab(app.page == page)).on_press(Message::Open(page))
    };
    let waiting = app.downloads.len();
    let loads = app.t("Загрузки", "Downloads");
    let loads = if waiting > 0 { format!("{loads} ({waiting})") } else { loads.to_owned() };
    let mut column = column![
        container(title("OpenUbi", 22)).padding(iced::Padding::from([6, 14]).bottom(18)),
        entry(app.t("Библиотека", "Library").to_owned(), Page::Library),
        entry(loads, Page::Downloads),
        entry(app.t("Настройки", "Settings").to_owned(), Page::Settings),
        space().height(Fill),
    ]
    .spacing(4);
    if let Some(running) = &app.running {
        let what = match running.what {
            Work::Play(id) | Work::GameSettings(id) => app.name(id),
            Work::Connect => "Ubisoft Connect".to_owned(),
        };
        column = column.push(
            container(column![
                label(app.t("Запущено", "Running"), 13, theme::ACCENT),
                label(what, 15, theme::TEXT),
                label(running.line.chars().take(90).collect::<String>(), 12, theme::MUTED),
            ].spacing(3))
            .padding(12)
            .width(Fill)
            .style(theme::filled(theme::PANEL, 10.0)),
        );
    }
    if let Some(download) = app.downloads.iter().find(|download| download.phase == Phase::Running) {
        column = column.push(
            button(
                column![
                    label(download.name.as_str(), 14, theme::TEXT),
                    progress_bar(0.0..=1.0, download.fraction()).girth(5).style(theme::bar(false)),
                ]
                .spacing(8),
            )
            .padding(12)
            .width(Fill)
            .style(theme::plain)
            .on_press(Message::Open(Page::Downloads)),
        );
    }
    let account = container(label(app.library.account.as_str(), 14, theme::SOFT)).padding([10, 14]);
    container(column.push(account)).width(230).height(Fill).padding(12).style(theme::filled(theme::SIDE, 0.0)).into()
}

fn checking(app: &App) -> El<'_> {
    container(
        column![title("OpenUbi", 34), label(app.t("Проверяю вход\u{2026}", "Checking your sign-in\u{2026}"), 16, theme::SOFT)]
            .spacing(12)
            .align_x(Alignment::Center),
    )
    .center(Fill)
    .into()
}

fn sign_in(app: &App, expired: bool) -> El<'_> {
    let idle = app.signing_in.is_none();
    let steam = button(text(app.t("Войти через Steam", "Sign in through Steam")).size(16).width(Fill).center())
        .padding(14)
        .width(Fill)
        .style(theme::primary)
        .on_press_maybe((idle && app.steam_login).then_some(Message::SignIn(LoginVia::Steam)));
    let browser_name = match &app.browser {
        Some(name) => format!("{} {name}", app.t("Войти через", "Sign in with")),
        None => app.t("Браузер не найден", "No browser found").to_owned(),
    };
    let browser = button(text(browser_name).size(16).width(Fill).center())
        .padding(14)
        .width(Fill)
        .style(if app.steam_login { theme::plain } else { theme::primary })
        .on_press_maybe((idle && app.browser.is_some()).then_some(Message::SignIn(LoginVia::Browser)));
    let mut form = column![
        title("OpenUbi", 34),
        title(
            if expired {
                app.t("Сессия закончилась, войдите снова", "Your session has ended, sign in again")
            } else {
                app.t("Войдите в аккаунт Ubisoft", "Sign in to your Ubisoft account")
            },
            20,
        ),
        label(
            app.t(
                "Вход выполняется на настоящей странице Ubisoft. Пароль вводится только там, OpenUbi его не видит.",
                "You sign in on Ubisoft's own page. The password is typed only there; OpenUbi never sees it.",
            ),
            15,
            theme::SOFT,
        ),
        space().height(6),
    ]
    .spacing(12)
    .max_width(460);
    if app.steam_login {
        form = form.push(steam);
    }
    form = form.push(browser);
    if let Some(via) = app.signing_in {
        form = form.push(label(
            match via {
                LoginVia::Ticket => app.t("Проверяю тикет\u{2026}", "Checking the ticket\u{2026}"),
                _ => app.t(
                    "Войдите в открывшемся окне. Оно закроется само.",
                    "Sign in in the window that opened. It closes by itself.",
                ),
            },
            15,
            theme::ACCENT,
        ));
    }
    if !app.steam_login {
        form = form.push(label(
            app.t(
                "Для входа через Steam (в том числе в игровом режиме) Steam должен быть запущен с Decky Loader.",
                "Signing in through Steam, also in Game Mode, needs Steam running with Decky Loader.",
            ),
            13,
            theme::MUTED,
        ));
    }
    form = form
        .push(space().height(10))
        .push(label(app.t("Или вставьте тикет ubi_v1 из браузера:", "Or paste a ubi_v1 ticket from a browser:"), 13, theme::MUTED))
        .push(
            row![
                text_input("ubi_v1 t=\u{2026}", &app.ticket).on_input(Message::Ticket).secure(true).padding(10).size(14).style(theme::input),
                action("OK", (idle && !app.ticket.trim().is_empty()).then_some(Message::SignIn(LoginVia::Ticket))),
            ]
            .spacing(8),
        );
    let other = if app.settings.language == "ru" { ("en", "English") } else { ("ru", "Русский") };
    let foot = button(label(other.1, 14, theme::SOFT)).style(theme::link).on_press(Message::Language(other.0));
    container(form.push(foot)).center(Fill).padding(24).into()
}

fn library(app: &App) -> El<'_> {
    let tab = |name: &'static str, filter: Filter| {
        button(text(name).size(15)).padding([9, 14]).style(theme::tab(app.filter == filter)).on_press(Message::Filter(filter))
    };
    let refresh = if app.refreshing { app.t("Обновляю\u{2026}", "Refreshing\u{2026}") } else { app.t("Обновить", "Refresh") };
    let top = row![
        tab(if app.settings.language == "ru" { "Все" } else { "All" }, Filter::All),
        tab(if app.settings.language == "ru" { "Установленные" } else { "Installed" }, Filter::Installed),
        tab(if app.settings.language == "ru" { "Избранные" } else { "Favorites" }, Filter::Favorites),
        space().width(Fill),
        text_input(app.t("Поиск", "Search"), &app.search).on_input(Message::Search).width(220).padding(10).size(15).style(theme::input),
        action(refresh, (!app.refreshing).then_some(Message::Refresh)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let shown = app.shown();
    let body: El<'_> = if shown.is_empty() {
        let words = if app.refreshing {
            app.t("Загружаю список игр\u{2026}", "Loading your games\u{2026}")
        } else if !app.search.is_empty() {
            app.t("Ничего не найдено", "Nothing found")
        } else {
            match app.filter {
                Filter::All => app.t("На этом аккаунте нет игр", "This account has no games"),
                Filter::Installed => app.t("Пока ничего не установлено", "Nothing is installed yet"),
                Filter::Favorites => app.t("Отметьте игру на её странице, и она появится здесь", "Mark a game on its page to see it here"),
            }
        };
        container(label(words, 16, theme::MUTED)).center(Fill).into()
    } else {
        let cards = grid(shown.into_iter().map(|game| card(app, game))).fluid(190).spacing(16).height(Shrink);
        scrollable(container(cards).padding(iced::Padding::ZERO.right(14).bottom(20))).style(theme::scroll).height(Fill).into()
    };
    column![top, body].spacing(18).padding(iced::Padding::from([16, 20]).bottom(0)).into()
}

/// The picture of a game, or its first letters on a colour.
fn cover<'a>(app: &App, id: u32, name: &str, height: f32) -> El<'a> {
    match app.covers.get(&id) {
        Some(handle) => image(handle.clone())
            .width(Fill)
            .height(height)
            .content_fit(ContentFit::Cover)
            .border_radius(8)
            .into(),
        None => {
            let letters: String = name.split_whitespace().filter_map(|word| word.chars().next()).take(3).collect();
            container(text(letters.to_uppercase()).size(34).font(BOLD).color(Color::WHITE.scale_alpha(0.75)))
                .center_x(Fill)
                .center_y(height)
                .style(theme::filled(theme::game_color(id), 8.0))
                .into()
        }
    }
}

fn card(app: &App, game: Game) -> El<'static> {
    let id = game.product_id;
    let (state, color) = match app.download(id) {
        Some(d) if d.phase == Phase::Running => (format!("{:.0} %", d.fraction() * 100.0), theme::ACCENT),
        Some(d) if d.phase == Phase::Queued => (app.t("В очереди", "Queued").to_owned(), theme::SOFT),
        Some(_) => (app.t("Пауза", "Paused").to_owned(), theme::WARN),
        None if app.has_update(id) => (app.t("Есть обновление", "Update available").to_owned(), theme::WARN),
        None if app.installed(id).is_some() => (app.t("Установлена", "Installed").to_owned(), theme::ACCENT),
        None if game.manifest.is_none() => (app.t("Недоступна", "Not available").to_owned(), theme::MUTED),
        None => (app.t("Не установлена", "Not installed").to_owned(), theme::MUTED),
    };
    button(
        column![
            cover(app, id, &game.name, 232.0),
            container(text(game.name).size(15).font(BOLD)).height(40).clip(true),
            label(state, 13, color),
        ]
        .spacing(8),
    )
    .padding(8)
    .width(Fill)
    .style(theme::card)
    .on_press(Message::Open(Page::Game(id)))
    .into()
}

fn game(app: &App, id: u32) -> El<'_> {
    let name = app.name(id);
    let install = app.installs.0.get(&id);
    let busy = app.is_busy(id);
    let available = app.game(id).is_some_and(|game| game.manifest.is_some());
    let playing = app.running.as_ref().is_some_and(|running| running.what == Work::Play(id));

    let (main, message) = match app.download(id) {
        Some(d) if d.phase != Phase::Paused => (app.t("Пауза", "Pause"), Some(Message::Pause(id))),
        Some(_) => (app.t("Продолжить загрузку", "Resume download"), Some(Message::Resume(id))),
        None if playing => (app.t("Игра запущена", "Running"), None),
        None if app.installed(id).is_some() => (app.t("Играть", "Play"), (!busy && app.running.is_none()).then_some(Message::Play(id))),
        None if available => (app.t("Установить", "Install"), Some(Message::Install(id))),
        None => (app.t("Недоступна", "Not available"), None),
    };
    let mut actions = row![button(text(main).size(18).font(BOLD)).padding([14, 34]).style(theme::primary).on_press_maybe(message)]
        .spacing(10)
        .align_y(Alignment::Center);
    if app.has_update(id) && app.download(id).is_none() {
        actions = actions.push(action(app.t("Обновить", "Update"), (!busy).then_some(Message::Install(id))));
    }
    let favorite = app.settings.favorites.contains(&id);
    actions = actions.push(action(
        if favorite { app.t("Убрать из избранного", "Remove from favorites") } else { app.t("В избранное", "Add to favorites") },
        Some(Message::Favorite(id)),
    ));
    if app.installed(id).is_some() {
        actions = actions.push(action(app.t("Добавить в Steam", "Add to Steam"), Some(Message::AddToSteam(id))));
    }

    let art: El<'_> = match &app.background {
        Some((of, handle)) if *of == id => image(handle.clone()).width(Fill).height(Fill).content_fit(ContentFit::Cover).into(),
        _ => container(space()).width(Fill).height(Fill).style(theme::filled(theme::game_color(id).scale_alpha(0.6), 0.0)).into(),
    };
    let head = stack![
        art,
        container(space()).width(Fill).height(Fill).style(theme::scrim),
        column![
            button(label(app.t("\u{2190} Библиотека", "\u{2190} Library"), 15, theme::TEXT)).style(theme::plain).padding([8, 14]).on_press(Message::Open(Page::Library)),
            space().height(Fill),
            title(name, 38),
            actions.wrap(),
        ]
        .spacing(18)
        .padding([20, 28]),
    ]
    .height(360);

    let mut body = column![].spacing(16).padding([20, 28]);
    if let Some(download) = app.download(id) {
        body = body.push(progress(app, download));
    }
    if playing && let Some(running) = &app.running {
        body = body.push(label(running.line.as_str(), 14, theme::SOFT));
    }
    if install.is_none() && !available {
        body = body.push(label(
            app.t(
                "У Ubisoft нет своей сборки этой копии: она привязана из Steam или снята с продажи. Скачайте её там, где купили.",
                "Ubisoft has no build for this copy: it is linked from Steam or delisted. Download it where it was bought.",
            ),
            15,
            theme::SOFT,
        ));
    }
    if install.is_none() && available && app.download(id).is_none() {
        body = body.push(label(
            format!("{} {}", app.t("Будет установлена в", "It will be installed in"), app.settings.install_root.display()),
            14,
            theme::MUTED,
        ));
    }
    if let Some(install) = install {
        if app.installed(id).is_some() {
            if !app.connect_signed_in {
                body = body.push(label(
                    app.t(
                        "Игру запускает официальный клиент Ubisoft. При первом запуске он установится сам и один раз попросит войти.",
                        "Ubisoft's own client starts the game. On the first start it installs itself and asks you to sign in once.",
                    ),
                    15,
                    theme::SOFT,
                ));
            }
            let options = app.settings.launch_options.get(&id).map(String::as_str).unwrap_or("");
            body = body.push(
                column![
                    label(app.t("Параметры запуска, как в Steam", "Launch options, as in Steam"), 14, theme::SOFT),
                    text_input("MANGOHUD=1 gamemoderun %command%", options)
                        .on_input(move |line| Message::LaunchOptions(id, line))
                        .padding(10)
                        .size(15)
                        .style(theme::input),
                ]
                .spacing(6),
            );
        }
        let free = !busy && app.download(id).is_none();
        let tools = if app.confirm_remove == Some(id) {
            row![
                label(app.t("Удалить файлы игры? Сохранения и моды останутся.", "Delete the game's files? Saves and mods stay."), 15, theme::TEXT),
                button(text(app.t("Удалить", "Delete")).size(15)).padding([10, 16]).style(theme::danger).on_press(Message::Remove(id)),
                action(app.t("Отмена", "Cancel"), Some(Message::AskRemove(None))),
            ]
        } else {
            row![
                action(app.t("Проверить файлы", "Check files"), (free && app.installed(id).is_some()).then_some(Message::Verify(id))),
                action(
                    app.t("Настройки игры", "Game's settings program"),
                    (free && app.running.is_none() && app.installed(id).is_some()).then_some(Message::GameSettings(id)),
                ),
                action(app.t("Открыть папку", "Open folder"), Some(Message::OpenFolder(id))),
                action(app.t("Удалить игру", "Remove game"), (!busy).then_some(Message::AskRemove(Some(id)))),
            ]
        };
        body = body
            .push(tools.spacing(10).align_y(Alignment::Center).wrap())
            .push(label(install.path.display().to_string(), 13, theme::MUTED));
    }
    scrollable(column![head, body]).style(theme::scroll).height(Fill).into()
}

fn progress<'a>(app: &App, download: &Download) -> El<'a> {
    let paused = download.phase != Phase::Running;
    let left = match download.phase {
        Phase::Queued => app.t("В очереди", "Queued").to_owned(),
        Phase::Paused if download.pid.is_some() => app.t("Останавливаю\u{2026}", "Stopping\u{2026}").to_owned(),
        Phase::Paused => app.t("Пауза", "Paused").to_owned(),
        Phase::Running if download.total == 0 => app.t("Подготовка\u{2026}", "Preparing\u{2026}").to_owned(),
        Phase::Running => match download.speed.bytes_per_second() {
            Some(speed) if speed > 0 => {
                let left = (download.total - download.done.min(download.total)) / speed;
                format!("{}/{} \u{b7} {}", size(app, speed), app.t("с", "s"), duration(app, left))
            }
            _ => String::new(),
        },
    };
    let amount = if download.total > 0 {
        format!("{} / {}", size(app, download.done), size(app, download.total))
    } else {
        String::new()
    };
    let mut column = column![
        progress_bar(0.0..=1.0, download.fraction()).girth(8).style(theme::bar(paused)),
        row![label(left, 14, theme::SOFT), space().width(Fill), label(amount, 14, theme::SOFT)],
    ]
    .spacing(8);
    if let Some(error) = &download.error {
        column = column.push(label(error.clone(), 14, theme::BAD));
    }
    column.into()
}

fn downloads(app: &App) -> El<'_> {
    let mut list = column![title(app.t("Загрузки", "Downloads"), 26)].spacing(14).padding([20, 28]);
    if app.downloads.is_empty() {
        list = list.push(label(app.t("Сейчас ничего не загружается", "Nothing is being downloaded"), 16, theme::MUTED));
    }
    for download in &app.downloads {
        let id = download.id;
        let toggle = if download.phase == Phase::Paused {
            action(app.t("Продолжить", "Resume"), download.pid.is_none().then_some(Message::Resume(id)))
        } else {
            action(app.t("Пауза", "Pause"), Some(Message::Pause(id)))
        };
        // Nothing on disk depends on it: it can just leave the list.
        let idle = download.phase == Phase::Paused && download.pid.is_none();
        let loose = app.installs.0.get(&id).is_none_or(|install| install.complete);
        let drop = (idle && loose).then(|| action(app.t("Убрать", "Remove from list"), Some(Message::Drop(id))));
        let what = if download.verify { app.t("проверка файлов", "checking files") } else { "" };
        list = list.push(
            container(
                column![
                    row![
                        column![
                            button(title(download.name.as_str(), 17)).padding(0).style(theme::link).on_press(Message::Open(Page::Game(id))),
                            label(what, 13, theme::MUTED),
                        ]
                        .width(Fill),
                        drop,
                        toggle,
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    progress(app, download),
                ]
                .spacing(10),
            )
            .padding(18)
            .style(theme::filled(theme::PANEL, 10.0)),
        );
    }
    scrollable(list).style(theme::scroll).height(Fill).into()
}

fn settings(app: &App) -> El<'_> {
    let line = |name: &'static str, control: El<'static>| -> El<'static> {
        row![label(name, 15, theme::TEXT).width(260), control].spacing(16).align_y(Alignment::Center).into()
    };
    let ru = app.settings.language == "ru";
    let t = |a: &'static str, b: &'static str| if ru { a } else { b };
    let section = |name: &'static str, lines: Vec<El<'static>>| -> El<'static> {
        container(column![title(name, 18)].extend(lines).spacing(16)).padding(20).width(Fill).style(theme::filled(theme::PANEL, 10.0)).into()
    };
    let choice = |name: &'static str, code: &'static str| {
        button(text(name).size(15)).padding([9, 14]).style(theme::tab(app.settings.language == code)).on_press(Message::Language(code))
    };
    let newest = t("Самая новая GE-Proton", "Newest GE-Proton").to_owned();
    let mut protons = vec![newest.clone()];
    protons.extend(app.protons.iter().cloned());
    let proton = app.settings.proton.clone().filter(|p| app.protons.contains(p)).unwrap_or(newest);
    let language = GAME_LANGUAGES.iter().find(|l| l.0 == app.settings.game_language).copied();

    let idle = app.running.is_none();
    let state = match (app.connect_installed, app.connect_signed_in) {
        (_, true) => t("Установлен, вход выполнен", "Installed and signed in"),
        (true, false) => t("Установлен, вход не выполнен", "Installed, not signed in"),
        (false, false) => t("Не установлен. Установится при первом запуске игры", "Not installed. It is installed when a game first starts"),
    };
    let mut client = row![].spacing(10);
    if !app.connect_signed_in {
        client = client.push(action(t("Установить и войти", "Install and sign in"), idle.then_some(Message::ConnectSignIn)));
    }
    if app.connect_installed {
        client = client.push(action(t("Открыть", "Open"), idle.then_some(Message::ConnectOpen)));
    } else {
        client = client.push(action(t("Установить из файла\u{2026}", "Install from a file\u{2026}"), idle.then_some(Message::ConnectFromFile)));
    }

    let page = column![
        title(t("Настройки", "Settings"), 26),
        section(t("Программа", "Program"), vec![
            line(t("Язык", "Language"), row![choice("Русский", "ru"), choice("English", "en")].spacing(6).into()),
            line(
                t("Аккаунт Ubisoft", "Ubisoft account"),
                row![
                    label(app.library.account.clone(), 15, theme::SOFT),
                    action(t("Выйти", "Sign out"), Some(Message::SignOut)),
                ]
                .spacing(14)
                .align_y(Alignment::Center)
                .into(),
            ),
        ]),
        section(t("Игры", "Games"), vec![
            line(
                t("Папка для новых игр", "Folder for new games"),
                row![label(app.settings.install_root.display().to_string(), 14, theme::SOFT), action(t("Изменить\u{2026}", "Change\u{2026}"), Some(Message::PickRoot))]
                    .spacing(14).align_y(Alignment::Center).into(),
            ),
            line(
                t("Язык игр", "Language of games"),
                pick_list(GAME_LANGUAGES, language, Message::GameLanguage).text_size(15).padding(10).style(theme::pick).into(),
            ),
            line(
                t("Уже установленная игра", "A game already on disk"),
                action(t("Указать папку\u{2026}", "Locate\u{2026}"), Some(Message::Locate)).into(),
            ),
        ]),
        section(t("Запуск", "Starting games"), vec![
            line("Proton", pick_list(protons, Some(proton), Message::Proton).text_size(15).padding(10).style(theme::pick).into()),
            line("Ubisoft Connect", column![label(state, 14, theme::SOFT), client].spacing(10).into()),
        ]),
        label(
            t(
                "OpenUbi \u{2014} независимый проект на основе Optima и openbnet (GPL-3.0). Не связан с Ubisoft.",
                "OpenUbi is an independent project based on Optima and openbnet (GPL-3.0). Not affiliated with Ubisoft.",
            ),
            13,
            theme::MUTED,
        ),
    ]
    .spacing(16)
    .padding([20, 28]);
    scrollable(page).style(theme::scroll).height(Length::Fill).into()
}

fn size(app: &App, bytes: u64) -> String {
    let (gb, mb) = if app.settings.language == "ru" { ("ГБ", "МБ") } else { ("GB", "MB") };
    let bytes = bytes as f64;
    if bytes >= 1e9 { format!("{:.2} {gb}", bytes / 1e9) } else { format!("{:.1} {mb}", bytes / 1e6) }
}

fn duration(app: &App, seconds: u64) -> String {
    let (h, m, s) = if app.settings.language == "ru" { ("ч", "мин", "с") } else { ("h", "min", "s") };
    match seconds {
        3600.. => format!("{} {h} {} {m}", seconds / 3600, seconds % 3600 / 60),
        60.. => format!("{} {m}", seconds / 60),
        _ => format!("{seconds} {s}"),
    }
}
