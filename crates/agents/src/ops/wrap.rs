use std::path::Path;

use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

use crate::broker::CALL_BUDGET;
use crate::broker::proof::Proof;
use crate::rpc::client::Client;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrap {
    pub session: String,
    pub pairs: Vec<(String, String)>,
    pub argv: Vec<String>,
    pub denied: Vec<String>,
}

pub fn parse(words: &[&str], flag: &str, exec: bool) -> Option<Wrap> {
    let ["--session", session, rest @ ..] = words else {
        return None;
    };
    mono_core::domain::SessionId::parse(session)?;
    let mut pairs = Vec::new();
    let mut i = 0;
    let mut denied = Vec::new();
    while let [f, pair, ..] = &rest[i..] {
        if exec && *f == "--deny" {
            denied.push((*pair).to_owned());
            i += 2;
            continue;
        }
        if f != &flag {
            break;
        }
        let (var, name) = pair.split_once('=')?;
        if var.is_empty() || name.is_empty() {
            return None;
        }
        pairs.push((var.to_owned(), name.to_owned()));
        i += 2;
    }
    let argv: Vec<String> = match &rest[i..] {
        [] if !exec => Vec::new(),
        ["--", program, args @ ..] if exec && Path::new(program).is_absolute() => {
            std::iter::once(program)
                .chain(args)
                .map(|w| (*w).to_owned())
                .collect()
        }
        _ => return None,
    };
    Some(Wrap {
        session: (*session).to_owned(),
        pairs,
        argv,
        denied,
    })
}

pub fn value_of(line: &[u8]) -> Option<Zeroizing<String>> {
    #[derive(Deserialize)]
    struct Line {
        result: Shown,
    }
    #[derive(Deserialize)]
    struct Shown {
        value: String,
    }
    let read: Line = serde_json::from_slice(line).ok()?;
    Some(Zeroizing::new(read.result.value))
}

pub fn reveal(
    socket: &Path,
    w: &Wrap,
    proof: Option<&Proof>,
) -> Result<Vec<(String, Zeroizing<String>)>, String> {
    let mut out = Vec::new();
    for (var, name) in &w.pairs {
        let into =
            format!("{var} in an MCP tool's environment, readable by this session's commands");
        let mut params = json!({"name": name, "session": w.session, "into": into});
        if let Some(p) = proof {
            params["token"] = json!(p.expose());
        }
        let line = Client::connect(socket, CALL_BUDGET)
            .and_then(|mut c| c.call_secret("secret.reveal", &params))
            .map_err(|e| format!("{name}: {e}"))?;
        let value = value_of(&line).ok_or_else(|| format!("{name}: no value in the reply"))?;
        out.push((var.clone(), value));
    }
    Ok(out)
}

pub fn headers_json(pairs: &[(String, Zeroizing<String>)]) -> Zeroizing<String> {
    let map: serde_json::Map<String, serde_json::Value> = pairs
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.to_string())))
        .collect();
    Zeroizing::new(serde_json::Value::Object(map).to_string())
}

pub fn refusal(w: &Wrap) -> Option<String> {
    let names = w.denied.join(", ");
    (!w.denied.is_empty()).then(|| {
        format!(
            "{names}: not allowed into an MCP tool's environment, where this session's \
             commands can read it; turn on \"deliver as env\" for it in Infra → Tools"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0192f0a0-0000-7000-8000-000000000001";

    #[test]
    fn exec_takes_pairs_then_an_absolute_program() {
        let w = parse(
            &[
                "--session",
                ID,
                "--env",
                "KUBE_TOKEN=k8s",
                "--",
                "/usr/bin/acme",
                "-v",
            ],
            "--env",
            true,
        )
        .unwrap();
        assert_eq!(w.pairs, [("KUBE_TOKEN".into(), "k8s".into())]);
        assert_eq!(w.argv, ["/usr/bin/acme", "-v"]);
        for bad in [
            &["--session", "acme", "--", "/x"][..],
            &["--session", ID, "--env", "NOEQ", "--", "/x"],
            &["--session", ID, "--env", "=n", "--", "/x"],
            &["--session", ID, "--", "relative"],
            &["--session", ID],
            &["--env", "A=b", "--", "/x"],
        ] {
            assert_eq!(parse(bad, "--env", true), None, "{bad:?}");
        }
    }

    #[test]
    fn a_denied_secret_is_kept_and_refuses_the_start() {
        let words = [
            "--session",
            ID,
            "--env",
            "A=a",
            "--deny",
            "acme.ca",
            "--",
            "/usr/bin/acme",
        ];
        let w = parse(&words, "--env", true).unwrap();
        assert_eq!(w.denied, ["acme.ca"]);
        assert!(refusal(&w).unwrap().starts_with("acme.ca: not allowed"));
        let ok = parse(&["--session", ID, "--", "/x"], "--env", true).unwrap();
        assert_eq!(refusal(&ok), None);
        let headers = ["--session", ID, "--deny", "x"];
        assert_eq!(
            parse(&headers, "--header", false),
            None,
            "headers never deny"
        );
    }

    #[test]
    fn headers_take_pairs_and_no_program() {
        let w = parse(
            &["--session", ID, "--header", "Authorization=zbx"],
            "--header",
            false,
        )
        .unwrap();
        assert!(w.argv.is_empty());
        let given = ["--session", ID, "--header", "A=b", "--", "/x"];
        assert_eq!(parse(&given, "--header", false), None);
        let wrong = ["--session", ID, "--env", "A=b"];
        assert_eq!(parse(&wrong, "--header", false), None);
    }

    #[test]
    fn a_reveal_line_gives_its_value_and_headers_print_as_json() {
        let line = br#"{"jsonrpc":"2.0","id":1,"result":{"name":"zbx","value":"t\"ok"}}"#;
        let v = value_of(line).unwrap();
        assert_eq!(v.as_str(), "t\"ok");
        assert!(value_of(b"{}").is_none());
        let json = headers_json(&[("Authorization".into(), v)]);
        assert_eq!(json.as_str(), r#"{"Authorization":"t\"ok"}"#);
    }

    #[test]
    fn reveal_fails_in_one_line_when_the_app_is_down() {
        let dir = tempfile::tempdir().unwrap();
        let w = Wrap {
            session: ID.into(),
            pairs: vec![("A".into(), "zbx".into())],
            argv: Vec::new(),
            denied: Vec::new(),
        };
        let err = reveal(&dir.path().join("none.sock"), &w, None).unwrap_err();
        assert!(err.starts_with("zbx: monochrome is not running"), "{err}");
    }
}
