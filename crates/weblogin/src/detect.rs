// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding and classifying installed browsers.
//!
//! Everything that reads the process environment or runs a program lives in
//! the few functions at the bottom; the rest takes its inputs as arguments so
//! it can be tested without touching the environment.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::{Browser, Family, process};

/// How long `xdg-settings` and `<browser> --version` may take. Both are
/// usually instant, but `xdg-settings` is a shell script that asks the
/// desktop, which can stall.
const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

/// Program file names this crate recognises without running them, with the
/// name shown to the user. Also the order in which `PATH` is searched when
/// the desktop names no usable default browser.
const WELL_KNOWN: &[(&str, &str, Family)] = &[
    ("firefox", "Firefox", Family::Firefox),
    ("firefox-esr", "Firefox ESR", Family::Firefox),
    ("firefox-developer-edition", "Firefox Developer Edition", Family::Firefox),
    ("firefox-nightly", "Firefox Nightly", Family::Firefox),
    ("librewolf", "LibreWolf", Family::Firefox),
    ("floorp", "Floorp", Family::Firefox),
    ("zen-browser", "Zen Browser", Family::Firefox),
    ("zen", "Zen Browser", Family::Firefox),
    ("waterfox", "Waterfox", Family::Firefox),
    ("icecat", "GNU IceCat", Family::Firefox),
    ("chromium", "Chromium", Family::Chromium),
    ("chromium-browser", "Chromium", Family::Chromium),
    ("ungoogled-chromium", "Chromium", Family::Chromium),
    ("google-chrome", "Google Chrome", Family::Chromium),
    ("google-chrome-stable", "Google Chrome", Family::Chromium),
    ("google-chrome-beta", "Google Chrome Beta", Family::Chromium),
    ("google-chrome-unstable", "Google Chrome Dev", Family::Chromium),
    ("brave", "Brave", Family::Chromium),
    ("brave-browser", "Brave", Family::Chromium),
    ("brave-browser-stable", "Brave", Family::Chromium),
    ("vivaldi", "Vivaldi", Family::Chromium),
    ("vivaldi-stable", "Vivaldi", Family::Chromium),
    ("microsoft-edge", "Microsoft Edge", Family::Chromium),
    ("microsoft-edge-stable", "Microsoft Edge", Family::Chromium),
    ("microsoft-edge-beta", "Microsoft Edge Beta", Family::Chromium),
    ("helium", "Helium", Family::Chromium),
    ("helium-browser", "Helium", Family::Chromium),
    ("thorium-browser", "Thorium", Family::Chromium),
    ("cromite", "Cromite", Family::Chromium),
];

/// The browser a program file name stands for, if it is a well-known one.
pub(crate) fn classify_name(file_name: &str) -> Option<(&'static str, Family)> {
    let file_name = file_name.to_ascii_lowercase();
    WELL_KNOWN
        .iter()
        .find(|(program, _, _)| *program == file_name)
        .map(|&(_, name, family)| (name, family))
}

/// The browser a `--version` line describes, e.g. `Mozilla Firefox 161.0`
/// or `Helium 0.20.1.1 (Chromium 156.0.8078.47)`. Forks name their base
/// engine there, which is what makes unfamiliar names classifiable.
pub(crate) fn classify_version(output: &str) -> Option<(String, Family)> {
    let line = output.lines().map(str::trim).find(|line| !line.is_empty())?;
    let lower = line.to_ascii_lowercase();
    let firefox = ["firefox", "mozilla", "librewolf", "waterfox", "floorp", "icecat", "zen browser"];
    let family = if firefox.iter().any(|word| lower.contains(word)) {
        Family::Firefox
    } else if lower.contains("chromium") || lower.contains("chrome") {
        Family::Chromium
    } else {
        return None;
    };
    // The name is everything before the version number.
    let name = line
        .split_whitespace()
        .take_while(|word| !word.starts_with(|c: char| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ");
    let name = if name.is_empty() {
        match family {
            Family::Firefox => "Firefox".to_owned(),
            Family::Chromium => "Chromium".to_owned(),
        }
    } else {
        name
    };
    Some((name, family))
}

/// A regular file (after following symlinks) with any execute bit set.
pub(crate) fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The first executable `name` in the directories of `path` (a `PATH`
/// value).
pub(crate) fn find_in_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        // An empty entry would mean the current directory; never run a
        // browser from wherever the launcher happens to be started.
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable_file(candidate))
}

/// A program as written in a desktop entry or `OPENUBI_BROWSER`: a path
/// when it contains a `/`, otherwise a name looked up on `path`.
pub(crate) fn resolve_program(program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    if program.contains('/') {
        let program = PathBuf::from(program);
        is_executable_file(&program).then_some(program)
    } else {
        find_in_path(program, path)
    }
}

/// The `applications` directories desktop entries are looked up in, most
/// important first, per the XDG base directory specification.
pub(crate) fn application_dirs(
    data_home: Option<&OsStr>,
    home: Option<&OsStr>,
    data_dirs: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match data_home.filter(|value| !value.is_empty()) {
        Some(data_home) => dirs.push(PathBuf::from(data_home)),
        None => {
            if let Some(home) = home.filter(|value| !value.is_empty()) {
                dirs.push(Path::new(home).join(".local/share"));
            }
        }
    }
    match data_dirs.filter(|value| !value.is_empty()) {
        Some(data_dirs) => dirs.extend(std::env::split_paths(data_dirs)),
        None => dirs.extend([PathBuf::from("/usr/local/share"), PathBuf::from("/usr/share")]),
    }
    dirs.into_iter()
        // The specification only allows absolute paths here.
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("applications"))
        .collect()
}

