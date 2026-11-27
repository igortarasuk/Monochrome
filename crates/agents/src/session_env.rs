use std::fmt;

use mono_core::redact::{Ctx, Match, Named, Rule, Rules, Scope, needles};
use mono_core::settings::{Branches, EnvKind, EnvValue, EnvVar, MASK_MIN, maskable};
use mono_core::store::secrets::VaultActor;
use zeroize::Zeroizing;

use crate::policy::Gatekeeper;
use crate::vault::Shut;

pub const VAULT_SHUT: &str = "the vault is not open: a masked variable cannot be checked";

#[derive(Default)]
pub(crate) struct Injected {
    pub(crate) env: Vec<(String, Zeroizing<String>)>,
    pub(crate) rules: Vec<Rule>,
    pub(crate) masked_names: Vec<String>,
    pub(crate) vault: Vec<Named>,
    pub(crate) plain: Vec<Named>,
    pub(crate) skipped: Vec<String>,
}

impl fmt::Debug for Injected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.env.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("Injected")
            .field("env", &names)
            .field("rules", &self.rules.len())
            .field("masked_names", &self.masked_names)
            .field("vault", &self.vault.len())
            .field("plain", &self.plain.len())
            .field("skipped", &self.skipped)
            .finish()
    }
}

fn long_enough(name: &str, value: &str) -> Result<(), String> {
    if maskable(value) {
        Ok(())
    } else {
        Err(format!(
            "variable {name}: a masked value needs at least {MASK_MIN} characters"
        ))
    }
}

fn session_rule(name: &str, entry: &str) -> Rule {
    let mut r = Rule::new(&format!("env-{name}"), Match::Secret(entry.to_owned()));
    r.scope = Scope::Session;
    r
}

fn plain_rule(name: &str, value: &str) -> Rule {
    let mut r = Rule::new(&format!("env-{name}"), Match::Plain(value.to_owned()));
    r.scope = Scope::Session;
    r
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct At<'a> {
    pub(crate) branch: Option<&'a str>,
    pub(crate) default: Option<&'a str>,
    pub(crate) allow: &'a [String],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub name: String,
    pub kind: EnvKind,
    pub branches: Branches,
}

pub fn asks(
    vars: &[EnvVar],
    branch: Option<&str>,
    default: Option<&str>,
    allow: &[String],
    skip: &[String],
) -> Vec<Ask> {
    vars.iter()
        .filter(|v| !v.branches.allows(branch, default))
        .filter(|v| !allow.contains(&v.name) && !skip.contains(&v.name))
        .map(|v| Ask {
            name: v.name.clone(),
            kind: v.kind,
            branches: v.branches.clone(),
        })
        .collect()
}

pub(crate) fn own_profile(
    vars: &[EnvVar],
    who: Option<&str>,
    profile_of: impl Fn(&str) -> Option<String>,
) -> (Vec<EnvVar>, Vec<String>) {
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for v in vars {
        let owner = match &v.value {
            EnvValue::Vault(entry) => profile_of(entry),
            EnvValue::Plain(_) => None,
        };
        if crate::broker::of_profile(owner.as_deref(), who) {
            kept.push(v.clone());
        } else {
            skipped.push(format!(
                "session variable {} skipped: its secret belongs to another profile",
                v.name
            ));
        }
    }
    (kept, skipped)
}

