use std::io::Read;
use std::path::{Path, PathBuf};

use mono_core::settings::{LinearSettings, Setting, Settings};

use super::DEFAULT_ENDPOINT;
use super::client::{Client, Secret};

const KEY_MAX: u64 = 4096;

pub const NO_KEY: &str = "set the Linear API token in Settings";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub endpoint: String,
    pub key_file: PathBuf,
}

pub fn config(settings: &Settings) -> Result<Config, String> {
    let l = LinearSettings::load(settings).map_err(|e| e.to_string())?;
    let endpoint = match l.endpoint.trim() {
        "" => DEFAULT_ENDPOINT.to_owned(),
        e => e.to_owned(),
    };
    Ok(Config {
        endpoint,
        key_file: PathBuf::from(l.key_file.trim()),
    })
}

pub fn read_key(path: &Path) -> Result<Secret, String> {
    if path.as_os_str().is_empty() {
        return Err(NO_KEY.into());
    }
    if !path.is_absolute() {
        return Err(format!(
            "Linear key file {}: not an absolute path",
            path.display()
        ));
    }
    let failed = |e: std::io::Error| format!("Linear key file {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut text = String::new();
    file.take(KEY_MAX + 1)
        .read_to_string(&mut text)
        .map_err(failed)?;
    if text.len() as u64 > KEY_MAX {
        return Err(format!(
            "Linear key file {}: larger than {KEY_MAX} bytes",
            path.display()
        ));
    }
    let key = text.trim();
    if key.is_empty() {
        return Err(format!("Linear key file {}: empty", path.display()));
    }
    Ok(Secret::new(key))
}

pub fn key(settings: &Settings, key_file: &Path) -> Result<Secret, String> {
    match settings
        .secret(Setting::LinearToken)
        .map_err(|e| e.to_string())?
    {
        Some(token) => Ok(Secret::new(token)),
        None => read_key(key_file),
    }
}

pub fn client_for(settings: &Settings) -> Result<Client, String> {
    let cfg = config(settings)?;
    let key = key(settings, &cfg.key_file)?;
    let endpoint = cfg.endpoint.clone();
    Client::new(cfg.endpoint, key).map_err(|e| format!("Settings, Linear endpoint {endpoint}: {e}"))
}

pub fn client_with(db: &Path) -> Result<(Client, LinearSettings), String> {
    let settings = Settings::open_at(db).map_err(|e| format!("{e:#}"))?;
    let linear = LinearSettings::load(&settings).map_err(|e| e.to_string())?;
    Ok((client_for(&settings)?, linear))
}

#[cfg(test)]
mod tests;
