use super::*;

const PW: &str = "Qmzr8241kxtwplv307ab9";

fn found(text: &str) -> Vec<&str> {
    find(text).iter().map(|(s, e)| &text[*s..*e]).collect()
}

#[test]
fn a_password_given_to_a_command_is_found_whatever_it_looks_like() {
    for text in [
        format!("ansible-vault view --vault-password-file <(printf '%s' '{PW}') vault.yaml"),
        format!("ansible-vault view --vault-password-file=<(echo {PW}) v.yml"),
        format!("echo '{PW}' | ansible-vault view --vault-password-file /dev/stdin v.yml"),
        format!("printf '%s\\n' \"{PW}\" | docker login --password-stdin -u me"),
        format!("echo {PW} | sudo -S true"),
        format!("sshpass -p '{PW}' ssh host"),
        format!("mysql -u root -p{PW} db"),
        format!("psql --password={PW}"),
        format!("tool --db-pass \"{PW}\" run"),
        format!("vault login -token {PW}"),
    ] {
        assert_eq!(found(&text), [PW], "{text}");
    }
}

#[test]
fn the_same_inside_an_audit_payloads_json_is_found() {
    let text = format!(
        r#"Bash {{"command": "cd /w && ansible-vault view --vault-password-file <(printf '%s' '{PW}') group_vars/all/vault.yaml >/dev/null"}}"#
    );
    assert_eq!(found(&text), [PW]);
}

#[test]
fn files_variables_flags_and_short_values_are_left() {
    for text in [
        "ansible-vault view --vault-password-file ~/.vault_pass v.yml",
        "ansible-playbook --vault-password-file=/etc/ansible/pass site.yml",
        "tool --password \"$DB_PASSWORD\" run",
        "tool --password-env DB_PASSWORD",
        "tool --token-ttl 3600",
        "mysql -u root -p db",
        "ssh -p 2222 host",
        "tool --password --verbose",
        "tool --password true",
        "git commit -m 'pass the token along'",
        "cargo test --release",
        "tool --password=************",
    ] {
        assert!(found(text).is_empty(), "{text}: {:?}", found(text));
    }
}

#[test]
fn every_pattern_compiles() {
    assert!(patterns().iter().all(Option::is_some));
}