/// The file for desktop-entry `id` (e.g. `firefox.desktop`) in the first of
/// `dirs` that has it.
pub(crate) fn find_desktop_file(id: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|dir| dir.join(id))
        .find(|candidate| candidate.is_file())
}

/// The `Exec=` value of a desktop entry's main group, with the
/// string-level escapes of the desktop-entry format undone.
pub(crate) fn desktop_entry_exec(contents: &str) -> Option<String> {
    let mut in_main_group = false;
    for line in contents.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main_group = line == "[Desktop Entry]";
            continue;
        }
        if !in_main_group {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "Exec" {
            return Some(unescape_string(value.trim()));
        }
    }
    None
}

/// Undoes `\s`, `\n`, `\t`, `\r` and `\\`; any other escape is left for the
/// `Exec` quoting rules.
fn unescape_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Splits an `Exec` value into arguments: whitespace separates them, double
/// quotes group them (with `\"`, `` \` ``, `\$` and `\\` escapes inside),
/// and field codes such as `%U` are dropped.
pub(crate) fn split_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args.into_iter()
        .filter(|arg| !is_field_code(arg))
        .map(|arg| arg.replace("%%", "%"))
        .collect()
}

fn is_field_code(arg: &str) -> bool {
    let mut chars = arg.chars();
    chars.next() == Some('%')
        && matches!(chars.next(), Some(c) if c != '%')
        && chars.next().is_none()
}

/// The browser program an `Exec` value starts, skipping an `env VAR=value`
/// prefix.
///
/// `None` for Flatpak and Snap launchers: Flatpaks are found by [`flatpak`],
/// and a Snap cannot be handed a profile directory on the host.
pub(crate) fn exec_program(exec: &str) -> Option<String> {
    let args = split_exec(exec);
    let mut args = args.iter().map(String::as_str).peekable();
    let mut program = args.next()?;
    if file_name(program) == "env" {
        // `env [-i] [-u NAME] VAR=value… program`
        loop {
            let next = args.next()?;
            match next {
                "-u" | "--unset" => {
                    args.next()?;
                }
                arg if arg.starts_with('-') || arg.contains('=') => {}
                arg => {
                    program = arg;
                    break;
                }
            }
        }
    }
    let name = file_name(program);
    let sandboxed = name == "flatpak"
        || name == "snap"
        || program.starts_with("/snap/")
        || program.contains("/flatpak/exports/bin/");
    (!sandboxed).then(|| program.to_owned())
}

fn file_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// The first well-known browser of `family` on `path`.
pub(crate) fn well_known(family: Family, path: Option<&OsStr>) -> Option<Browser> {
    WELL_KNOWN.iter().filter(|known| known.2 == family).find_map(|&(program, name, family)| {
        find_in_path(program, path).map(|program| Browser {
            name: name.to_owned(),
            family,
            program,
            flatpak: None,
        })
    })
}

/// Flatpak ids of browsers, which is how a Steam Deck has them.
const FLATPAKS: &[(&str, &str, Family)] = &[
    ("com.google.Chrome", "Google Chrome", Family::Chromium),
    ("org.chromium.Chromium", "Chromium", Family::Chromium),
    ("io.github.ungoogled_software.ungoogled_chromium", "Chromium", Family::Chromium),
    ("com.brave.Browser", "Brave", Family::Chromium),
    ("com.microsoft.Edge", "Microsoft Edge", Family::Chromium),
    ("com.vivaldi.Vivaldi", "Vivaldi", Family::Chromium),
    ("org.mozilla.firefox", "Firefox", Family::Firefox),
    ("io.gitlab.librewolf-community", "LibreWolf", Family::Firefox),
    ("app.zen_browser.zen", "Zen Browser", Family::Firefox),
    ("one.ablaze.floorp", "Floorp", Family::Firefox),
];

