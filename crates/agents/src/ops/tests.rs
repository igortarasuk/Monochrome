use std::path::Path;

use mono_core::domain::{RepoId, Tool, ToolId, ToolKind, ToolSecret};
use serde_json::{Value, json};

use super::*;

fn tool(name: &str, kind: ToolKind, target: &str, secrets: &[(&str, &str)]) -> Tool {
    Tool {
        id: ToolId::new(),
        repo: RepoId::new(),
        name: name.into(),
        kind,
        target: target.into(),
        args: Vec::new(),
        secrets: secrets
            .iter()
            .map(|(n, v)| ToolSecret {
                name: (*n).into(),
                var: (*v).into(),
                env: false,
            })
            .collect(),
        enabled: true,
        rpc_reads: None,
    }
}

const BIN: &str = "/opt/acme/monochrome";
const ID: &str = "0192f0a0-0000-7000-8000-000000000001";

fn servers(text: &str) -> serde_json::Map<String, Value> {
    let v: Value = serde_json::from_str(text).unwrap();
    v["mcpServers"].as_object().unwrap().clone()
}

#[test]
fn the_own_server_carries_the_session() {
    let with = servers(&mcp_config(Some(Path::new(BIN)), Some(ID), &[]));
    assert_eq!(
        with["monochrome"],
        json!({"command": BIN, "args": ["mcp", "--session", ID]})
    );
    let without = servers(&mcp_config(Some(Path::new(BIN)), None, &[]));
    assert_eq!(without["monochrome"]["args"], json!(["mcp"]));
    assert!(servers(&mcp_config(None, None, &[])).is_empty());
}

#[test]
fn stdio_tools_get_their_secrets_through_tool_exec() {
    let mut plain = tool("Grafana", ToolKind::McpStdio, "/usr/bin/acme-grafana", &[]);
    plain.args = vec!["--read-only".into()];
    let mut k8s = tool(
        "k8s prod",
        ToolKind::McpStdio,
        "/usr/bin/acme-k8s",
        &[("KUBE_TOKEN", "KUBE_TOKEN"), ("acme.ca", "KUBE_CA")],
    );
    k8s.secrets[0].env = true;
    let got = servers(&mcp_config(
        Some(Path::new(BIN)),
        Some(ID),
        &[plain, k8s.clone()],
    ));
    assert_eq!(
        got["grafana"],
        json!({"command": "/usr/bin/acme-grafana", "args": ["--read-only"]})
    );
    assert_eq!(
        got["k8s-prod"],
        json!({"command": BIN, "args": [
            "tool-exec", "--session", ID,
            "--env", "KUBE_TOKEN=KUBE_TOKEN", "--deny", "acme.ca",
            "--", "/usr/bin/acme-k8s"
        ]})
    );
    let lone = servers(&mcp_config(Some(Path::new(BIN)), None, &[k8s]));
    assert!(!lone.contains_key("k8s-prod"));
}

#[test]
fn http_tools_take_headers_from_a_helper_and_apis_stay_out() {
    let open = tool(
        "docs",
        ToolKind::McpHttp,
        "https://mcp.example.com/mcp",
        &[],
    );
    let zbx = tool(
        "zabbix",
        ToolKind::McpHttp,
        "https://zabbix.example.com/mcp",
        &[("ZABBIX_TOKEN", "Authorization")],
    );
    let api = tool(
        "acme-api",
        ToolKind::HttpApi,
        "https://api.example.com",
        &[],
    );
    let got = servers(&mcp_config(
        Some(Path::new(BIN)),
        Some(ID),
        &[open, zbx, api],
    ));
    assert_eq!(
        got["docs"],
        json!({"type": "http", "url": "https://mcp.example.com/mcp"})
    );
    assert_eq!(
        got["zabbix"]["headersHelper"],
        json!(format!(
            "'{BIN}' tool-headers --session '{ID}' --header 'Authorization=ZABBIX_TOKEN'"
        ))
    );
    assert!(!got.contains_key("acme-api"));
}

