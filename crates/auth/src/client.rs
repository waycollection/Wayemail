//! The file Google gives for an app of one's own.

use crate::AuthError;
use std::{fmt, path::Path};

/// Google's client file.
#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
pub struct ClientFile {
    pub client_id: String,
    pub client_secret: String,
    pub auth_uri: String,
    pub token_uri: String,
}

impl fmt::Debug for ClientFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClientFile(..)")
    }
}

impl ClientFile {
    pub fn read(path: &Path) -> Result<Self, AuthError> {
        #[derive(serde::Deserialize)]
        struct File {
            installed: ClientFile,
        }
        let text = std::fs::read(path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => AuthError::NoClientFile,
            _ => AuthError::BadClientFile,
        })?;
        serde_json::from_slice::<File>(&text)
            .map(|file| file.installed)
            .map_err(|_| AuthError::BadClientFile)
    }
}
