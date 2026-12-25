// SPDX-License-Identifier: GPL-3.0-or-later
//! OpenUbi: an unofficial native launcher for Ubisoft Connect games on Linux.
//! Without arguments it opens its window; with a command it is a command
//! line program (`openubi --help`).

mod app;
mod jobs;
mod media;
mod shortcuts;
#[cfg(test)]
mod snapshots;
mod theme;
mod view;

fn main() {
    if std::env::args_os().len() > 1 {
        std::process::exit(openubi_engine::cli::run());
    }
    if let Err(error) = app::run() {
        eprintln!("OpenUbi could not open its window: {error}");
        std::process::exit(1);
    }
}
