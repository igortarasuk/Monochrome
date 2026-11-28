//! Whether a key or flag name names a secret: the one reading `assign` and `pass-arg` share.

use super::Surface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    /// Names a secret: any value that is not a placeholder is one.
    Name,
    /// Ends like a secret name (`mytoken`, `Authorization`).
    Ending,
    /// Names something that may be key material (`*_key`, `seed`, `salt`): the value decides.
    Key,
    Other,
}

/// The names the wire has always read; the wire keeps exactly these.
const WIRE_NAMES: [&str; 20] = [
    "pass",
    "passwd",
    "password",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "api_key",
    "apikey",
    "access_key",
    "private_key",
    "client_secret",
    "auth",
    "credential",
    "credentials",
    "cert",
    "pem",
    "dsn",
    "connection_string",
    "connstr",
];

const MORE_NAMES: [&str; 25] = [
    "pw",
    "passwords",
    "secrets",
    "privkey",
    "priv_key",
    "secret_key",
    "signing_key",
    "validator_key",
    "operator_key",
    "withdrawal_key",
    "node_key",
    "eth_key",
    "wallet_key",
    "encryption_key",
    "master_key",
    "hmac_key",
    "deploy_key",
    "ssh_key",
    "session_key",
    "account_key",
    "storage_key",
    "app_key",
    "mnemonic",
    "seed_phrase",
    "recovery_phrase",
];

/// A last part that says the value is about the secret, not the secret.
const ABOUT: [&str; 32] = [
    "path", "file", "filename", "dir", "url", "uri", "endpoint", "host", "port", "type", "mode",
    "id", "name", "ttl", "timeout", "expiry", "expires", "length", "len", "size", "count",
    "enabled", "required", "header", "env", "format", "kind", "version", "user", "username",
    "method", "scope",
];

/// The same for a flag, which also names how the secret arrives (`--password-stdin`).
const FLAG_ABOUT: [&str; 6] = ["stdin", "cmd", "command", "prompt", "var", "policy"];

/// The legacy flag words the wire keeps.
const WIRE_FLAG: [&str; 8] = [
    "pass",
    "password",
    "passwd",
    "passphrase",
    "pw",
    "pwd",
    "secret",
    "token",
];

const WIRE_FLAG_ABOUT: [&str; 18] = [
    "file", "path", "dir", "env", "stdin", "cmd", "command", "id", "name", "ttl", "type", "mode",
    "url", "length", "len", "prompt", "var", "policy",
];

const ENDINGS: [&str; 10] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "authorization",
    "private_key",
    "bearer",
];

/// Last parts whose value is a secret only when it looks like key material.
const VALUED: [&str; 7] = ["key", "seed", "salt", "cookie", "sig", "phrase", "words"];

/// What comes before a last `key` in names that are public by nature.
const PUBLIC: [&str; 24] = [
    "public",
    "pub",
    "cache",
    "primary",
    "foreign",
    "sort",
    "partition",
    "idempotency",
    "object",
    "s3",
    "host",
    "routing",
    "hash",
    "range",
    "row",
    "lookup",
    "map",
    "dedup",
    "unique",
    "composite",
    "natural",
    "surrogate",
    "translation",
    "i18n",
];

/// Last parts under which a mnemonic is looked for besides a secret name.
const WORDS: [&str; 4] = ["mnemonic", "seed", "phrase", "words"];

