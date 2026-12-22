//! The system's keyring (Secret Service): one entry for each account.

use crate::{Account, AuthError, RefreshToken};
use futures_lite::future::block_on;
use oo7::Keyring;

fn attributes(account: &Account) -> [(&'static str, &str); 2] {
    [("app", "wayemail"), ("account", &account.address)]
}

/// The keyring, unlocked: the desktop asks the user for its password if it has to.
async fn open() -> oo7::Result<Keyring> {
    let keyring = Keyring::new().await?;
    keyring.unlock().await?;
    Ok(keyring)
}

pub fn save(account: &Account, token: &RefreshToken) -> Result<(), AuthError> {
    block_on(async {
        let label = format!("Wayemail: {}", account.address);
        open()
            .await?
            .create_item(&label, &attributes(account), token.0.as_str(), true)
            .await
    })
    .map_err(|_| AuthError::NoKeyring)
}

pub fn load(account: &Account) -> Result<Option<RefreshToken>, AuthError> {
    block_on(async {
        let items = open().await?.search_items(&attributes(account)).await?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        let secret = item.secret().await?;
        Ok(Some(RefreshToken(String::from_utf8_lossy(secret.as_bytes()).into_owned())))
    })
    .map_err(|_: oo7::Error| AuthError::NoKeyring)
}

pub fn forget(account: &Account) -> Result<(), AuthError> {
    block_on(async { open().await?.delete(&attributes(account)).await }).map_err(|_| AuthError::NoKeyring)
}