pub(crate) fn resolve(
    vars: &[EnvVar],
    at: At<'_>,
    values: &[Named],
    vault_open: bool,
) -> Result<Injected, String> {
    let mut out = Injected::default();
    for v in vars {
        if !v.branches.allows(at.branch, at.default) && !at.allow.contains(&v.name) {
            let place = at.branch.unwrap_or("a detached checkout");
            out.skipped.push(format!(
                "session variable {} skipped: not allowed on {place}",
                v.name
            ));
            continue;
        }
        let value = match &v.value {
            EnvValue::Plain(p) => Zeroizing::new(p.clone()),
            EnvValue::Vault(entry) => {
                if !vault_open {
                    return Err(format!("variable {}: the vault is not open", v.name));
                }
                values
                    .iter()
                    .find(|(n, _)| n == entry)
                    .map(|(_, val)| val.clone())
                    .ok_or_else(|| format!("variable {}: no vault entry {entry}", v.name))?
            }
        };
        if let EnvValue::Vault(entry) = &v.value
            && !out.vault.iter().any(|(n, _)| n == entry)
        {
            out.vault.push((entry.clone(), value.clone()));
        }
        match (v.kind, &v.value) {
            (EnvKind::Masked, EnvValue::Plain(_)) => {
                return Err(format!(
                    "variable {}: a masked value must be a vault entry",
                    v.name
                ));
            }
            (EnvKind::Masked, EnvValue::Vault(entry)) => {
                long_enough(&v.name, &value)?;
                out.rules.push(session_rule(&v.name, entry));
                out.masked_names.push(v.name.clone());
            }
            (EnvKind::Public, _) if !maskable(&value) => {}
            (EnvKind::Public, EnvValue::Vault(entry)) => {
                out.rules.push(session_rule(&v.name, entry));
            }
            (EnvKind::Public, EnvValue::Plain(p)) => {
                out.rules.push(plain_rule(&v.name, p));
                out.plain.push((v.name.clone(), value.clone()));
            }
        }
        out.env.push((v.name.clone(), value));
    }
    Ok(out)
}

pub(crate) const NEEDS_PROXY: &str =
    "a masked variable needs the egress proxy: turn audit.proxy on or unmask it";

pub(crate) fn require_proxy(inj: &Injected, proxy: bool) -> Result<(), String> {
    match inj.masked_names.first() {
        Some(name) if !proxy => Err(format!("variable {name}: {NEEDS_PROXY}")),
        _ => Ok(()),
    }
}

fn json_form(value: &str) -> Option<Zeroizing<String>> {
    let quoted = Zeroizing::new(serde_json::to_string(value).ok()?);
    let inner = quoted.get(1..quoted.len().saturating_sub(1))?;
    (inner != value).then(|| Zeroizing::new(inner.to_owned()))
}

pub(crate) fn line_mask(inj: &Injected) -> Result<Option<Rules>, String> {
    if inj.vault.is_empty() && inj.plain.is_empty() {
        return Ok(None);
    }
    let mut rules = Vec::new();
    for (i, (_, value)) in inj.plain.iter().enumerate() {
        for (k, n) in needles(value).iter().enumerate() {
            rules.push(Rule::new(
                &format!("env-plain-{i}-{k}"),
                Match::Literal(n.to_string()),
            ));
            if let Some(j) = json_form(n) {
                rules.push(Rule::new(
                    &format!("env-plain-json-{i}-{k}"),
                    Match::Literal(j.to_string()),
                ));
            }
        }
    }
    for (i, (entry, value)) in inj.vault.iter().enumerate() {
        rules.push(Rule::new(
            &format!("env-line-{i}"),
            Match::Secret(entry.clone()),
        ));
        for (k, j) in needles(value)
            .iter()
            .filter_map(|n| json_form(n))
            .enumerate()
        {
            rules.push(Rule::new(
                &format!("env-json-{i}-{k}"),
                Match::Literal(j.to_string()),
            ));
        }
    }
    Rules::compile(&rules, &inj.vault)
        .map(Some)
        .map_err(|e| format!("session variables: {e}"))
}

pub(crate) fn mask_line(mask: &Rules, line: &str) -> String {
    mask.apply(line, &Ctx::archive()).text
}

pub fn check_masked(gate: Option<&Gatekeeper>, v: &EnvVar) -> Result<(), String> {
    let EnvValue::Vault(entry) = &v.value else {
        return Ok(());
    };
    let vault = gate
        .ok_or(Shut::Closed)
        .and_then(Gatekeeper::open_vault)
        .map_err(|e| match e {
            Shut::Closed => VAULT_SHUT.to_owned(),
            Shut::Failed(why) => format!("{VAULT_SHUT}: {why}"),
        })?;
    let value = vault
        .get(entry, VaultActor::App)
        .map_err(|e| format!("variable {}: {e}", v.name))?
        .ok_or_else(|| format!("variable {}: no vault entry {entry}", v.name))?;
    long_enough(&v.name, &value)
}

#[cfg(test)]
mod tests;
