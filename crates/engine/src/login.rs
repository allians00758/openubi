// SPDX-License-Identifier: GPL-3.0-or-later
//! Sign in on Ubisoft's real page in an ordinary browser, started with a
//! profile of its own that is deleted afterwards.
//!
//! Once signed in, the page keeps its session in `localStorage` as
//! `PRODloginData`: what Optima reads from Steam's browser and Lutris from
//! its own window.

use anyhow::{bail, Context, Result};
use openubi_weblogin::{Browser, Error, OpenOptions, Page};
use std::time::{Duration, Instant};

use crate::config::{data_dir, Auth};
use crate::steam_login::{logged_in_url, login_url, parse_login_data, session_from};

const SITE: &str = "https://connect.ubisoft.com/";

/// The browser a sign-in would use.
pub fn browser_name() -> Option<String> {
    Browser::detect().ok().map(|browser| browser.name)
}

/// Opens the sign-in page, waits for the user, and returns the session.
pub async fn via_browser() -> Result<Auth> {
    let data = tokio::task::spawn_blocking(wait_for_login).await??;
    session_from(&data).await
}

fn wait_for_login() -> Result<serde_json::Value> {
    let browser = Browser::detect()?;
    let profile_dir = data_dir()?.join(format!("sign-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile_dir);
    let result = drive(&browser, &profile_dir);
    // It holds the session.
    std::fs::remove_dir_all(&profile_dir).ok();
    result
}

fn drive(browser: &Browser, profile_dir: &std::path::Path) -> Result<serde_json::Value> {
    println!("[login] opening Ubisoft's page in {}", browser.name);
    let mut window = browser
        .open(&OpenOptions { url: login_url(), profile_dir: profile_dir.to_path_buf(), headless: false })
        .context("opening the sign-in page")?;
    let deadline = Instant::now() + Duration::from_secs(15 * 60);
    let mut moved: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if Instant::now() > deadline {
            bail!("no sign-in within 15 minutes");
        }
        let pages: Vec<Page> = match window.pages() {
            Ok(pages) if pages.is_empty() => bail!("the sign-in window was closed"),
            Ok(pages) => pages,
            Err(Error::Closed) => bail!("the sign-in window was closed"),
            Err(e) => {
                eprintln!("[login] {e}");
                continue;
            }
        };
        for page in pages.iter().filter(|page| page.url.starts_with(SITE)) {
            // Where the page sends a signed-in user does not load; its
            // neighbour does, and has the same storage.
            if page.url.starts_with("https://connect.ubisoft.com/ready") {
                if moved.is_none_or(|at| at.elapsed() > Duration::from_secs(10)) {
                    moved = Some(Instant::now());
                    let _ = window.navigate(page, &logged_in_url());
                }
                continue;
            }
            match window.local_storage(page, "PRODloginData") {
                Ok(Some(text)) => {
                    if let Some(data) = parse_login_data(&text)? {
                        let _ = window.close();
                        return Ok(data);
                    }
                }
                Ok(None) | Err(Error::Closed) => {}
                Err(e) => eprintln!("[login] {e}"),
            }
        }
    }
}