pub(crate) fn parts(key: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut prev_lower = false;
    for c in key.chars() {
        if matches!(c, '_' | '-' | '.') {
            out.push(String::new());
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            out.push(String::new());
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        if let Some(last) = out.last_mut() {
            last.push(c.to_ascii_lowercase());
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

fn has(ps: &[String], names: &[&str]) -> bool {
    names.iter().any(|n| {
        let want = n.split('_').count();
        ps.windows(want)
            .any(|w| w.iter().map(String::as_str).eq(n.split('_')))
    })
}

/// How a key (`flag` false) or a command-line flag (`flag` true) ranks. The wire reads only the
/// names it always read; the archive and precise surfaces read the full definition.
pub(crate) fn rank(name: &str, surface: Surface, flag: bool) -> Tier {
    let name = name.trim_start_matches('-');
    match (surface, flag) {
        (Surface::Wire, true) => wire_flag(name),
        (Surface::Wire, false) => wire_key(name),
        _ => full(name, flag),
    }
}

fn wire_flag(name: &str) -> Tier {
    let name = name.to_ascii_lowercase();
    let ps: Vec<&str> = name.split(['-', '_']).collect();
    let named = ps.iter().any(|p| WIRE_FLAG.contains(p));
    let about = ps.last().is_some_and(|l| WIRE_FLAG_ABOUT.contains(l));
    if named && !about {
        Tier::Name
    } else {
        Tier::Other
    }
}

fn wire_key(key: &str) -> Tier {
    if matches!(key, "PWD" | "OLDPWD") {
        return Tier::Other;
    }
    let ps = parts(key);
    let about = ps.last().is_some_and(|l| ABOUT.contains(&l.as_str()));
    if has(&ps, &WIRE_NAMES) && !about {
        return Tier::Name;
    }
    ending(key)
}

fn ending(key: &str) -> Tier {
    let lower = key.to_ascii_lowercase();
    if ENDINGS.iter().any(|e| lower.ends_with(e)) {
        Tier::Ending
    } else {
        Tier::Other
    }
}

fn full(name: &str, flag: bool) -> Tier {
    if matches!(name, "PWD" | "OLDPWD") {
        return Tier::Other;
    }
    let ps = parts(name);
    let last = ps.last().map_or("", String::as_str);
    let about = ABOUT.contains(&last) || (flag && FLAG_ABOUT.contains(&last));
    let named = has(&ps, &WIRE_NAMES) || has(&ps, &MORE_NAMES);
    let secret_id = ps.len() >= 2 && ps[ps.len() - 2] == "secret" && last == "id";
    if (named && !about) || secret_id {
        return Tier::Name;
    }
    if !flag && ending(name) == Tier::Ending {
        return Tier::Ending;
    }
    let public = last == "key" && ps.len() >= 2 && PUBLIC.contains(&ps[ps.len() - 2].as_str());
    if VALUED.contains(&last) && !public {
        Tier::Key
    } else {
        Tier::Other
    }
}

/// Whether a mnemonic is looked for after a name of this rank: off the wire, under a secret name
/// or one that holds words (`mnemonic`, `seed`, `phrase`, `words`).
pub(crate) fn holds_words(name: &str, rank: Tier, surface: Surface) -> bool {
    surface != Surface::Wire
        && (rank == Tier::Name
            || parts(name.trim_start_matches('-'))
                .last()
                .is_some_and(|l| WORDS.contains(&l.as_str())))
}

/// A value that looks like key material: hex of 32 or more digits (not 40, a commit sha or with
/// `0x` an address), base64 or base58 of 32 or more with upper and lower case and digits, or a
/// quoted word of 16 or more with letters and digits.
pub(crate) fn key_material(value: &str, quoted: bool) -> bool {
    let hex = value.strip_prefix("0x").unwrap_or(value);
    if hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return hex.len() >= 32 && hex.len() != 40;
    }
    let b = value.as_bytes();
    let any = |f: fn(&u8) -> bool| b.iter().any(f);
    let encoded = b.len() >= 32
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"+/=_%-".contains(c))
        && any(u8::is_ascii_uppercase)
        && any(u8::is_ascii_lowercase)
        && any(u8::is_ascii_digit);
    let word = quoted
        && b.len() >= 16
        && !any(u8::is_ascii_whitespace)
        && any(u8::is_ascii_alphabetic)
        && any(u8::is_ascii_digit)
        && !value.starts_with(['/', '~', '.'])
        && !value.contains("://");
    encoded || word
}

#[cfg(test)]
mod tests;
