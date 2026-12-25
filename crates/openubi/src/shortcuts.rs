// SPDX-License-Identifier: GPL-3.0-or-later
//! Entries for games in the application menu and in Steam.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::jobs::program;

fn entry(product_id: u32, name: &str, program: &Path, icon: Option<&Path>) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect::<String>().replace('\\', "\\\\");
    // Quoted as the desktop entry specification asks: for the command line
    // first, then once more as a string.
    let quoted: String = program
        .to_string_lossy()
        .chars()
        .flat_map(|c| match c {
            '"' | '`' | '$' | '\\' => vec!['\\', c],
            '%' => vec!['%', '%'],
            c => vec![c],
        })
        .collect::<String>()
        .replace('\\', "\\\\");
    let icon = icon.map_or("openubi".into(), |icon| icon.to_string_lossy());
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{quoted}\" play {product_id}\nIcon={icon}\nCategories=Game;\nTerminal=false\n"
    )
}

fn write(product_id: u32, name: &str, icon: Option<PathBuf>) -> Result<PathBuf> {
    let dir = dirs::data_dir().context("no data folder")?.join("applications");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("openubi-{product_id}.desktop"));
    std::fs::write(&path, entry(product_id, name, &program(), icon.as_deref()))?;
    // Desktops, and Steam, take only executable ones.
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    Ok(path)
}

pub fn remove(product_id: u32) {
    if let Some(dir) = dirs::data_dir() {
        let _ = std::fs::remove_file(dir.join(format!("applications/openubi-{product_id}.desktop")));
    }
}

/// Puts the game in the application menu and asks the running Steam to add
/// that entry, the way SteamOS's own `steamos-add-to-steam` does.
pub fn add_to_steam(product_id: u32, name: &str, icon: Option<PathBuf>) -> Result<()> {
    let path = write(product_id, name, icon.filter(|icon| icon.exists()))?;
    let quiet = |command: &mut Command| {
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop)
    };
    if quiet(Command::new("steamos-add-to-steam").arg(&path)).is_ok() {
        return Ok(());
    }
    std::fs::write("/tmp/addnonsteamgamefile", "").ok();
    let url = format!("steam://addnonsteamgame/{}", percent(&path.to_string_lossy()));
    quiet(Command::new("steam").arg(url)).context("Steam was not found")
}

fn percent(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

pub fn open_folder(path: &Path) {
    let _ = Command::new("xdg-open").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_quote_the_program_and_keep_to_their_lines() {
        let text = entry(7, "A\nExec=evil", Path::new("/home/deck/My Apps/OpenUbi 100%.AppImage"), None);
        assert!(text.contains("Name=AExec=evil\n"));
        assert!(text.contains("Exec=\"/home/deck/My Apps/OpenUbi 100%%.AppImage\" play 7\n"));
    }

    #[test]
    fn addresses_are_encoded() {
        assert_eq!(percent("/a b"), "%2Fa%20b");
    }
}
