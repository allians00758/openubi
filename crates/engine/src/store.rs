// SPDX-License-Identifier: GPL-3.0-or-later
//! What is kept between runs: the settings, and where games are installed.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::config::data_dir;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Language of the interface: `ru` or `en`.
    pub language: String,
    /// New games get a folder in here.
    pub install_root: PathBuf,
    /// Name of the chosen Proton; the newest GE-Proton when `None`.
    pub proton: Option<String>,
    /// Language games are set up in where they offer it, such as `ru-RU`.
    pub game_language: String,
    pub favorites: BTreeSet<u32>,
    /// Steam-style launch options by product.
    pub launch_options: BTreeMap<u32, String>,
}

impl Default for Settings {
    fn default() -> Self {
        let russian = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
            .is_some_and(|v| v.starts_with("ru"));
        Self {
            language: if russian { "ru" } else { "en" }.into(),
            install_root: dirs::home_dir().unwrap_or_default().join("Games/OpenUbi"),
            proton: None,
            game_language: if russian { "ru-RU" } else { "en-US" }.into(),
            favorites: Default::default(),
            launch_options: Default::default(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        read("settings.json")
    }

    pub fn save(&self) -> Result<()> {
        write("settings.json", self)
    }
}

/// A game on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Install {
    pub path: PathBuf,
    pub name: String,
    /// The version it has, or is being brought to.
    pub manifest: String,
    /// `false` from the start of a download or update until its end.
    pub complete: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Installs(pub BTreeMap<u32, Install>);

impl Installs {
    pub fn load() -> Self {
        read("installs.json")
    }

    /// Changes the list under a lock, since the interface, a download and a
    /// running game are processes of their own.
    pub fn update(change: impl FnOnce(&mut Installs)) -> Result<()> {
        let lock = std::fs::File::create(data_dir()?.join("installs.lock"))?;
        lock.lock().context("locking the list of installed games")?;
        let mut installs = Installs::load();
        change(&mut installs);
        write("installs.json", &installs)
    }
}

fn read<T: Default + serde::de::DeserializeOwned>(name: &str) -> T {
    let Ok(dir) = data_dir() else { return T::default() };
    let path = dir.join(name);
    let Ok(text) = std::fs::read_to_string(&path) else { return T::default() };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        // Set aside rather than overwritten by the next save.
        eprintln!("[store] {} is damaged ({e}); starting afresh", path.display());
        let _ = std::fs::rename(&path, path.with_extension("json.damaged"));
        T::default()
    })
}

fn write<T: Serialize>(name: &str, value: &T) -> Result<()> {
    crate::config::write_private(&data_dir()?.join(name), &serde_json::to_string_pretty(value)?)
}

/// The folder a game named `name` gets under `root`: its name without what
/// Windows paths do not allow, as the game sees the folder through Wine.
pub fn folder_for(root: &Path, product_id: u32, name: &str) -> PathBuf {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(c, '\u{2122}' | '\u{ae}' | '\u{a9}'))
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_matches(['.', ' ']);
    let clean = if clean.is_empty() { product_id.to_string() } else { clean.to_string() };
    root.join(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_valid_on_windows() {
        let root = Path::new("/g");
        assert_eq!(folder_for(root, 1, "Assassin's Creed\u{ae} IV: Black Flag\u{2122}"), root.join("Assassin's Creed IV Black Flag"));
        assert_eq!(folder_for(root, 2, "../../etc"), root.join("etc"));
        assert_eq!(folder_for(root, 3, "..."), root.join("3"));
    }
}