#[test]
fn disabled_invalid_and_clashing_tools_are_left_out() {
    let mut off = tool("off", ToolKind::McpStdio, "/usr/bin/x", &[]);
    off.enabled = false;
    let relative = tool("rel", ToolKind::McpStdio, "acme-mcp", &[]);
    let own = tool("Monochrome", ToolKind::McpStdio, "/usr/bin/y", &[]);
    let twin = tool("MONOCHROME", ToolKind::McpStdio, "/usr/bin/z", &[]);
    let got = servers(&mcp_config(
        Some(Path::new(BIN)),
        Some(ID),
        &[off, relative, own, twin],
    ));
    let keys: Vec<&String> = got.keys().collect();
    assert_eq!(keys, ["monochrome", "monochrome-tool"]);
    assert_eq!(got["monochrome-tool"]["command"], json!("/usr/bin/y"));
}

#[test]
fn problems_name_the_field() {
    let ok = tool(
        "zabbix",
        ToolKind::HttpApi,
        "https://zabbix.example.com",
        &[],
    );
    assert_eq!(problem(&ok), None);
    let cases = [
        (
            tool(" ", ToolKind::HttpApi, "https://x.example.com", &[]),
            "name",
        ),
        (tool("a", ToolKind::McpStdio, "bin/x", &[]), "absolute"),
        (
            tool("a", ToolKind::HttpApi, "http://example.com", &[]),
            "https",
        ),
        (
            tool("a", ToolKind::McpHttp, "ftp://example.com", &[]),
            "https",
        ),
        (
            tool("a", ToolKind::McpStdio, "/x", &[("T", "lower_case")]),
            "env",
        ),
        (tool("a", ToolKind::McpStdio, "/x", &[("T", "PATH")]), "env"),
        (
            tool(
                "a",
                ToolKind::HttpApi,
                "https://x.example.com",
                &[("T", "Bad Header")],
            ),
            "header",
        ),
        (
            tool(
                "a",
                ToolKind::HttpApi,
                "https://x.example.com",
                &[("", "X-Key")],
            ),
            "vault",
        ),
    ];
    for (t, word) in cases {
        let said = problem(&t).unwrap_or_default();
        assert!(said.contains(word), "{said} lacks {word}");
    }
    for local in [
        "http://localhost:8080",
        "http://127.0.0.1/api",
        "http://[::1]",
    ] {
        assert_eq!(problem(&tool("a", ToolKind::HttpApi, local, &[])), None);
    }
    let sneaky = tool("a", ToolKind::HttpApi, "http://localhost.example.com", &[]);
    assert!(problem(&sneaky).is_some());
}

#[test]
fn verbs_split_reads_from_writes() {
    assert_eq!(verb("get"), Some(("GET".into(), true)));
    assert_eq!(verb(" Head "), Some(("HEAD".into(), true)));
    assert_eq!(verb("OPTIONS"), Some(("OPTIONS".into(), true)));
    for w in ["post", "PUT", "patch", "delete"] {
        assert_eq!(verb(w).map(|v| v.1), Some(false), "{w}");
    }
    assert_eq!(verb("CONNECT"), None);
    assert_eq!(verb(""), None);
}

#[test]
fn a_path_stays_under_its_base() {
    let base = "https://zabbix.example.com/api/";
    assert_eq!(
        join_url(base, "/api_jsonrpc.php?x=1").unwrap(),
        "https://zabbix.example.com/api/api_jsonrpc.php?x=1"
    );
    for bad in [
        "api",
        "//evil.example.com/x",
        "/../x",
        "/a/./b",
        "/a\\b",
        "/a b",
        "/a\nb",
    ] {
        assert!(join_url(base, bad).is_err(), "{bad:?}");
    }
    assert!(join_url(base, "/a?next=../b").is_ok());
}

#[test]
fn the_last_result_of_a_captured_transcript() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/claude/two-turns.jsonl"
    ))
    .unwrap();
    assert_eq!(last_result(&text).as_deref(), Some("two"));
    assert_eq!(last_result("not json\n{\"type\":\"assistant\"}"), None);
}

#[test]
fn offsets_parse_from_date_and_the_local_one_is_read() {
    assert_eq!(
        parse_offset("+0200\n"),
        time::UtcOffset::from_hms(2, 0, 0).ok()
    );
    assert_eq!(
        parse_offset("-0330"),
        time::UtcOffset::from_hms(-3, -30, 0).ok()
    );
    for bad in ["", "0200", "+02", "+02:00", "+2400x"] {
        assert_eq!(parse_offset(bad), None, "{bad}");
    }
    let path = "/usr/bin:/bin";
    assert_eq!(local_offset(path, Some("UTC")), Some(time::UtcOffset::UTC));
    assert_eq!(local_offset("", None), None, "no date on an empty PATH");
}

