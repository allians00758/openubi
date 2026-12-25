// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Starkka15

//! UbiServices sessions.
//!
//! The password is only ever typed into Ubisoft's own page (`login.rs`,
//! `steam_login.rs`); what comes here is the session ticket from it, which is
//! exchanged for tickets of other app ids and renewed with rememberMe.

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::config::Auth;

/// UbiServices session endpoint.
#[cfg(not(feature = "fake-server"))]
fn sessions_url() -> String {
    "https://public-ubiservices.ubi.com/v3/profiles/sessions".to_string()
}
#[cfg(feature = "fake-server")]
fn sessions_url() -> String {
    format!("{}/v3/profiles/sessions", std::env::var("OPENUBI_FAKE_HTTP").expect("OPENUBI_FAKE_HTTP"))
}
/// The Ubisoft Connect PC launcher application id (NOT the Nadeo/Trackmania one,
/// which is rate-limited). Games/services expect this app id from the desktop
/// client.
const UBI_APP_ID: &str = "685a3038-2b04-47ee-9c5a-6403381a46aa";
const USER_AGENT: &str = concat!("OpenUbi/", env!("CARGO_PKG_VERSION"));

/// UbiServices answered with an error.
#[derive(Debug)]
struct Refused {
    status: reqwest::StatusCode,
    message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ubisoft answered {}: {}", self.status, self.message)
    }
}

impl std::error::Error for Refused {}

/// Whether the ticket itself was turned down (401, or 400 for a malformed or
/// dead one), rather than Ubisoft being busy, rate limiting or unreachable.
pub fn is_refusal(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Refused>().is_some_and(|e| matches!(e.status.as_u16(), 400 | 401))
}

/// The `message` of an error answer, never the whole of it.
fn server_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| Some(v.get("message")?.as_str()?.chars().take(200).collect()))
        .unwrap_or_else(|| "no details".to_string())
}

/// Raw UbiServices session response (camelCase on the wire).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionResponse {
    #[serde(default)]
    ticket: String,
    #[serde(default)]
    two_factor_authentication_ticket: Option<String>,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    profile_id: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    name_on_platform: String,
    #[serde(default)]
    expiration: String,
    #[serde(default)]
    remember_me_ticket: String,
}

enum LoginOutcome {
    Session(Auth),
    TwoFactorRequired,
}

fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(20))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .context("building http client")
}

fn to_auth(r: SessionResponse) -> Auth {
    Auth {
        ticket: r.ticket,
        session_id: r.session_id,
        profile_id: r.profile_id,
        user_id: r.user_id,
        name_on_platform: r.name_on_platform,
        expiration: r.expiration,
        remember_me_ticket: r.remember_me_ticket,
    }
}

/// The app id whose ticket the Demux `uplay_pc` auth accepts (same one
/// ubisoft-demux-node uses). A browser ticket is issued for the *web* app, so we
/// re-request a session for this app id using the existing ticket as bearer.
pub const DEMUX_APP_ID: &str = "f68a4bb5-608a-4ff2-8123-be8ef797e0a6";

/// Exchange a valid `ubi_v1` ticket for a **complete** session scoped to
/// `app_id`.
///
/// The browser/WebAuth capture paths only ever see a bare ticket: no session id,
/// no expiry, and no rememberMe ticket, so `refresh` could not work and the
/// stored session looked valid long after it had expired. Re-requesting a
/// session with the captured ticket as bearer returns the full object, which is
/// what those paths should store.
pub async fn exchange_session(ticket: &str, app_id: &str) -> Result<Auth> {
    let resp = client()?
        .post(sessions_url())
        .header("Content-Type", "application/json")
        .header("Ubi-AppId", app_id)
        .header("Ubi-RequestedPlatformType", "uplay")
        .header("Authorization", format!("ubi_v1 t={ticket}"))
        .json(&serde_json::json!({ "rememberMe": true }))
        .send()
        .await
        .context("sending ticket-exchange request")?;
    let status = resp.status();
    let body = resp.text().await.context("reading exchange body")?;
    if !status.is_success() {
        return Err(Refused { status, message: server_message(&body) }.into());
    }
    let parsed: SessionResponse =
        serde_json::from_str(&body).with_context(|| "parsing the session answer".to_string())?;
    if parsed.ticket.is_empty() {
        bail!("ticket exchange returned no ticket");
    }
    Ok(to_auth(parsed))
}

/// Upgrade a bare captured ticket into a full session for our own app id.
/// Falls back to the bare ticket if Ubisoft refuses the exchange, so a capture
/// that used to work still works.
pub async fn upgrade_captured_ticket(ticket: &str, session_id: &str) -> Auth {
    match exchange_session(ticket, UBI_APP_ID).await {
        Ok(mut full) => {
            if full.session_id.is_empty() {
                full.session_id = session_id.to_string();
            }
            if full.remember_me_ticket.is_empty() {
                eprintln!(
                    "[auth] note: Ubisoft returned no rememberMe ticket; \
                     `refresh` will not work for this session"
                );
            }
            full
        }
        Err(e) => {
            eprintln!("[auth] could not upgrade the captured ticket ({e}); storing it as-is");
            Auth {
                ticket: ticket.to_string(),
                session_id: session_id.to_string(),
                ..Default::default()
            }
        }
    }
}

/// Refresh an expired session without a password, using the stored rememberMe
/// ticket. UbiServices treats a POST authorized with the rememberMe ticket as a
/// silent re-login.
pub async fn refresh(auth: &Auth) -> Result<Auth> {
    if auth.remember_me_ticket.is_empty() {
        bail!("no rememberMe ticket stored; run `optima-cli login` again");
    }
    let resp = client()?
        .post(sessions_url())
        .header("Content-Type", "application/json")
        .header("Ubi-AppId", UBI_APP_ID)
        .header("Ubi-RequestedPlatformType", "uplay")
        .header("Authorization", format!("rm_v1 t={}", auth.remember_me_ticket))
        .json(&serde_json::json!({ "rememberMe": true }))
        .send()
        .await
        .context("sending refresh request")?;

    match parse_session(resp).await? {
        LoginOutcome::Session(a) => Ok(a),
        LoginOutcome::TwoFactorRequired => {
            bail!("refresh unexpectedly asked for 2FA; run `optima-cli login` again")
        }
    }
}

async fn parse_session(resp: reqwest::Response) -> Result<LoginOutcome> {
    let status = resp.status();
    let body = resp.text().await.context("reading response body")?;

    if !status.is_success() {
        // Surface the server's own error text — UbiServices returns a JSON
        // `{ "message": ... , "errorCode": ... }` we want to see verbatim.
        return Err(Refused { status, message: server_message(&body) }.into());
    }

    let parsed: SessionResponse =
        serde_json::from_str(&body).with_context(|| "parsing the session answer".to_string())?;

    if parsed.ticket.is_empty() && parsed.two_factor_authentication_ticket.as_ref().is_some_and(|t| !t.is_empty()) {
        return Ok(LoginOutcome::TwoFactorRequired);
    }

    if parsed.ticket.is_empty() {
        bail!("login succeeded ({status}) but there is no ticket in the response");
    }
    Ok(LoginOutcome::Session(to_auth(parsed)))
}
