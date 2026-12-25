// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs the test server for looking at the program by hand; prints what to
//! put in the environment. Games and pictures are made up.

#[path = "../tests/support/mod.rs"]
mod support;

use support::{noise, Product, Server, State};

fn main() {
    let covers = std::env::args().nth(1);
    let names = [
        "Harbor of Lanterns", "Red Dune Rally", "Northwatch", "The Clockwork Orchard", "Tidebreakers",
        "Paper Kingdoms", "Skyline Drifters", "Ashfall Valley", "Signal Lost", "Quiet Mountain", "Copper Fleet", "Moth and Moon",
    ];
    let products = names
        .iter()
        .enumerate()
        .map(|(i, name)| Product {
            id: 100 + i as u32,
            name: name.to_string(),
            owned: true,
            version: (i != 8).then(|| {
                (format!("v{i}"), vec![("game.exe".into(), noise(i as u64, 90_000)), ("data.pak".into(), noise(77, 60_000_000))])
            }),
            cover: covers.as_ref().and_then(|dir| std::fs::read(format!("{dir}/{i}.png")).ok()),
        })
        .collect();
    let server = Server::start(State { products, delay: std::time::Duration::from_millis(1500), corrupt: None, ..Default::default() });
    println!("OPENUBI_FAKE_HTTP={} OPENUBI_FAKE_DEMUX={}", server.http, server.demux);
    loop {
        std::thread::park();
    }
}