/// The first Flatpak browser of `family` installed for the system or the user.
pub(crate) fn flatpak(family: Family, path: Option<&OsStr>, home: Option<&OsStr>) -> Option<Browser> {
    let program = find_in_path("flatpak", path)?;
    let mut roots = vec![PathBuf::from("/var/lib/flatpak")];
    roots.extend(home.map(|home| Path::new(home).join(".local/share/flatpak")));
    flatpak_in(family, &roots, &program)
}

fn flatpak_in(family: Family, roots: &[PathBuf], program: &Path) -> Option<Browser> {
    FLATPAKS.iter().filter(|known| known.2 == family).find_map(|&(id, name, family)| {
        roots.iter().any(|root| root.join("app").join(id).join("current").exists()).then(|| Browser {
            name: name.to_owned(),
            family,
            program: program.to_path_buf(),
            flatpak: Some(id.to_owned()),
        })
    })
}

/// The desktop's default browser, when it is one this crate can drive.
pub(crate) fn default_browser(path: Option<&OsStr>) -> Option<Browser> {
    let mut query = Command::new(find_in_path("xdg-settings", path)?);
    query.args(["get", "default-web-browser"]);
    let id = process::output_with_timeout(query, QUERY_TIMEOUT)?;
    let dirs = application_dirs(
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("XDG_DATA_DIRS").as_deref(),
    );
    let file = find_desktop_file(id.trim(), &dirs)?;
    let exec = desktop_entry_exec(&fs::read_to_string(file).ok()?)?;
    let program = resolve_program(&exec_program(&exec)?, path)?;
    Browser::from_program(&program).ok()
}

