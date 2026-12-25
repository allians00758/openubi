// SPDX-License-Identifier: GPL-3.0-or-later
//! Which Proton versions are installed, and which one a launch should use.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// `PROTONPATH` value that makes umu download and use the latest GE-Proton.
pub const LATEST_GE: &str = "GE-Proton";

/// The version openbnet uses unless the user picks another one.
pub const PREFERRED: &str = "GE-Proton11-19";

/// An installed Proton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proton {
    /// Name of its folder, such as `GE-Proton11-19-x86_64`.
    pub name: String,
    pub path: PathBuf,
}

/// Every Proton installed for Steam or umu: GE-Proton first, newest version
/// first within each family.
pub fn installed() -> Vec<Proton> {
    match std::env::var_os("HOME") {
        Some(home) => installed_in(&folders(Path::new(&home))),
        None => Vec::new(),
    }
}

/// Folders that hold one Proton per subfolder.
fn folders(home: &Path) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for steam in [
        home.join(".local/share/Steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ] {
        folders.push(steam.join("compatibilitytools.d"));
        folders.push(steam.join("steamapps/common"));
    }
    folders.push(home.join(".local/share/umu/compatibilitytools"));
    folders.push(PathBuf::from("/usr/share/steam/compatibilitytools.d"));
    folders
}

fn installed_in(folders: &[PathBuf]) -> Vec<Proton> {
    // Steam's folder is usually reachable under several names.
    let mut seen = HashSet::new();
    let mut found: Vec<Proton> = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name().into_string().ok()?;
            let usable = path.join("proton").is_file() && path.join("toolmanifest.vdf").is_file();
            (usable && seen.insert(fs::canonicalize(&path).ok()?)).then_some(Proton { name, path })
        })
        .collect();
    found.sort_by_key(|proton| {
        let (family, version) = split_name(&proton.name);
        (family != LATEST_GE, family.to_owned(), Reverse(version))
    });
    found
}

/// `GE-Proton11-19-x86_64` is family `GE-Proton`, version 11, 19.
fn split_name(name: &str) -> (&str, Vec<u32>) {
    let plain = name
        .trim_end_matches("-x86_64")
        .trim_end_matches("-aarch64");
    let start = plain
        .find(|c: char| c.is_ascii_digit())
        .unwrap_or(plain.len());
    let version = plain[start..]
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect();
    (plain[..start].trim_end_matches([' ', '-']), version)
}

/// The Proton for a saved `choice` (a [`Proton::name`]). Without a choice,
/// or when it is no longer installed: [`PREFERRED`], else the newest
/// GE-Proton, else the first one installed. `None` when there is none.
pub fn choose<'a>(installed: &'a [Proton], choice: Option<&str>) -> Option<&'a Proton> {
    let (preferred_family, preferred_version) = split_name(PREFERRED);
    choice
        .and_then(|choice| installed.iter().find(|proton| proton.name == choice))
        .or_else(|| {
            installed.iter().find(|proton| {
                let (family, version) = split_name(&proton.name);
                family == preferred_family && version == preferred_version
            })
        })
        .or_else(|| installed.first())
}

/// The choice that counts for a game: its own, unless that Proton is no
/// longer installed, else the global one.
pub fn choice_for<'a>(
    installed: &[Proton],
    own: Option<&'a str>,
    global: Option<&'a str>,
) -> Option<&'a str> {
    own.filter(|own| installed.iter().any(|proton| proton.name == *own)).or(global)
}

/// `PROTONPATH` for a game, see [`choice_for`] and [`choose`]: the folder of
/// the Proton to use, or [`LATEST_GE`], which umu downloads, when none is
/// installed.
pub fn proton_path(own: Option<&str>, global: Option<&str>) -> String {
    let installed = installed();
    choose(&installed, choice_for(&installed, own, global)).map_or_else(
        || LATEST_GE.to_owned(),
        |proton| proton.path.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn install(folder: &Path, name: &str) {
        let dir = folder.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("proton"), "").unwrap();
        fs::write(dir.join("toolmanifest.vdf"), "").unwrap();
    }

    #[test]
    fn a_games_own_choice_goes_first_while_installed() {
        let installed = [Proton { name: "A".to_owned(), path: PathBuf::new() }];
        assert_eq!(choice_for(&installed, Some("A"), Some("B")), Some("A"));
        assert_eq!(choice_for(&installed, Some("gone"), Some("B")), Some("B"));
        assert_eq!(choice_for(&installed, None, None), None);
    }

    #[test]
    fn lists_each_proton_once_newest_ge_first() {
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path().join("tools");
        for name in [
            "GE-Proton11-5",
            "GE-Proton11-19-x86_64",
            "GE-Proton9-27",
            "Proton 10.0",
            "Proton 11.0",
        ] {
            install(&tools, name);
        }
        fs::create_dir_all(tools.join("Some Game")).unwrap();
        let alias = dir.path().join("alias");
        symlink(&tools, &alias).unwrap();

        let found = installed_in(&[tools, alias, dir.path().join("missing")]);
        let names: Vec<_> = found.iter().map(|proton| proton.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "GE-Proton11-19-x86_64",
                "GE-Proton11-5",
                "GE-Proton9-27",
                "Proton 11.0",
                "Proton 10.0"
            ]
        );
    }

    #[test]
    fn chooses_the_saved_then_the_preferred_then_the_newest() {
        let list = |names: &[&str]| -> Vec<Proton> {
            names
                .iter()
                .map(|name| Proton {
                    name: (*name).to_owned(),
                    path: PathBuf::from("/p").join(name),
                })
                .collect()
        };
        let all = list(&["GE-Proton11-20", "GE-Proton11-19-x86_64", "Proton 11.0"]);
        let name = |choice| choose(&all, choice).unwrap().name.as_str();
        assert_eq!(name(Some("Proton 11.0")), "Proton 11.0");
        assert_eq!(name(None), "GE-Proton11-19-x86_64");
        assert_eq!(name(Some("Removed")), "GE-Proton11-19-x86_64");
        let without = list(&["GE-Proton11-20", "GE-Proton11-1"]);
        assert_eq!(choose(&without, None).unwrap().name, "GE-Proton11-20");
        assert_eq!(choose(&[], None), None);
    }
}
