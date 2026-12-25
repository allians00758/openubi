// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds `umu-run` and Proton.
//!
//! Cut down from openbnet's `openbnet-runner` (Copyright (C) 2026 The openbnet
//! contributors, GPL-3.0-or-later): the bundled umu-launcher zipapp, the
//! Proton lookup and Steam-style launch options are theirs.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub mod options;
pub mod proton;

/// Where a distribution package installs `umu-run`.
const SYSTEM_UMU_RUN: &str = "/usr/bin/umu-run";

/// The umu-launcher zipapp, embedded so nothing has to be installed.
const BUNDLED: &[u8] = include_bytes!("../vendor/umu/umu-run");
const BUNDLED_VERSION: &str = include_str!("../vendor/umu/VERSION");
const BUNDLED_SHA256: &str = include_str!("../vendor/umu/SHA256");

pub fn bundled_version() -> &'static str {
    BUNDLED_VERSION.trim()
}

/// The system's `umu-run` when there is one, otherwise the bundled zipapp,
/// unpacked under `data_dir` on first use.
pub fn umu_run(data_dir: &Path) -> io::Result<PathBuf> {
    umu_run_with(Path::new(SYSTEM_UMU_RUN), data_dir)
}

fn umu_run_with(system: &Path, data_dir: &Path) -> io::Result<PathBuf> {
    if fs::metadata(system).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) {
        return Ok(system.to_path_buf());
    }
    let dir = data_dir.join("umu").join(bundled_version());
    let target = dir.join("umu-run");
    if fs::read(&target).is_ok_and(|bytes| is_bundled(&bytes)) {
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;
        return Ok(target);
    }
    fs::create_dir_all(&dir)?;
    // Written aside and renamed, so two launches at once never run half a file.
    let temp = dir.join(format!(".umu-run.{}.tmp", std::process::id()));
    fs::write(&temp, BUNDLED)?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o755))?;
    fs::rename(&temp, &target)?;
    Ok(target)
}

fn is_bundled(bytes: &[u8]) -> bool {
    let sum: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    sum == BUNDLED_SHA256.trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_umu_matches_its_checksum() {
        assert!(is_bundled(BUNDLED));
    }

    #[test]
    fn unpacks_once_and_repairs_a_damaged_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = umu_run_with(Path::new("/nonexistent"), dir.path()).unwrap();
        assert!(is_bundled(&fs::read(&path).unwrap()));
        fs::write(&path, b"broken").unwrap();
        let again = umu_run_with(Path::new("/nonexistent"), dir.path()).unwrap();
        assert_eq!(path, again);
        assert!(is_bundled(&fs::read(&again).unwrap()));
    }
}
