// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Starkka15 (reading product configurations, from Optima)

//! The library: the games the account owns, as Ubisoft's ownership service
//! lists them, and what their configurations say.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;

use crate::config::{data_dir, write_private};
use crate::demux::Demux;
use crate::session;

/// Where the client's own pictures of games are.
#[cfg(not(feature = "fake-server"))]
fn assets() -> String {
    "https://static3.cdn.ubi.com/orbit/uplay_launcher_3_0/assets/".to_string()
}
#[cfg(feature = "fake-server")]
fn assets() -> String {
    format!("{}/assets/", std::env::var("OPENUBI_FAKE_HTTP").expect("OPENUBI_FAKE_HTTP"))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Game {
    pub product_id: u32,
    pub name: String,
    /// The current version, `None` when Ubisoft has no build of its own (a
    /// copy linked from Steam, or a delisted game).
    pub manifest: Option<String>,
    pub cover: Option<String>,
    pub background: Option<String>,
    pub logo: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub account: String,
    pub games: Vec<Game>,
}

impl Library {
    /// The library as of the last refresh.
    pub fn cached() -> Option<Library> {
        let text = std::fs::read_to_string(data_dir().ok()?.join("library.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn forget() {
        if let Ok(dir) = data_dir() {
            let _ = std::fs::remove_file(dir.join("library.json"));
        }
    }
}

/// Asks Ubisoft for the library, and keeps it for [`Library::cached`].
pub async fn refresh() -> Result<Library> {
    let (mut demux, _) = session::connect().await?;
    let games = owned(&mut demux).await?;
    // Signed out in the meantime: nothing of the account is kept.
    let account = crate::config::load_auth()?.ok_or(session::SignInNeeded)?.name_on_platform;
    let library = Library { account, games };
    write_private(&data_dir()?.join("library.json"), &serde_json::to_string(&library)?)?;
    Ok(library)
}

async fn owned(demux: &mut Demux) -> Result<Vec<Game>> {
    // Type 0 is a base game; the rest are DLC, passes and catalog entries.
    let owned: Vec<_> = demux
        .owned_games()
        .await?
        .into_iter()
        .filter(|g| g.owned.unwrap_or(false) && g.product_type.unwrap_or(0) == 0)
        .collect();
    let missing: Vec<u32> = owned
        .iter()
        .filter(|g| g.latest_manifest.as_deref().unwrap_or("").is_empty())
        .map(|g| g.product_id)
        .collect();
    let resolved = demux.get_latest_manifests(&missing).await.unwrap_or_else(|e| {
        eprintln!("[library] some versions could not be read: {e:#}");
        Default::default()
    });
    let mut games: Vec<Game> = owned
        .into_iter()
        .map(|g| {
            let about = describe(g.configuration.as_deref().unwrap_or(""));
            Game {
                product_id: g.product_id,
                name: about.name.unwrap_or_else(|| format!("#{}", g.product_id)),
                manifest: g
                    .latest_manifest
                    .filter(|m| !m.is_empty())
                    .or_else(|| resolved.get(&g.product_id).cloned()),
                cover: about.cover,
                background: about.background,
                logo: about.logo,
            }
        })
        .collect();
    games.sort_by_key(|g| g.name.to_lowercase());
    Ok(games)
}

#[derive(Default)]
struct About {
    name: Option<String>,
    cover: Option<String>,
    background: Option<String>,
    logo: Option<String>,
}

fn parse(config: &str) -> Option<Value> {
    // YAML allows no tabs for indentation, but some configurations have them.
    serde_yaml::from_str(&config.replace('\t', " ")).ok()
}

fn describe(config: &str) -> About {
    let Some(v) = parse(config) else { return About::default() };
    let picture = |key: &str| {
        let file = localized(&v, key)?;
        // A plain file name only: this becomes part of an address.
        let plain = !file.is_empty()
            && !file.starts_with('.')
            && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        plain.then(|| assets() + &file)
    };
    About {
        name: game_name(&v),
        cover: picture("thumb_image"),
        background: picture("background_image"),
        logo: picture("logo_image"),
    }
}

/// `root[key]`, looked up in the default texts when it names one of them.
fn localized(v: &Value, key: &str) -> Option<String> {
    let raw = v.get("root")?.get(key)?.as_str()?;
    let text = v
        .get("localizations")
        .and_then(|l| l.get("default"))
        .and_then(|d| d.get(raw))
        .and_then(Value::as_str)
        .unwrap_or(raw);
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// `root.name` is often a key into the texts, or a placeholder; the
/// installer's identifier and the sort name stand in then.
fn game_name(v: &Value) -> Option<String> {
    let placeholder = |s: &str| {
        let s = s.to_lowercase();
        matches!(s.as_str(), "gamename" | "game_name" | "name" | "thumbimage" | "")
            || (s.starts_with('l') && s.len() > 1 && s[1..].chars().all(|c| c.is_ascii_digit()))
    };
    let root = v.get("root")?;
    localized(v, "name")
        .filter(|n| !placeholder(n))
        .or_else(|| Some(root.get("installer")?.get("game_identifier")?.as_str()?.trim().to_string()))
        .or_else(|| Some(root.get("sort_string")?.as_str()?.trim().to_string()))
        .filter(|n| !n.is_empty())
}

/// What `product_id` is called, and its launch exe, from its configuration.
pub fn name_and_exe(config: &str) -> (Option<String>, Option<String>) {
    match parse(config) {
        Some(v) => (game_name(&v), first_executable(&v)),
        None => (None, None),
    }
}

/// The version of a product to install.
pub async fn latest_manifest(demux: &mut Demux, listed: Option<String>, product_id: u32) -> Result<String> {
    match listed.filter(|m| !m.is_empty()) {
        Some(m) => Ok(m),
        None => demux.get_latest_manifest(product_id).await?.with_context(|| {
            format!("Ubisoft has no build of product {product_id}: this copy is linked from Steam or delisted")
        }),
    }
}

/// Recursively collect every `relative:` value that names a `.exe`, in document
/// order — the game's launch executables live under
/// `start_game.{online,offline}.executables[].relative` (nesting varies by
/// title, so we walk the whole tree).
fn collect_executables(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Mapping(m) => {
            for (k, val) in m {
                if k.as_str() == Some("relative") {
                    if let Some(s) = val.as_str() {
                        if s.to_lowercase().ends_with(".exe") && !out.contains(&s.to_string()) {
                            out.push(s.to_string());
                        }
                    }
                }
                collect_executables(val, out);
            }
        }
        Value::Sequence(seq) => {
            for item in seq {
                collect_executables(item, out);
            }
        }
        _ => {}
    }
}

/// Pick the launch exe from a product configuration: prefer a single-player exe
/// (…SP.exe) over multiplayer, else the first.
fn first_executable(v: &Value) -> Option<String> {
    let mut exes = Vec::new();
    collect_executables(v, &mut exes);
    exes.iter()
        .find(|e| {
            let u = e.to_uppercase();
            u.contains("SP") && !u.contains("MP")
        })
        .cloned()
        .or_else(|| exes.first().cloned())
}

/// Find the settings/config executable named in a product configuration — the
/// entry whose sibling `internal_name`/description marks it as the Settings app.
pub fn find_settings_exe(config: &str) -> Option<String> {
    let v = parse(config)?;
    let mut found = None;
    walk_for_settings(&v, &mut found);
    found
}

fn walk_for_settings(v: &Value, found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    match v {
        Value::Mapping(m) => {
            // Does THIS mapping name an exe and mark itself as the settings app?
            let rel = m
                .iter()
                .find(|(k, _)| k.as_str() == Some("relative"))
                .and_then(|(_, val)| val.as_str());
            if let Some(rel) = rel {
                if rel.to_lowercase().ends_with(".exe") {
                    let is_settings = m.iter().any(|(k, val)| {
                        let kn = k.as_str().unwrap_or("").to_lowercase();
                        let vs = val.as_str().unwrap_or("").to_lowercase();
                        (kn.contains("internal_name")
                            || kn.contains("description")
                            || kn == "name")
                            && (vs.contains("setting") || vs.contains("config"))
                    });
                    if is_settings {
                        *found = Some(rel.to_string());
                        return;
                    }
                }
            }
            for (_, val) in m {
                walk_for_settings(val, found);
            }
        }
        Value::Sequence(seq) => {
            for item in seq {
                walk_for_settings(item, found);
            }
        }
        _ => {}
    }
}

/// Fallback: scan the install dir for an exe that looks like a settings/config app
/// (name contains "settings" or "config"), excluding installer/redistributable
/// junk. Prefers the shallowest match.
pub fn find_settings_exe_on_disk(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    let mut matches: Vec<std::path::PathBuf> = Vec::new();
    while let Some(d) = stack.pop() {
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !name.ends_with(".exe") {
                continue;
            }
            let looks_settings = name.contains("setting") || name.contains("config");
            let is_junk = ["vcredist", "vc_redist", "dxsetup", "directx", "redist", "unins"]
                .iter()
                .any(|j| name.contains(j))
                || p.to_string_lossy().to_lowercase().contains("support/installs");
            if looks_settings && !is_junk {
                matches.push(p);
            }
        }
    }
    matches.into_iter().min_by_key(|p| p.components().count())
}

/// Recursively search `root` for a file named `base` (the exe basename). Used when
/// the product config's `executables.relative` path doesn't match the actual
/// on-disk layout (e.g. the exe sits in a System/ subdir). Returns the first match.
pub fn find_exe_in(root: &std::path::Path, base: &std::ffi::OsStr) -> Option<std::path::PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    let mut matches: Vec<std::path::PathBuf> = Vec::new();
    while let Some(d) = stack.pop() {
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(_) => continue, // unreadable dir: skip, keep searching
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name() == Some(base) {
                matches.push(p);
            }
        }
    }
    // Prefer the shallowest match — the main-game exe (e.g. System/foo.exe) over a
    // deeper multiplayer copy (e.g. Versus/System/foo.exe).
    matches
        .into_iter()
        .min_by_key(|p| p.components().count())
}

