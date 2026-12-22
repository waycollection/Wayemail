//! Tokens, and asking Google for them.

use crate::{AuthError, ClientFile};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    fmt,
    time::{Duration, Instant},
};

/// What lasts, and gives access tokens.
#[derive(Clone)]
pub struct RefreshToken(pub(crate) String);

impl fmt::Debug for RefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RefreshToken(..)")
    }
}

/// What signs in to Gmail, for about an hour.
#[derive(Clone)]
pub struct AccessToken {
    value: String,
    pub expires_at: Instant,
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(..)")
    }
}

impl AccessToken {
    pub fn new(value: String, expires_at: Instant) -> Self {
        Self { value, expires_at }
    }

    /// The token itself, to sign in with. Never to be logged.
    pub fn secret(&self) -> &str {
        &self.value
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct Reply {
    access_token: String,
    expires_in: u64,
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    id_token: String,
}

impl Reply {
    /// The address signed in to. It came straight from Google over TLS, so its signature adds
    /// nothing.
    pub fn address(&self) -> Option<String> {
        #[derive(serde::Deserialize)]
        struct Who {
            email: String,
        }
        let who = URL_SAFE_NO_PAD.decode(self.id_token.split('.').nth(1)?).ok()?;
        serde_json::from_slice::<Who>(&who).ok().map(|who| who.email)
    }
}

pub fn refresh(client: &ClientFile, token: &RefreshToken) -> Result<AccessToken, AuthError> {
    let asked_at = Instant::now();
    let reply = ask(client, &[("grant_type", "refresh_token"), ("refresh_token", &token.0)])?;
    Ok(AccessToken::new(
        reply.access_token,
        asked_at + Duration::from_secs(reply.expires_in),
    ))
}

/// Has Google forget that Wayemail was ever allowed in.
pub fn revoke(token: &RefreshToken) -> Result<(), AuthError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into();
    // One it doesn't know any more is as good as revoked.
    agent
        .post("https://oauth2.googleapis.com/revoke")
        .send_form([("token", token.0.as_str())])
        .map(|_| ())
        .map_err(|error| AuthError::Network(error.to_string()))
}

pub(crate) fn ask(client: &ClientFile, with: &[(&str, &str)]) -> Result<Reply, AuthError> {
    let network = |error: ureq::Error| AuthError::Network(error.to_string());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        // Google says what's wrong in the body of its errors.
        .http_status_as_error(false)
        .build()
        .into();
    let who = [
        ("client_id", client.client_id.as_str()),
        ("client_secret", client.client_secret.as_str()),
    ];
    let mut reply = agent
        .post(&client.token_uri)
        .send_form(who.into_iter().chain(with.iter().copied()))
        .map_err(network)?;
    let status = reply.status();
    let text = reply.body_mut().read_to_string().map_err(network)?;
    if status.is_success() {
        return serde_json::from_str(&text)
            .map_err(|_| AuthError::Network("Google's answer wasn't understood".into()));
    }
    #[derive(serde::Deserialize)]
    struct Problem {
        error: String,
    }
    match serde_json::from_str::<Problem>(&text) {
        Ok(problem) if problem.error == "invalid_grant" => Err(AuthError::Revoked),
        Ok(problem) => Err(AuthError::Network(format!("{status}, {}", problem.error))),
        Err(_) => Err(AuthError::Network(status.to_string())),
    }
}
