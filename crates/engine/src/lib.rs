// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything between the interface and Ubisoft: the account session, the
//! library, downloads, and starting games through the official client.
//!
//! Built on Optima (Copyright (C) 2026 Starkka15, GPL-3.0-or-later).

pub mod auth;
pub mod cli;
pub mod config;
pub mod connect;
pub mod demux;
pub mod games;
pub mod install;
pub mod launch;
pub mod login;
pub mod proto;
pub mod session;
pub mod steam_login;
pub mod store;

pub use openubi_runner::{options, proton};
