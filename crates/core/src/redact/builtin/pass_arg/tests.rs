use super::*;

const PW: &str = "Qmzr8241kxtwplv307ab9";

const SURFACES: [Surface; 3] = [Surface::Wire, Surface::Archive, Surface::Precise];

fn found_on(text: &str, surface: Surface) -> Vec<&str> {
    find(text, surface)
        .iter()
        .map(|(s, e)| &text[*s..*e])
        .collect()
}

fn found(text: &str) -> Vec<&str> {
    let all: Vec<Vec<&str>> = SURFACES.iter().map(|s| found_on(text, *s)).collect();
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{text}: {all:?}");
    all.into_iter().next().unwrap_or_default()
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

#[test]
fn a_flag_whose_name_names_a_secret_is_read_off_the_wire_only() {
    let key = format!("0x{}", "c0ffee12".repeat(8));
    for text in [
        format!("cast send $TO --private-key {key}"),
        format!("cast send --legacy --private-key {key}"),
        format!("tool --api-key={key}"),
        format!("tool -account-key '{key}'"),
        format!("tool --key {key} --verbose"),
    ] {
        assert_eq!(found_on(&text, Surface::Wire), Vec::<&str>::new(), "{text}");
        for surface in [Surface::Archive, Surface::Precise] {
            assert_eq!(found_on(&text, surface), [key.as_str()], "{text}");
        }
    }
    let flagged = format!("tool --verbose --password {PW}");
    assert_eq!(found_on(&flagged, Surface::Precise), [PW]);
}

#[test]
fn a_key_flag_masks_only_key_material_and_a_seed_only_words() {
    for text in [
        "tool --key cache_v2",
        "tool --seed 42",
        "tool --salt rounds",
        "tool --private-key-file ./k.json",
        "tool --password-stdin --user me",
    ] {
        for surface in [Surface::Archive, Surface::Precise] {
            assert!(found_on(text, surface).is_empty(), "{text}");
        }
    }
    let phrase = format!("{} about", ["abandon"; 11].join(" "));
    let text = format!("tool --seed {phrase}");
    assert_eq!(found_on(&text, Surface::Precise), [phrase.as_str()]);
    assert!(found_on(&text, Surface::Wire).is_empty());
}
