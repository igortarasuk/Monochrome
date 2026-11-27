mod api;
mod file;
mod identity;
mod lazy;
mod legacy;

pub use api::{Error, Vault};
pub use identity::{EntryKeyring, Keyring, KeyringError};
pub use lazy::{LazyVault, Shut};

#[cfg(any(test, feature = "test-support"))]
pub use identity::mock;
