use super::*;

const DOTENV: &str = include_str!("../../../../../tests/fixtures/redact/dotenv.env");
const YAML: &str = include_str!("../../../../../tests/fixtures/redact/config.yml");

fn masked(text: &str) -> String {
    let mut out = String::new();
    let mut at = 0;
    for (s, e) in values(text) {
        out.push_str(&text[at..s]);
        out.push('*');
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

#[test]
fn every_value_of_a_dotenv_file_goes_and_comments_stay() {
    let out = masked(DOTENV);
    assert!(out.starts_with("# widget settings\nAPP_NAME=*\nAPP_ENV=*\nDEBUG=*\n"));
    assert!(out.contains("export API_TOKEN=*\n"));
    assert!(out.contains("SECRET_KEY='*'\n"));
    for gone in [
        "hunter",
        "abcdefghij",
        "letmein",
        "topsecretvalue",
        "q8Zr2L",
        "8080",
    ] {
        assert!(!out.contains(gone), "{gone} left in {out}");
    }
}

#[test]
fn a_read_tool_result_keeps_its_line_numbers() {
    let read = "     1\tDB_PASSWORD=hunter\n     2\t# note\n3→token: \"abc\"\n";
    assert_eq!(
        masked(read),
        "     1\tDB_PASSWORD=*\n     2\t# note\n3→token: \"*\"\n"
    );
}

#[test]
fn yaml_json_and_ini_shapes_lose_their_values_and_keep_structure() {
    let src = concat!(
        "[db]\n",
        "db:\n",
        "  host: db.example.com\n",
        "  - user: app\n",
        "{\n",
        "  \"password\": \"hunter\",\n",
        "  \"nested\": {\n",
        "}\n",
        "block: |\n",
        "key := v\n",
        "url: https://example.com/a\n",
        "plain line without operator\n",
    );
    let want = concat!(
        "[db]\n",
        "db:\n",
        "  host: *\n",
        "  - user: *\n",
        "{\n",
        "  \"password\": \"*\",\n",
        "  \"nested\": {\n",
        "}\n",
        "block: |\n",
        "key := *\n",
        "url: *\n",
        "plain line without operator\n",
    );
    assert_eq!(masked(src), want);
    let y = masked(YAML);
    assert!(
        !y.contains("hunter") && !y.contains("topsecretvalue"),
        "{y}"
    );
}

#[test]
fn sensitive_names_match_by_file_name_case_insensitively() {
    let s = Sensitive::default();
    for p in [
        "/srv/acme/.env",
        ".env.production",
        "certs/server.PEM",
        "/home/dev/.ssh/id_ed25519",
        "aws/credentials",
        "group_vars/all/vault.yaml",
        "app-secrets.json",
        "/home/dev/.netrc",
        ".pgpass",
        "prod.tfvars",
        "tls.key",
    ] {
        assert!(s.matches(p), "{p}");
    }
    for p in [
        "src/secrets.rs",
        "vault/client.go",
        "README.md",
        "/srv/acme/widget/note.txt",
        "keys/",
        "",
    ] {
        assert!(!s.matches(p), "{p}");
    }
    assert!(Sensitive::new(&["[".into()]).is_err());
    let own = Sensitive::new(&["*.conf".into()]).unwrap_or_default();
    assert!(own.matches("/etc/app.conf") && !own.matches(".env"));
}

#[test]
fn shell_readers_and_redirects_name_the_paths_they_read() {
    for (cmd, want) in [
        ("cat .env", vec![".env"]),
        ("cat -n /srv/acme/.env | head -5", vec!["/srv/acme/.env"]),
        (
            "grep -i token config/.env.local",
            vec!["token", "config/.env.local"],
        ),
        ("cd /srv && source ./.env && make", vec!["./.env"]),
        (
            "FOO=1 sudo tail -f 'app secrets.env'",
            vec!["app secrets.env"],
        ),
        ("while read l; do echo $l; done < .pgpass", vec![".pgpass"]),
        ("echo $(cat ~/.netrc)", vec!["~/.netrc"]),
        (
            "/usr/bin/awk -F= '{print $2}' .env",
            vec!["{print $2}", ".env"],
        ),
        ("ls -la .env", vec![]),
        ("git diff", vec![]),
    ] {
        assert_eq!(read_paths(cmd), want, "{cmd}");
    }
    let s = Sensitive::default();
    assert_eq!(s.read_by(None, Some("cat -n .env")), Some(".env".into()));
    assert_eq!(s.read_by(Some("/a/.env"), None), Some("/a/.env".into()));
    assert_eq!(s.read_by(Some("/a/note.txt"), Some("ls .env")), None);
    assert_eq!(words(r#"a "b c" 'd' e\ f"#), ["a", "b c", "d", "e f"]);
    assert_eq!(words(r#""" x"#), ["", "x"]);
}