#[test]
fn urls_with_a_user_and_unmasked_header_names_are_refused() {
    let with_user = tool(
        "a",
        ToolKind::HttpApi,
        "https://bot:tok@zabbix.example.com/api",
        &[],
    );
    assert!(problem(&with_user).unwrap().contains("user or password"));
    let at_in_path = tool("a", ToolKind::HttpApi, "https://example.com/u/@me", &[]);
    assert_eq!(problem(&at_in_path), None);
    let plain = tool(
        "a",
        ToolKind::McpHttp,
        "https://x.example.com",
        &[("T", "X-Org")],
    );
    assert!(problem(&plain).unwrap().contains("audit masks"));
    let masked = tool(
        "a",
        ToolKind::McpHttp,
        "https://x.example.com",
        &[("T", "X-Auth-Org")],
    );
    assert_eq!(problem(&masked), None);
    let mut rpc = tool("a", ToolKind::McpHttp, "https://x.example.com", &[]);
    rpc.rpc_reads = Some(vec!["*.get".into()]);
    assert!(problem(&rpc).unwrap().contains("JSON-RPC"));
}

#[test]
fn encoded_dots_and_slashes_are_refused_in_a_path() {
    let base = "https://gitlab.example.com/api/v4/projects/12";
    for bad in ["/%2e%2e/users", "/%2E./x", "/a%2fb", "/a%5Cb"] {
        assert!(join_url(base, bad).is_err(), "{bad}");
    }
    assert!(join_url(base, "/issues?search=%20a").is_ok());
}

#[test]
fn a_json_rpc_body_reads_when_every_method_matches() {
    let reads: Vec<String> = RPC_READS.iter().map(|s| (*s).to_owned()).collect();
    let call = |m: &str| format!(r#"{{"jsonrpc":"2.0","method":"{m}","params":{{}},"id":1}}"#);
    assert!(rpc_read(&reads, Some(&call("host.get"))));
    assert!(rpc_read(&reads, Some(&call("apiinfo.version"))));
    assert!(!rpc_read(&reads, Some(&call("host.delete"))));
    assert!(!rpc_read(&reads, Some(&call("host.getx"))));
    let batch = format!("[{},{}]", call("host.get"), call("item.get"));
    assert!(rpc_read(&reads, Some(&batch)));
    let mixed = format!("[{},{}]", call("host.get"), call("host.update"));
    assert!(!rpc_read(&reads, Some(&mixed)));
    for bad in [
        None,
        Some("not json"),
        Some("[]"),
        Some(r#"{"params":{}}"#),
        Some("3"),
    ] {
        assert!(!rpc_read(&reads, bad), "{bad:?}");
    }
    let mid: Vec<String> = vec!["host*get".into(), "a*b*c".into()];
    assert!(rpc_read(&mid, Some(&call("host.massget"))));
    assert!(rpc_read(&mid, Some(&call("axbyc"))));
    assert!(!rpc_read(&mid, Some(&call("ab"))));
}

#[test]
fn a_json_rpc_body_names_each_method_with_its_count() {
    let call = |m: &str| format!(r#"{{"jsonrpc":"2.0","method":"{m}","id":1}}"#);
    let mut batch: Vec<String> = (0..40).map(|_| call("host.get")).collect();
    batch.insert(3, call("host.delete"));
    let body = format!("[{}]", batch.join(","));
    assert_eq!(
        rpc_methods(&body).as_deref(),
        Some("host.get ×40, host.delete ×1")
    );
    assert_eq!(
        rpc_methods(&call("apiinfo.version")).as_deref(),
        Some("apiinfo.version ×1")
    );
    assert_eq!(rpc_methods(r#"{"a":1}"#), None);
    assert_eq!(rpc_methods("not json"), None);
}

#[test]
fn the_note_tool_is_named_as_claude_code_calls_the_own_server() {
    assert_eq!(NOTE_WRITE_CALL, format!("mcp__{OWN}__note_write"));
}