/// What `program --version` prints, if it answers in time.
pub(crate) fn version_output(program: &Path) -> Option<String> {
    let mut command = Command::new(program);
    command.arg("--version");
    process::output_with_timeout(command, QUERY_TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_well_known_names() {
        assert_eq!(classify_name("firefox"), Some(("Firefox", Family::Firefox)));
        assert_eq!(classify_name("librewolf"), Some(("LibreWolf", Family::Firefox)));
        assert_eq!(classify_name("helium"), Some(("Helium", Family::Chromium)));
        assert_eq!(
            classify_name("google-chrome-stable"),
            Some(("Google Chrome", Family::Chromium))
        );
        assert_eq!(classify_name("Chromium"), Some(("Chromium", Family::Chromium)));
        assert_eq!(classify_name("epiphany"), None);
        assert_eq!(classify_name(""), None);
    }

    #[test]
    fn classifies_version_output() {
        assert_eq!(
            classify_version("Mozilla Firefox 161.0\n"),
            Some(("Mozilla Firefox".to_owned(), Family::Firefox))
        );
        assert_eq!(
            classify_version("Helium 0.20.1.1 (Chromium 156.0.8078.47)\n"),
            Some(("Helium".to_owned(), Family::Chromium))
        );
        assert_eq!(
            classify_version("Google Chrome 120.0.6099.109 \n"),
            Some(("Google Chrome".to_owned(), Family::Chromium))
        );
        assert_eq!(
            classify_version("Brave Browser 1.61.104 Chromium: 120.0.6099.144"),
            Some(("Brave Browser".to_owned(), Family::Chromium))
        );
        assert_eq!(
            classify_version("\nMozilla LibreWolf 130.0-1"),
            Some(("Mozilla LibreWolf".to_owned(), Family::Firefox))
        );
        assert_eq!(classify_version("Web 46.0"), None);
        assert_eq!(classify_version(""), None);
    }

    #[test]
    fn parses_exec_lines() {
        assert_eq!(split_exec("helium %U"), ["helium"]);
        assert_eq!(split_exec("/usr/bin/firefox --name firefox %u"), [
            "/usr/bin/firefox",
            "--name",
            "firefox"
        ]);
        assert_eq!(split_exec(r#""/opt/My Browser/browser" --flag "%f""#), [
            "/opt/My Browser/browser",
            "--flag"
        ]);
        assert_eq!(split_exec(r#""/a \"b\"/c" 100%%"#), [r#"/a "b"/c"#, "100%"]);
        assert_eq!(split_exec("  "), Vec::<String>::new());
        assert_eq!(split_exec(r#""""#), [""]);
    }

    #[test]
    fn finds_the_program_of_an_exec_line() {
        assert_eq!(exec_program("helium %U").as_deref(), Some("helium"));
        assert_eq!(
            exec_program(r#""/opt/My Browser/browser" %U"#).as_deref(),
            Some("/opt/My Browser/browser")
        );
        assert_eq!(
            exec_program("env MOZ_ENABLE_WAYLAND=1 GDK_BACKEND=wayland firefox %u").as_deref(),
            Some("firefox")
        );
        assert_eq!(
            exec_program("/usr/bin/env -u FOO BAR=1 brave-browser").as_deref(),
            Some("brave-browser")
        );
        assert_eq!(exec_program("env A=1"), None);
        assert_eq!(exec_program(""), None);
    }

    #[test]
    fn skips_sandboxed_launchers() {
        assert_eq!(
            exec_program(
                "/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=firefox \
                 org.mozilla.firefox @@u %u @@"
            ),
            None
        );
        assert_eq!(exec_program("flatpak run org.chromium.Chromium"), None);
        assert_eq!(exec_program("/snap/bin/firefox %u"), None);
        assert_eq!(exec_program("snap run chromium %U"), None);
        assert_eq!(
            exec_program("/var/lib/flatpak/exports/bin/org.mozilla.firefox %u"),
            None
        );
        assert_eq!(exec_program("env BAMF_DESKTOP_FILE_HINT=x /snap/bin/chromium %U"), None);
    }

    #[test]
    fn reads_exec_from_the_main_group_only() {
        let entry = "\
[Desktop Entry]
Name=Helium
Exec[de]=wrong
Exec=helium\\s--flag %U
Type=Application

[Desktop Action new-private-window]
Exec=helium --incognito
";
        assert_eq!(desktop_entry_exec(entry).as_deref(), Some("helium --flag %U"));

        let action_first = "[Desktop Action x]\nExec=nope\n[Desktop Entry]\nExec = real %u\n";
        assert_eq!(desktop_entry_exec(action_first).as_deref(), Some("real %u"));
        assert_eq!(desktop_entry_exec("[Desktop Entry]\nName=x\n"), None);
    }

    #[test]
    fn application_dirs_follow_the_xdg_defaults() {
        assert_eq!(
            application_dirs(None, Some(OsStr::new("/home/u")), None),
            [
                PathBuf::from("/home/u/.local/share/applications"),
                PathBuf::from("/usr/local/share/applications"),
                PathBuf::from("/usr/share/applications"),
            ]
        );
        assert_eq!(
            application_dirs(
                Some(OsStr::new("/data")),
                Some(OsStr::new("/home/u")),
                Some(OsStr::new("/a:relative:/b"))
            ),
            [
                PathBuf::from("/data/applications"),
                PathBuf::from("/a/applications"),
                PathBuf::from("/b/applications"),
            ]
        );
    }

    fn executable(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn resolves_programs_on_path() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let found = executable(second.path(), "firefox");
        // Not executable, so it must be passed over.
        fs::write(first.path().join("firefox"), "").unwrap();
        let path = std::env::join_paths(["", first.path().to_str().unwrap(), second.path().to_str().unwrap()])
            .unwrap();

        assert_eq!(find_in_path("firefox", Some(&path)), Some(found.clone()));
        assert_eq!(find_in_path("chromium", Some(&path)), None);
        assert_eq!(find_in_path("firefox", None), None);
        assert_eq!(resolve_program("firefox", Some(&path)), Some(found.clone()));
        assert_eq!(resolve_program(found.to_str().unwrap(), None), Some(found));
        assert_eq!(resolve_program("/nonexistent/firefox", Some(&path)), None);

        let browser = well_known(Family::Firefox, Some(&path)).unwrap();
        assert_eq!(browser.family, Family::Firefox);
        assert_eq!(browser.name, "Firefox");
    }

    #[test]
    fn finds_flatpak_browsers() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("app/org.mozilla.firefox/current")).unwrap();
        let roots = [root.path().to_path_buf()];
        let found = flatpak_in(Family::Firefox, &roots, Path::new("/usr/bin/flatpak")).unwrap();
        assert_eq!(found.flatpak.as_deref(), Some("org.mozilla.firefox"));
        assert_eq!(flatpak_in(Family::Chromium, &roots, Path::new("/usr/bin/flatpak")), None);
    }

    #[test]
    fn finds_desktop_files_in_order() {
        let home = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        fs::write(system.path().join("b.desktop"), "").unwrap();
        fs::write(home.path().join("b.desktop"), "").unwrap();
        fs::write(system.path().join("c.desktop"), "").unwrap();
        let dirs = [home.path().to_path_buf(), system.path().to_path_buf()];

        assert_eq!(find_desktop_file("b.desktop", &dirs), Some(home.path().join("b.desktop")));
        assert_eq!(find_desktop_file("c.desktop", &dirs), Some(system.path().join("c.desktop")));
        assert_eq!(find_desktop_file("a.desktop", &dirs), None);
        assert_eq!(find_desktop_file("../b.desktop", &dirs), None);
        assert_eq!(find_desktop_file("", &dirs), None);
    }
}
