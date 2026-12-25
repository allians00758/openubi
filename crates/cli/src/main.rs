// SPDX-License-Identifier: GPL-3.0-or-later
//! The commands of OpenUbi alone, for plugins and scripts.

fn main() {
    std::process::exit(openubi_engine::cli::run());
}
