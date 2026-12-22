//! Signing in to Google through the user's own browser, and keeping what that gives.
//!
//! OAuth 2.0 for installed apps: the browser comes back to a port of ours on this computer, and
//! PKCE ties the code it brings to the one who asked.

mod client;
mod keyring;
mod loopback;
mod pkce;
mod token;

pub use client::ClientFile;
pub use keyring::{forget, load, save};
pub use token::{AccessToken, RefreshToken, refresh, revoke};

use loopback::Loopback;
use std::{fmt, sync::atomic::AtomicBool, time::Duration};

/// Everything Gmail does, and which address it's for.
const SCOPES: &str = "https://mail.google.com/ openid email";

/// The one that can be left out by the user, and can't be done without.
const MAIL: &str = "https://mail.google.com/";

/// How long the browser is waited for.
const PATIENCE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthError {
    NoClientFile,
    BadClientFile,
    /// The user said no, or didn't allow reading mail.
    Denied,
    WrongState,
    TimedOut,
    Cancelled,
    /// Someone else signed in than was asked for.
    AnotherAccount(String),
    /// Google no longer takes the token: only signing in again helps.
    Revoked,
    NoKeyring,
    /// Something that may work later.
    Network(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoClientFile => "There's no Google client file",
            Self::BadClientFile => "The Google client file can't be read",
            Self::Denied => "Wayemail wasn't allowed to use your Gmail",
            Self::WrongState => "The browser's answer wasn't for this sign-in",
            Self::TimedOut => "The browser took too long",
            Self::Cancelled => "Signing in was cancelled",
            Self::Revoked => "Google asks you to sign in again",
            Self::NoKeyring => "There's no keyring to keep your sign-in safe in",
            Self::AnotherAccount(address) => {
                return write!(f, "That was {address}. To change accounts, choose Use another account in Settings");
            }
            Self::Network(why) => return write!(f, "Google couldn't be reached: {why}"),
        })
    }
}

impl std::error::Error for AuthError {}

/// Signs in: `open` is given the address to show in the browser. Waits until the browser comes
/// back, `cancel` is set, or five minutes have passed. With `only`, no other account will do.
pub fn sign_in(
    client: &ClientFile,
    only: Option<&Account>,
    cancel: &AtomicBool,
    open: impl FnOnce(&str),
) -> Result<(Account, RefreshToken), AuthError> {
    let loopback = Loopback::open()?;
    let (state, verifier) = (pkce::random(), pkce::random());
    let (redirect, challenge) = (loopback.address(), pkce::challenge(&verifier));
    let mut query = vec![
        ("client_id", client.client_id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        // A token that lasts, also for someone who signed in before.
        ("access_type", "offline"),
        ("prompt", "consent"),
    ];
    query.extend(only.map(|account| ("login_hint", account.address.as_str())));
    let query: Vec<String> = query
        .into_iter()
        .map(|(name, value)| format!("{name}={}", loopback::encode(value)))
        .collect();
    let query = query.join("&");
    open(&format!("{}?{query}", client.auth_uri));
    let code = loopback.wait(&state, PATIENCE, cancel)?;
    let reply = token::ask(
        client,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect),
        ],
    )?;
    if !reply.scope.split(' ').any(|scope| scope == MAIL) {
        return Err(AuthError::Denied);
    }
    let unclear = || AuthError::Network("Google's answer wasn't understood".into());
    let address = reply.address().ok_or_else(unclear)?;
    if only.is_some_and(|account| !account.address.eq_ignore_ascii_case(&address)) {
        return Err(AuthError::AnotherAccount(address));
    }
    let token = RefreshToken(reply.refresh_token.ok_or_else(unclear)?);
    Ok((Account { address }, token))
}

#[cfg(test)]
mod tests;
