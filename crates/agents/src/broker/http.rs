use std::fmt::Write as _;
use std::io::Read as _;

use mono_core::domain::{SecretAction, Tool, ToolKind};
use mono_core::redact::redact_text;
use mono_core::store::secrets::VaultActor;
use serde::Serialize;
use zeroize::{Zeroize as _, Zeroizing};

use super::{
    Broker, Caller, Card, Decision, Denial, Error, Gate, Patterns, Row, admit, argv_text, audit,
    card, record, scrub,
};
use crate::ops;

#[derive(Clone, Debug)]
pub(crate) struct CallRequest {
    pub tool: Tool,
    pub method: String,
    pub path: String,
    pub body: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CallResult {
    pub status: u16,
    pub body: String,
    pub truncated: bool,
}

struct Header {
    name: String,
    value: Zeroizing<String>,
}

impl Broker {
    pub(crate) fn call(&self, req: &CallRequest, caller: &Caller) -> Result<CallResult, Error> {
        if req.tool.kind != ToolKind::HttpApi {
            return Err(Error::Invalid("the tool is not an HTTP API"));
        }
        let (method, verb_reads) =
            ops::verb(&req.method).ok_or(Error::Invalid("`method` is not an HTTP method"))?;
        let rpc = req.tool.rpc_reads.as_deref().filter(|_| method == "POST");
        let read = verb_reads || rpc.is_some_and(|r| ops::rpc_read(r, req.body.as_deref()));
        let url = ops::join_url(&req.tool.target, &req.path).map_err(Error::Invalid)?;
        let shown = vec![method.clone(), redact_text(&url)];
        let mut asked = shown.clone();
        if let Some(b) = req.body.as_deref() {
            if let Some(m) = ops::rpc_methods(b) {
                asked.push(format!("methods: {m}"));
            }
            asked.push(format!("body: {}", card_body(b)));
        }
        let headers = if req.tool.secrets.is_empty() {
            self.ask_write(req, caller, &asked, read)?;
            Vec::new()
        } else {
            self.headers(req, caller, &asked, read)?
        };
        let patterns = Patterns::of_many(headers.iter().map(|h| h.value.as_str()));
        let sent = self.send(&method, &url, req.body.as_deref(), &headers);
        drop(headers);
        if !req.tool.secrets.is_empty() {
            self.audit_call(req, caller, &shown, sent.as_ref().map(|s| s.0))?;
        }
        let (status, mut raw, cut) = sent.map_err(|e| Error::Request(patterns.scrub_str(&e)))?;
        let (body, truncated) = scrub::finish(&raw, cut, &patterns, self.cap());
        raw.zeroize();
        Ok(CallResult {
            status,
            body,
            truncated,
        })
    }

    fn cap(&self) -> usize {
        self.config.limits.output
    }

    fn audit_call(
        &self,
        req: &CallRequest,
        caller: &Caller,
        shown: &[String],
        sent: Result<u16, &String>,
    ) -> Result<(), Error> {
        let log = self.log()?;
        let argv = Some(argv_text(shown, redact_text));
        for s in &req.tool.secrets {
            let Some(secret) = log.vault.policy(&s.name)? else {
                continue;
            };
            let (exit_code, reason) = match sent {
                Ok(status) => (Some(i32::from(status)), None),
                Err(_) => (None, Some("request failed".to_owned())),
            };
            let row = Row {
                secret: &secret,
                action: SecretAction::Run,
                argv: argv.clone(),
                exit_code,
                reason,
                shell: None,
            };
            audit(log, caller, row)?;
        }
        Ok(())
    }

    fn ask_write(
        &self,
        req: &CallRequest,
        caller: &Caller,
        shown: &[String],
        read: bool,
    ) -> Result<(), Error> {
        if read {
            return Ok(());
        }
        let card = Card {
            secret: format!("tool {}", req.tool.name),
            action: SecretAction::Run,
            argv: shown.to_vec(),
            env_var: None,
            as_file: false,
            shell: None,
            note: "a write through infra.call".into(),
            scope: vec![req.tool.repo],
            session: caller.session,
            repo: caller.repo,
        };
        match self.ask(&card) {
            Decision::Approved => Ok(()),
            d => Err(Error::Denied(denial(d))),
        }
    }

    fn headers(
        &self,
        req: &CallRequest,
        caller: &Caller,
        shown: &[String],
        read: bool,
    ) -> Result<Vec<Header>, Error> {
        let log = self.log()?;
        let argv = Some(argv_text(shown, redact_text));
        let mut out = Vec::new();
        for s in &req.tool.secrets {
            let secret = admit(log, &s.name, caller, Some(&shown[..2]))?;
            let asked = card(
                &secret,
                SecretAction::Run,
                shown.to_vec(),
                Some(&s.var),
                caller,
            );
            let gate = Gate::Run { cardless: read };
            self.approve(log, &secret, &asked, caller, gate, argv.clone())?;
            let Some(value) = log.vault.get(&s.name, VaultActor::Broker)? else {
                let denial = Denial::NoValue;
                record(log, &secret, caller, SecretAction::Run, argv, denial)?;
                return Err(Error::Denied(denial));
            };
            out.push(Header {
                name: s.var.clone(),
                value,
            });
        }
        Ok(out)
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<&str>,
        headers: &[Header],
    ) -> Result<(u16, Vec<u8>, bool), String> {
        let wait = Some(self.config.limits.http);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(wait)
            .max_redirects(0)
            .build()
            .into();
        let mut b = ureq::http::Request::builder().method(method).uri(url);
        for h in headers {
            b = b.header(h.name.as_str(), h.value.as_str());
        }
        if body.is_some() {
            b = b.header("content-type", "application/json");
        }
        let request = b
            .body(body.unwrap_or_default().as_bytes().to_vec())
            .map_err(|e| e.to_string())?;
        let mut reply = agent.run(request).map_err(|e| e.to_string())?;
        let status = reply.status().as_u16();
        let limit = self.cap() + 4096;
        let mut raw = Vec::new();
        reply
            .body_mut()
            .as_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|e| e.to_string())?;
        let cut = raw.len() > limit;
        raw.truncate(limit);
        Ok((status, raw, cut))
    }
}

pub(crate) const CARD_BODY: usize = 2048;

pub(crate) fn card_body(body: &str) -> String {
    let mut text = redact_text(body);
    if text.len() > CARD_BODY {
        let mut end = CARD_BODY;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let hidden = text.len() - end;
        text.truncate(end);
        let _ = write!(text, "… ({hidden} bytes not shown)");
    }
    text
}

fn denial(d: Decision) -> Denial {
    match d {
        Decision::Approved | Decision::ApprovedForSession | Decision::Refused => Denial::Refused,
        Decision::TimedOut => Denial::TimedOut,
        Decision::Unavailable => Denial::NoApprover,
        Decision::Unshown => Denial::Unshown,
        Decision::Closed => Denial::Closed,
        Decision::RunEnded => Denial::RunEnded,
    }
}

#[cfg(test)]
mod tests;
