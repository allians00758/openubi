// SPDX-License-Identifier: GPL-3.0-or-later
//! A signed-in connection to Ubisoft's Demux service.

use anyhow::{Context, Result};

use crate::config::{self, DemuxTicket};
use crate::demux::{Demux, TicketRejected};
use crate::auth;

/// There is no session, or Ubisoft no longer takes it: the user has to sign in.
#[derive(Debug)]
pub struct SignInNeeded;

impl std::fmt::Display for SignInNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not signed in to Ubisoft (run `openubi login`)")
    }
}

impl std::error::Error for SignInNeeded {}

/// Connects with the kept Demux ticket, or a new one made from the session.
/// Returns the ticket too, for reconnecting.
pub async fn connect() -> Result<(Demux, String)> {
    if config::load_auth()?.is_none_or(|auth| auth.ticket.is_empty()) {
        return Err(SignInNeeded.into());
    }
    if let Some(kept) = config::load_demux_ticket() {
        match Demux::connect(&kept.ticket).await {
            Ok(demux) => return Ok((demux, kept.ticket)),
            Err(e) if e.downcast_ref::<TicketRejected>().is_some() => config::forget_demux_ticket(),
            Err(e) => return Err(e),
        }
    }
    let ticket = new_demux_ticket().await?;
    match Demux::connect(&ticket).await {
        Ok(demux) => Ok((demux, ticket)),
        Err(e) => {
            if e.downcast_ref::<TicketRejected>().is_some() {
                config::forget_demux_ticket();
            }
            Err(e)
        }
    }
}

/// Exchanges the session for a Demux ticket, renewing the session through
/// rememberMe first when it has expired or is turned down.
async fn new_demux_ticket() -> Result<String> {
    let mut session = config::load_auth()?.ok_or(SignInNeeded)?;
    let mut renewed = false;
    if session.is_expired() {
        session = renew(&session).await?;
        renewed = true;
    }
    let exchanged = match auth::exchange_session(&session.ticket, auth::DEMUX_APP_ID).await {
        Ok(exchanged) => exchanged,
        Err(e) if renewed || !auth::is_refusal(&e) => return Err(e),
        Err(_) => {
            session = renew(&session).await?;
            auth::exchange_session(&session.ticket, auth::DEMUX_APP_ID)
                .await
                .context("exchanging the renewed session")?
        }
    };
    if config::load_auth()?.is_none() {
        return Err(SignInNeeded.into());
    }
    config::save_demux_ticket(&DemuxTicket {
        ticket: exchanged.ticket.clone(),
        expiration: exchanged.expiration,
    })?;
    Ok(exchanged.ticket)
}

/// Renews a session that has not been used for a while, so that it does not
/// run out between two uses. Returns whether it did.
pub async fn keep_alive() -> Result<bool> {
    let session = config::load_auth()?.filter(|a| !a.ticket.is_empty()).ok_or(SignInNeeded)?;
    if !session.is_expired() && config::auth_age().is_some_and(|age| age < std::time::Duration::from_secs(12 * 3600)) {
        return Ok(false);
    }
    renew(&session).await?;
    Ok(true)
}

/// Every renewal replaces the rememberMe ticket, and the old one stops
/// working: two processes that renew at once would sign each other out. So
/// they take turns, and the second uses what the first got.
async fn renew(session: &config::Auth) -> Result<config::Auth> {
    let lock = std::fs::File::create(config::data_dir()?.join("auth.lock"))?;
    let lock = tokio::task::spawn_blocking(move || lock.lock().map(|()| lock)).await??;
    let stored = config::load_auth()?.ok_or(SignInNeeded)?;
    if stored.ticket != session.ticket && !stored.is_expired() {
        return Ok(stored);
    }
    let mut result = renew_once(&stored).await;
    // One refusal can be a hiccup; signing in again is not asked for lightly.
    if result.as_ref().is_err_and(|e| e.downcast_ref::<SignInNeeded>().is_some()) && !stored.remember_me_ticket.is_empty() {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        result = renew_once(&stored).await;
    }
    drop(lock);
    result
}

async fn renew_once(session: &config::Auth) -> Result<config::Auth> {
    if session.remember_me_ticket.is_empty() {
        return Err(SignInNeeded.into());
    }
    match auth::refresh(session).await {
        Ok(mut fresh) => {
            if fresh.name_on_platform.is_empty() {
                fresh.name_on_platform = session.name_on_platform.clone();
            }
            if fresh.remember_me_ticket.is_empty() {
                fresh.remember_me_ticket = session.remember_me_ticket.clone();
            }
            // The user may have signed out, or in as someone else, meanwhile.
            if config::load_auth()?.is_none_or(|now| now.ticket != session.ticket) {
                return Err(SignInNeeded.into());
            }
            config::save_auth(&fresh)?;
            println!("[auth] session renewed");
            Ok(fresh)
        }
        Err(e) if auth::is_refusal(&e) => Err(SignInNeeded.into()),
        Err(e) => Err(e),
    }
}
