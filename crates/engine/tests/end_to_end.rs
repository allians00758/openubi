// SPDX-License-Identifier: GPL-3.0-or-later
//! `cargo test -p openubi-engine --features fake-server --test end_to_end`

mod support;

use openubi_engine::{auth, cli, config, games, install, proto, session, store};
use std::sync::atomic::Ordering;
use support::{noise, Product, Server, State, TICKET};

fn product(id: u32, name: &str, version: &str, files: &[(&str, Vec<u8>)]) -> Product {
    Product {
        id,
        name: name.into(),
        owned: true,
        version: Some((version.into(), files.iter().map(|(n, c)| (n.to_string(), c.clone())).collect())),
        cover: None,
    }
}

async fn install(id: u32, dir: &std::path::Path, verify: bool) -> anyhow::Result<()> {
    let (mut demux, ticket) = session::connect().await?;
    let version = games::latest_manifest(&mut demux, None, id).await?;
    install::install_game(&mut demux, &ticket, id, &version, "Test", dir, verify, false, "ru-RU").await
}

// One test, since the server's address and the data folder are in the
// environment, which all tests of a process share.
#[tokio::test(flavor = "multi_thread")]
async fn sign_in_list_download_update_repair_remove() {
    let data = tempfile::tempdir().unwrap();
    let big = noise(1, 3_000_000);
    let server = Server::start(State {
        products: vec![
            product(10, "Alpha", "aa01", &[
                ("game.exe", noise(2, 70_000)),
                ("data\\big.pak", big.clone()),
                ("data\\old.pak", noise(3, 1000)),
                ("empty.txt", vec![]),
            ]),
            Product { owned: false, ..product(11, "Not mine", "bb01", &[]) },
            Product { version: None, ..product(12, "Steam copy", "", &[]) },
        ],
        ..Default::default()
    });
    // SAFETY: nothing else runs yet that reads the environment.
    unsafe {
        std::env::set_var("OPENUBI_DATA_DIR", data.path());
        std::env::set_var("OPENUBI_FAKE_HTTP", &server.http);
        std::env::set_var("OPENUBI_FAKE_DEMUX", &server.demux);
    }

    // Without a session the user is asked to sign in.
    let error = games::refresh().await.unwrap_err();
    assert!(error.downcast_ref::<session::SignInNeeded>().is_some());

    let signed_in = cli::sign_in_with_ticket(&format!("Authorization: ubi_v1 t={TICKET}")).await.unwrap();
    assert_eq!(signed_in.name_on_platform, "DeckPlayer");
    cli::sign_in(&signed_in).unwrap();

    let library = games::refresh().await.unwrap();
    assert_eq!(library.games.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Alpha", "Steam copy"]);
    assert_eq!(library.games[0].manifest.as_deref(), Some("aa01"));
    assert_eq!(library.games[1].manifest, None);
    assert_eq!(games::Library::cached().unwrap(), library);

    // The rate-limited exchange happens once, not for every connection.
    let exchanges = server.exchanges.load(Ordering::SeqCst);
    games::refresh().await.unwrap();
    assert_eq!(server.exchanges.load(Ordering::SeqCst), exchanges);

    // An expired session renews itself.
    config::forget_demux_ticket();
    let old = config::Auth { ticket: "dead".into(), expiration: "2020-01-01T00:00:00Z".into(), ..signed_in.clone() };
    config::save_auth(&old).unwrap();
    games::refresh().await.unwrap();
    assert_eq!(config::load_auth().unwrap().unwrap().ticket, TICKET);
    // So does one that Ubisoft ended early.
    config::forget_demux_ticket();
    config::save_auth(&config::Auth { ticket: "dead".into(), ..signed_in.clone() }).unwrap();
    games::refresh().await.unwrap();
    // One that cannot be renewed needs a new sign-in.
    config::forget_demux_ticket();
    let lost = config::Auth { ticket: "dead".into(), remember_me_ticket: "gone".into(), ..signed_in.clone() };
    config::save_auth(&lost).unwrap();
    let error = games::refresh().await.unwrap_err();
    assert!(error.downcast_ref::<session::SignInNeeded>().is_some(), "{error:#}");
    assert!(auth::exchange_session("dead", auth::DEMUX_APP_ID).await.is_err());
    cli::sign_in(&signed_in).unwrap();

    // A download, bit for bit.
    let dir = store::folder_for(&data.path().join("games"), 10, "Alpha");
    install(10, &dir, false).await.unwrap();
    assert_eq!(std::fs::read(dir.join("data/big.pak")).unwrap(), big);
    assert!(dir.join("empty.txt").exists());
    assert!(!dir.join(install::PENDING_MANIFEST).exists());
    assert_eq!(cli::identify(&dir).unwrap(), (10, "aa01".to_string()));
    let state = std::fs::read(dir.join("uplay_install.state")).unwrap();
    let state = <proto::download_install_state::DownloadInstallState as prost::Message>::decode(&state[..]).unwrap();
    assert_eq!(state.selected_language.as_deref(), Some("ru-RU"));

    // Nothing is loaded twice.
    let served = server.slices_served.load(Ordering::SeqCst);
    install(10, &dir, false).await.unwrap();
    assert!(server.slices_served.load(Ordering::SeqCst) <= served + 1, "only the layout probe");

    // Checking finds damage of the same size and repairs it.
    let mut damaged = big.clone();
    damaged[2_000_000] ^= 0xff;
    let modified = std::fs::metadata(dir.join("data/big.pak")).unwrap().modified().unwrap();
    std::fs::write(dir.join("data/big.pak"), &damaged).unwrap();
    std::fs::File::options().write(true).open(dir.join("data/big.pak")).unwrap().set_modified(modified).unwrap();
    install(10, &dir, true).await.unwrap();
    assert_eq!(std::fs::read(dir.join("data/big.pak")).unwrap(), big);

    // A file that was interrupted goes on where it was: six of its twelve
    // slices are there, and part of a seventh.
    std::fs::rename(dir.join("data/big.pak"), dir.join("data/big.optima-part")).unwrap();
    std::fs::write(dir.join("data/big.optima-part"), &big[..6 * 256 * 1024 + 500]).unwrap();
    let served = server.slices_served.load(Ordering::SeqCst);
    install(10, &dir, false).await.unwrap();
    assert_eq!(std::fs::read(dir.join("data/big.pak")).unwrap(), big);
    assert_eq!(server.slices_served.load(Ordering::SeqCst) - served, 6 + 1, "six slices and the layout probe");

    // An update changes files and drops one, and leaves saves alone.
    std::fs::write(dir.join("data/save.dat"), "mine").unwrap();
    let newer = noise(4, 500_000);
    server.state.lock().unwrap().products[0] =
        product(10, "Alpha", "aa02", &[("game.exe", noise(2, 70_000)), ("DATA\\big.pak", newer.clone())]);
    server.publish();
    // The archive's folder kept its old spelling on disk.
    server.state.lock().unwrap().products[0].version.as_mut().unwrap().1[1].0 = "data\\big.pak".into();
    server.publish();
    install(10, &dir, false).await.unwrap();
    assert_eq!(std::fs::read(dir.join("data/big.pak")).unwrap(), newer);
    assert!(!dir.join("data/old.pak").exists());
    assert!(dir.join("data/save.dat").exists());

    // What the CDN gets wrong is not written.
    {
        let mut state = server.state.lock().unwrap();
        state.products[0] = product(10, "Alpha", "aa03", &[("game.exe", noise(9, 70_000))]);
        state.corrupt = Some("game.exe".into());
    }
    server.publish();
    assert!(install(10, &dir, false).await.is_err());
    assert_eq!(std::fs::read(dir.join("game.exe")).unwrap(), noise(2, 70_000));

    // Removing deletes the game's files only.
    assert!(!install::remove_game(&dir).unwrap());
    assert!(!dir.join("game.exe").exists());
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["data"]);
    assert_eq!(std::fs::read_dir(dir.join("data")).unwrap().count(), 1);

    cli::sign_out().unwrap();
    assert!(config::load_auth().unwrap().is_none());
    assert!(games::Library::cached().is_none());
}