/// Pick the main game exe by scanning the install dir, for titles whose config
/// lists no relative exe (they resolve it from a registry key — e.g. Watch_Dogs →
/// bin/Watch_Dogs.exe). Skips installers/redistributables and support dirs, then
/// takes the largest remaining exe (the game binary is invariably the biggest).
pub fn find_main_exe(root: &std::path::Path) -> Option<std::path::PathBuf> {
    const JUNK: &[&str] = &[
        "vcredist", "vc_redist", "dxsetup", "d3d", "directx", "redist", "unins",
        "setup", "netfx", "dotnet", "clwireg", "uplayinstaller", "firewall",
        "gdfinstall", "install", "crashreport", "activation", "cleanup", "helper",
    ];
    let mut stack = vec![root.to_path_buf()];
    let mut best: Option<(u64, std::path::PathBuf)> = None;
    while let Some(d) = stack.pop() {
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
            if !name.ends_with(".exe") {
                continue;
            }
            let path_l = p.to_string_lossy().to_lowercase();
            // Skip redistributables/installers and anything under a support/ tree.
            if path_l.contains("/support/") || JUNK.iter().any(|j| name.contains(j)) {
                continue;
            }
            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if best.as_ref().map(|(s, _)| size > *s).unwrap_or(true) {
                best = Some((size, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "version: 2.0
root:
  name: l1
  thumb_image: l2
  background_image: bg_ac4.jpg
  logo_image: ../../evil.png
  start_game:
    online:
      executables:
        - path:
            relative: AC4BFMP.exe
        - path:
            relative: AC4BFSP.exe
localizations:
  default:
    l1: Assassin's Creed IV Black Flag
    l2: thumb_ac4.jpg
";

    #[test]
    #[cfg(not(feature = "fake-server"))]
    fn reads_name_pictures_and_exe() {
        let about = describe(CONFIG);
        assert_eq!(about.name.as_deref(), Some("Assassin's Creed IV Black Flag"));
        assert_eq!(about.cover.unwrap(), assets() + "thumb_ac4.jpg");
        assert_eq!(about.background.unwrap(), assets() + "bg_ac4.jpg");
        assert_eq!(about.logo, None, "only plain file names become addresses");
        assert_eq!(name_and_exe(CONFIG).1.as_deref(), Some("AC4BFSP.exe"));
    }

    #[test]
    fn placeholders_are_not_names() {
        let v = parse("root:\n  name: GAMENAME\n  installer:\n    game_identifier: Far Cry 3\n").unwrap();
        assert_eq!(game_name(&v).as_deref(), Some("Far Cry 3"));
        assert_eq!(describe("not: [valid").name, None);
    }
}
