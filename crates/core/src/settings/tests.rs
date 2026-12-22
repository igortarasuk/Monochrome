use super::*;
use crate::store::repos::{Meta, insert, tests::sample};
use std::collections::HashSet;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("mono-core-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn p(setting: Setting, text: &str) -> Parsed {
    setting.parse(text).unwrap()
}

const PUSH: Key<String> = Key::new(Setting::BranchPattern, || "{task}-{slug}".into());
const BINARY: Key<String> = Key::new(Setting::GitBinary, String::new);

fn settings() -> Settings {
    Settings::new(Store::open_in_memory().unwrap())
}

fn with_repo(s: &Settings, path: &str) -> Repo {
    let r = sample(path);
    insert(s.store().conn(), &r).unwrap();
    r
}

#[test]
fn defaults_apply_when_nothing_is_stored() {
    let s = settings();
    let g = GeneralSettings::load(&s).unwrap();
    assert_eq!(
        g,
        GeneralSettings {
            editor: String::new(),
            theme: Theme::Graphite,
            code_colours: CodeColours::Muted,
            glass: false,
            glass_opacity: 70,
            ui_font_size: 13,
            mono_font_size: 14,
            trailing_newline: TrailingNewline::Keep,
            inline_blame: true,
            diff_layout: DiffLayout::Mirror,
            diff_wrap: true,
            soft_wrap: SoftWrap::EditorWidth,
            file_icons: FileIcons::Material,
            minimap: true,
            motion: true,
            terminal_copy: true,
        }
    );
}

#[test]
fn every_setting_has_a_default_that_parses() {
    for setting in Setting::ALL {
        if setting.storage() == Storage::Table {
            let text = setting.default_text();
            let ok = setting.parse(&text).is_ok();
            let optional = matches!(setting, Setting::GitBinary | Setting::Editor);
            assert!(ok || optional, "{setting:?} default {text:?}");
        }
    }
}

#[test]
fn values_round_trip() {
    let s = settings();
    let general = GeneralSettings {
        editor: "code -g".into(),
        theme: Theme::Black,
        code_colours: CodeColours::Vivid,
        glass: true,
        glass_opacity: 55,
        ui_font_size: 15,
        mono_font_size: 14,
        trailing_newline: TrailingNewline::Ensure,
        inline_blame: false,
        diff_layout: DiffLayout::Stacked,
        diff_wrap: false,
        soft_wrap: SoftWrap::None,
        file_icons: FileIcons::SetiGrey,
        minimap: false,
        motion: false,
        terminal_copy: true,
    };
    general.save(&s).unwrap();
    assert_eq!(GeneralSettings::load(&s).unwrap(), general);
}

#[test]
fn a_repo_value_overrides_the_global_one_and_reset_restores_it() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let other = with_repo(&s, "/src/other");
    let scope = Scope::Repo(repo.id);
    s.set(&Scope::Global, &PUSH, &"confirm".to_string())
        .unwrap();
    assert_eq!(s.get(&scope, &PUSH).unwrap(), "confirm".to_string());
    s.set(&scope, &PUSH, &"allow".to_string()).unwrap();
    assert_eq!(s.get(&scope, &PUSH).unwrap(), "allow".to_string());
    assert_eq!(
        s.get(&Scope::Repo(other.id), &PUSH).unwrap(),
        "confirm".to_string()
    );
    assert_eq!(s.get(&Scope::Global, &PUSH).unwrap(), "confirm".to_string());
    assert_eq!(s.get_own(&Scope::Repo(other.id), &PUSH).unwrap(), None);
    assert!(s.reset(&scope, &PUSH).unwrap());
    assert!(!s.reset(&scope, &PUSH).unwrap());
    assert_eq!(s.get(&scope, &PUSH).unwrap(), "confirm".to_string());
}

#[test]
fn a_key_with_nothing_stored_reads_its_default() {
    assert_eq!(
        settings().get(&Scope::Global, &PUSH).unwrap(),
        "{task}-{slug}"
    );
    assert_eq!(settings().get_own(&Scope::Global, &PUSH).unwrap(), None);
}

#[test]
fn a_stored_value_of_the_wrong_type_is_an_error_not_a_default() {
    let s = settings();
    store::settings::set_text(s.store().conn(), "global", "general.theme", "\"neon\"").unwrap();
    assert!(matches!(
        s.get(&Scope::Global, &general::THEME),
        Err(Error::Json(_))
    ));
    assert!(matches!(
        s.get_own(&Scope::Global, &general::THEME),
        Err(Error::Json(_))
    ));
    let o = s.overview().unwrap();
    assert!(o.global.contains(&(Setting::Theme, "neon".into())));
}

#[test]
fn watch_fires_on_set_reset_and_write() {
    let s = settings();
    with_repo(&s, "/src/acme");
    let mut rx = s.watch(&general::THEME);
    assert_eq!(rx.borrow().seq, 0);
    let other = s.watch(&general::EDITOR);

    s.set(&Scope::Global, &general::THEME, &Theme::Black)
        .unwrap();
    assert!(rx.has_changed().unwrap(), "watcher was not told");
    assert_eq!(
        *rx.borrow_and_update(),
        Change {
            seq: 1,
            scope: Scope::Global
        }
    );
    assert!(!other.has_changed().unwrap());

    s.write(&Scope::Global, Setting::Theme, &p(Setting::Theme, "stone"))
        .unwrap();
    assert_eq!(rx.borrow_and_update().seq, 2);
    s.clear(&Scope::Global, Setting::Theme).unwrap();
    assert_eq!(rx.borrow_and_update().seq, 3);
    s.clear(&Scope::Global, Setting::Theme).unwrap();
    assert!(!rx.has_changed().unwrap(), "clearing nothing is no change");
}

#[test]
fn write_checks_scope_and_value() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let r = Scope::Repo(repo.id);
    assert!(
        s.write(&r, Setting::Theme, &p(Setting::Theme, "stone"))
            .is_err()
    );
    assert!(
        s.write(
            &Scope::Global,
            Setting::DefaultBranch,
            &p(Setting::DefaultBranch, "x")
        )
        .is_err()
    );
    assert!(Setting::UiFontSize.parse("99").is_err());
    s.write(
        &Scope::Global,
        Setting::UiFontSize,
        &p(Setting::UiFontSize, "13"),
    )
    .unwrap();
    assert!(s.clear(&r, Setting::DefaultBranch).is_err());
    assert!(s.clear(&r, Setting::Theme).is_err());
    s.write(
        &r,
        Setting::DefaultBranch,
        &p(Setting::DefaultBranch, "trunk"),
    )
    .unwrap();
    s.write(
        &r,
        Setting::AllowDirectCommits,
        &p(Setting::AllowDirectCommits, "true"),
    )
    .unwrap();
    let got = RepositorySettings::list(&s).unwrap();
    assert_eq!(got[0].default_branch, "trunk");
    assert!(got[0].allow_direct_commits);
    let gone = Scope::Repo(RepoId::new());
    assert!(
        s.write(
            &gone,
            Setting::DefaultBranch,
            &p(Setting::DefaultBranch, "x")
        )
        .is_err()
    );
}

#[test]
fn repository_accessor_edits_the_repo_row() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    RepositorySettings::set_default_branch(&s, repo.id, "trunk").unwrap();
    RepositorySettings::set_allow_direct_commits(&s, repo.id, true).unwrap();
    let got = &RepositorySettings::list(&s).unwrap()[0];
    assert_eq!(got.default_branch, "trunk");
    assert!(got.allow_direct_commits);
    let gone = RepoId::new();
    assert!(RepositorySettings::set_default_branch(&s, gone, "x").is_err());
    assert!(RepositorySettings::set_allow_direct_commits(&s, gone, true).is_err());
}

#[test]
fn overview_lists_globals_repos_and_overrides() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    s.write(
        &Scope::Global,
        Setting::Editor,
        &p(Setting::Editor, "code -g"),
    )
    .unwrap();
    s.write(
        &Scope::Repo(repo.id),
        Setting::BranchPattern,
        &p(Setting::BranchPattern, "x/{slug}"),
    )
    .unwrap();
    let o = s.overview().unwrap();
    let globals: Vec<Setting> = o.global.iter().map(|(s, _)| *s).collect();
    assert_eq!(
        globals,
        [
            Setting::Editor,
            Setting::MoreEditors,
            Setting::Theme,
            Setting::CodeColours,
            Setting::Glass,
            Setting::GlassOpacity,
            Setting::UiFontSize,
            Setting::MonoFontSize,
            Setting::TrailingNewline,
            Setting::InlineBlame,
            Setting::DiffLayout,
            Setting::DiffWrap,
            Setting::SoftWrap,
            Setting::FileIcons,
            Setting::Minimap,
            Setting::Motion,
            Setting::TerminalCopy,
            Setting::LogLevel,
            Setting::LintTflint,
            Setting::LintAnsibleLint,
            Setting::LintGolangciLint,
            Setting::LintGovulncheck,
            Setting::GitBinary,
            Setting::BranchPattern,
            Setting::ForgeRefreshSecs,
            Setting::DiffLongLineChars,
            Setting::Sounds,
            Setting::Banners,
            Setting::NotifyAgentDone,
            Setting::NotifyNeedsInput,
            Setting::NotifyCiFailed,
            Setting::LinearEndpoint,
            Setting::LinearKeyFile,
            Setting::LinearTeam,
            Setting::LinearProjects,
            Setting::LinearPlanner,
            Setting::LinearWeekTargetHours,
            Setting::LinearRefreshSecs,
            Setting::AgentProfiles,
            Setting::AuditRetentionDays,
            Setting::AuditProxy,
            Setting::AuditSensitiveFiles,
            Setting::ApiUpstream,
            Setting::AuditRules,
        ]
    );
    assert!(o.secrets_set.is_empty());
    assert!(!globals.contains(&Setting::LinearToken));
    assert!(o.global.contains(&(Setting::Editor, "code -g".into())));
    assert!(o.global.contains(&(Setting::UiFontSize, "13".into())));
    assert_eq!(o.repos.len(), 1);
    assert_eq!(o.repos[0].repo, repo);
    assert_eq!(
        o.repos[0].overrides,
        vec![(Setting::BranchPattern, "x/{slug}".into())]
    );
}

#[test]
fn open_at_creates_the_directory() {
    let dir = TempDir::new();
    let path = dir.0.join("a/b/mono.db");
    let s = Settings::open_at(&path).unwrap();
    s.set(&Scope::Global, &general::EDITOR, &"vim".to_string())
        .unwrap();
    assert!(path.exists());
    drop(s);
    let again = Settings::open_at(&path).unwrap();
    assert_eq!(again.get(&Scope::Global, &general::EDITOR).unwrap(), "vim");
    let plain = dir.0.join("plain");
    std::fs::write(&plain, b"").unwrap();
    assert!(
        Settings::open_at(&plain.join("x.db")).is_err(),
        "a file, not a folder"
    );
}

#[test]
fn scope_text_round_trips() {
    let id = RepoId::new();
    assert_eq!(Scope::parse(&Scope::Global.text()), Some(Scope::Global));
    assert_eq!(Scope::parse(&Scope::Repo(id).text()), Some(Scope::Repo(id)));
    assert_eq!(Scope::parse("x"), None);
}

#[test]
fn field_validation_table() {
    let cases: &[(Setting, &str, bool)] = &[
        (Setting::GitBinary, "/usr/bin/git", true),
        (Setting::GitBinary, "git", false),
        (Setting::Editor, "code -g", true),
        (Setting::Editor, "\"my editor\" --wait", true),
        (Setting::Editor, "code 'unterminated", false),
        (Setting::Theme, "black", true),
        (Setting::Theme, "blue", false),
        (Setting::TrailingNewline, "ensure", true),
        (Setting::TrailingNewline, "strip", true),
        (Setting::TrailingNewline, "trim", false),
        (Setting::InlineBlame, "false", true),
        (Setting::InlineBlame, "off", false),
        (Setting::DiffLayout, "stacked", true),
        (Setting::DiffLayout, "mirror", true),
        (Setting::DiffLayout, "unified", false),
        (Setting::SoftWrap, "none", true),
        (Setting::SoftWrap, "editor_width", true),
        (Setting::SoftWrap, "off", false),
        (Setting::BranchPattern, "{task}-{slug}", true),
        (Setting::BranchPattern, "", false),
        (Setting::BranchPattern, "a b", false),
        (Setting::DefaultBranch, "main", true),
        (Setting::DefaultBranch, "-x", false),
        (Setting::DefaultBranch, "a..b", false),
        (Setting::DefaultBranch, "a b", false),
        (Setting::AllowDirectCommits, "true", true),
        (Setting::AllowDirectCommits, "yes", false),
        (Setting::UiFontSize, "8", true),
        (Setting::UiFontSize, "32", true),
        (Setting::UiFontSize, "7", false),
        (Setting::UiFontSize, "33", false),
        (Setting::MonoFontSize, "x", false),
        (Setting::MonoFontSize, "-1", false),
    ];
    for (setting, text, ok) in cases {
        assert_eq!(setting.parse(text).is_ok(), *ok, "{setting:?} {text:?}");
    }
    assert_eq!(Setting::UiFontSize.parse(" 14 ").unwrap().text(), "14");
    assert_eq!(
        Setting::AllowDirectCommits.parse("true").unwrap().text(),
        "true"
    );
}

#[test]
fn metadata_is_consistent() {
    for setting in Setting::ALL {
        assert_eq!(Setting::from_name(setting.name()), Some(setting));
        assert!(!setting.label().is_empty() && !setting.hint().is_empty());
        let _ = setting.section().title();
        if setting.storage() == Storage::RepoRow {
            assert_eq!(setting.scope_kind(), ScopeKind::Repo);
        }
    }
    assert_eq!(Setting::from_name("nope"), None);
    let names: HashSet<&str> = Setting::ALL.iter().map(|s| s.name()).collect();
    assert_eq!(names.len(), Setting::ALL.len());
    assert_eq!(
        Section::ALL.map(Section::title),
        [
            "General",
            "Repositories",
            "Git",
            "Notifications",
            "Linear",
            "Agents",
            "Monos",
            "Audit",
            "Sync",
            "Tools"
        ]
    );
    for s in Setting::ALL {
        assert!(Section::ALL.contains(&s.section()));
    }
    assert_eq!(value_text(&json!(true)), "true");
    assert_eq!(value_text(&json!("x")), "x");
    assert_eq!(Setting::DefaultBranch.default_text(), "");
    assert_eq!(Setting::AllowDirectCommits.default_text(), "false");
}

#[test]
fn split_argv_table() {
    let ok: &[(&str, &[&str])] = &[
        ("", &[]),
        ("   ", &[]),
        ("code -g", &["code", "-g"]),
        ("  a   b ", &["a", "b"]),
        ("'a b' c", &["a b", "c"]),
        ("\"a b\" c", &["a b", "c"]),
        ("\"a\\\"b\" \"c\\\\d\" \"e\\x\"", &["a\"b", "c\\d", "e\\x"]),
        ("a\\ b", &["a b"]),
        ("''", &[""]),
        ("a'b'\"c\"", &["abc"]),
        ("$HOME `x` *", &["$HOME", "`x`", "*"]),
    ];
    for (line, want) in ok {
        assert_eq!(split_argv(line).unwrap(), *want, "{line:?}");
    }
    for bad in ["'a", "\"a", "\"a\\", "a\\"] {
        assert!(split_argv(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn typed_set_and_reset_check_scope_and_value() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let r = Scope::Repo(repo.id);
    assert!(s.set(&r, &general::THEME, &Theme::Black).is_err());
    assert!(s.reset(&r, &general::THEME).is_err());
    assert!(s.set(&Scope::Global, &BINARY, &"git".to_string()).is_err());
    assert!(s.set(&Scope::Global, &general::UI_FONT_SIZE, &99).is_err());
    assert_eq!(s.get(&Scope::Global, &general::UI_FONT_SIZE).unwrap(), 13);
    s.set(&Scope::Global, &BINARY, &"/usr/bin/git".to_string())
        .unwrap();
}

#[test]
fn the_repository_accessor_validates_and_notifies_watchers() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let mut branch = s.watch_setting(Setting::DefaultBranch);
    let mut direct = s.watch_setting(Setting::AllowDirectCommits);
    assert!(RepositorySettings::set_default_branch(&s, repo.id, "bad name").is_err());
    assert!(RepositorySettings::set_default_branch(&s, repo.id, "-x").is_err());
    assert!(
        !branch.has_changed().unwrap(),
        "a refused value tells nobody"
    );
    RepositorySettings::set_default_branch(&s, repo.id, "trunk").unwrap();
    assert_eq!(
        *branch.borrow_and_update(),
        Change {
            seq: 1,
            scope: Scope::Repo(repo.id)
        }
    );
    assert!(!direct.has_changed().unwrap());
    RepositorySettings::set_allow_direct_commits(&s, repo.id, true).unwrap();
    assert_eq!(direct.borrow_and_update().seq, 1);
    assert!(RepositorySettings::set_allow_direct_commits(&s, RepoId::new(), true).is_err());
}

#[test]
fn register_is_idempotent_on_the_path_and_validates_the_name() {
    let s = settings();
    let path = Path::new("/src/acme");
    let r = RepositorySettings::register(&s, path, " acme ").unwrap();
    assert_eq!((r.name.as_str(), r.path.as_path()), ("acme", path));
    assert_eq!(r.default_branch, "main");
    assert!(!r.allow_direct_commits);
    let again = RepositorySettings::register(&s, path, "other name").unwrap();
    assert_eq!(again, r, "the existing row is returned unchanged");
    assert_eq!(RepositorySettings::list(&s).unwrap(), vec![r]);
    assert!(RepositorySettings::register(&s, Path::new("/src/x"), "  ").is_err());
    assert_eq!(RepositorySettings::list(&s).unwrap().len(), 1);
}

#[test]
fn editors_are_the_first_command_then_the_more_editors() {
    let s = settings();
    assert!(GeneralSettings::editors(&s).unwrap().is_empty());
    s.write(
        &Scope::Global,
        Setting::MoreEditors,
        &p(Setting::MoreEditors, " zed \n\n'my ed' -w | x\n"),
    )
    .unwrap();
    assert_eq!(
        GeneralSettings::editors(&s).unwrap(),
        ["zed", "'my ed' -w | x"],
        "a pipe is just a character"
    );
    s.write(
        &Scope::Global,
        Setting::Editor,
        &p(Setting::Editor, "code -n"),
    )
    .unwrap();
    assert_eq!(
        GeneralSettings::editors(&s).unwrap(),
        ["code -n", "zed", "'my ed' -w | x"]
    );
    assert_eq!(
        Setting::MoreEditors.parse("a\n  b ").unwrap().text(),
        "a\nb"
    );
    assert!(Setting::MoreEditors.parse("ok\n'open").is_err());
    assert_eq!(Setting::MoreEditors.parse("").unwrap().text(), "");
    let stored = store::settings::get_text(s.store().conn(), "global", "general.more_editors")
        .unwrap()
        .unwrap();
    assert_eq!(stored, r#"["zed","'my ed' -w | x"]"#);
}

#[test]
fn notification_flags_default_on_and_a_project_overrides_them() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    for flag in [
        Setting::NotifyAgentDone,
        Setting::NotifyNeedsInput,
        Setting::NotifyCiFailed,
    ] {
        assert_eq!(flag.section(), Section::Notifications);
        assert_eq!(
            (flag.kind(), flag.scope_kind()),
            (Kind::Bool, ScopeKind::Both)
        );
        assert_eq!(flag.default_text(), "true");
        assert!(flag.parse("maybe").is_err());
        s.write(&Scope::Repo(repo.id), flag, &p(flag, "false"))
            .unwrap();
    }
    let o = s.overview().unwrap();
    assert!(o.global.contains(&(Setting::NotifyCiFailed, "true".into())));
    assert_eq!(o.repos[0].overrides.len(), 3);
    assert_eq!(Section::Notifications.title(), "Notifications");
}

#[test]
fn identity_is_checked_then_stored_and_a_rename_keeps_the_path() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let set = |m: Meta| RepositorySettings::set_meta(&s, repo.id, &m);
    set(Meta::Colour(Some("lane3".into()))).unwrap();
    set(Meta::Glyph(Some("hedgehog".into()))).unwrap();
    set(Meta::LogoPath(Some("/img/a.png".into()))).unwrap();
    set(Meta::BackgroundPath(Some("/img/b.png".into()))).unwrap();
    set(Meta::Pinned(true)).unwrap();
    set(Meta::Archived(true)).unwrap();
    set(Meta::MutedUntil(Some("2026-10-17T00:00:00+03:00".into()))).unwrap();
    let got = &RepositorySettings::list(&s).unwrap()[0];
    assert_eq!(got.meta.colour.as_deref(), Some("lane3"));
    assert_eq!(got.meta.glyph.as_deref(), Some("hedgehog"));
    assert!(got.meta.pinned && got.meta.archived);
    assert_eq!(
        got.meta.muted_until.as_deref(),
        Some("2026-10-17T00:00:00+03:00")
    );
    for bad in [
        Meta::Colour(Some("Red!".into())),
        Meta::Glyph(Some(String::new())),
        Meta::Glyph(Some("crab".into())),
        Meta::LogoPath(Some("rel/a.png".into())),
        Meta::BackgroundPath(Some("a.png".into())),
        Meta::MutedUntil(Some("soon".into())),
    ] {
        assert!(set(bad.clone()).is_err(), "{bad:?}");
    }
    set(Meta::Colour(None)).unwrap();
    assert!(RepositorySettings::set_meta(&s, RepoId::new(), &Meta::Pinned(true)).is_err());
    RepositorySettings::rename(&s, repo.id, "  Acme Corp ").unwrap();
    let got = &RepositorySettings::list(&s).unwrap()[0];
    assert_eq!(
        (got.name.as_str(), got.path.as_path()),
        ("Acme Corp", repo.path.as_path())
    );
    for bad in ["", "   ", "a\nb", &"x".repeat(81)] {
        assert!(
            RepositorySettings::rename(&s, repo.id, bad).is_err(),
            "{bad:?}"
        );
    }
    assert!(RepositorySettings::rename(&s, RepoId::new(), "x").is_err());
}

#[test]
fn unregistering_removes_the_row_and_its_settings() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    s.write(
        &Scope::Repo(repo.id),
        Setting::NotifyCiFailed,
        &p(Setting::NotifyCiFailed, "false"),
    )
    .unwrap();
    assert!(RepositorySettings::unregister(&s, repo.id).unwrap());
    assert!(RepositorySettings::list(&s).unwrap().is_empty());
    assert_eq!(
        store::settings::get_text(
            s.store().conn(),
            &Scope::Repo(repo.id).text(),
            "notify.ci_failed"
        )
        .unwrap(),
        None
    );
    assert!(!RepositorySettings::unregister(&s, repo.id).unwrap());
}

#[test]
fn the_eight_animals_are_accepted_as_a_glyph_and_the_old_mascots_are_refused() {
    let dir = TempDir::new();
    let path = dir.0.join("avatars.db");
    let s = Settings::open_at(&path).unwrap();
    let repo = with_repo(&s, "/src/acme");
    for name in crate::domain::AVATAR_NAMES {
        RepositorySettings::set_meta(&s, repo.id, &Meta::Glyph(Some(name.into()))).unwrap();
        Shelf::default().set_glyph("Zabbix", Some(name)).unwrap();
    }
    for old in [
        "crab", "squid", "octopus", "ufo", "ghost", "robot", "skull", "bug", "bat", "rocket",
        "mushroom", "folder", "Cat", "",
    ] {
        let glyph = Meta::Glyph(Some(old.into()));
        assert!(
            RepositorySettings::set_meta(&s, repo.id, &glyph).is_err(),
            "{old:?}"
        );
        assert!(
            Shelf::default().set_glyph("Zabbix", Some(old)).is_err(),
            "{old:?}"
        );
    }
    drop(s);
    let s = Settings::open_at(&path).unwrap();
    let got = &RepositorySettings::list(&s).unwrap()[0];
    assert_eq!(
        got.meta.glyph.as_deref(),
        Some("hedgehog"),
        "the last good one"
    );
    RepositorySettings::set_meta(&s, repo.id, &Meta::Glyph(None)).unwrap();
    assert_eq!(RepositorySettings::list(&s).unwrap()[0].meta.glyph, None);
}

#[test]
fn the_linear_section_reads_its_two_global_values() {
    let s = settings();
    assert_eq!(LinearSettings::load(&s).unwrap(), LinearSettings::default());
    for setting in [Setting::LinearEndpoint, Setting::LinearKeyFile] {
        assert_eq!(setting.section(), Section::Linear);
        assert_eq!(setting.scope_kind(), ScopeKind::Global);
        assert_eq!(setting.kind(), Kind::Text);
        assert_eq!(setting.default_text(), "");
    }
    let url = "https://example.com/graphql";
    s.write(
        &Scope::Global,
        Setting::LinearEndpoint,
        &p(Setting::LinearEndpoint, url),
    )
    .unwrap();
    s.write(
        &Scope::Global,
        Setting::LinearKeyFile,
        &p(Setting::LinearKeyFile, "/keys/linear"),
    )
    .unwrap();
    let got = LinearSettings::load(&s).unwrap();
    assert_eq!(
        (got.endpoint.as_str(), got.key_file.as_str()),
        (url, "/keys/linear")
    );
}

#[test]
fn the_sprint_settings_have_their_defaults() {
    let s = settings();
    let got = LinearSettings::load(&s).unwrap();
    assert_eq!(got.team, "");
    assert_eq!(got.week_target_hours, 40);
    for (setting, default) in [
        (Setting::LinearTeam, ""),
        (Setting::LinearWeekTargetHours, "40"),
    ] {
        assert_eq!(setting.section(), Section::Linear);
        assert_eq!(setting.scope_kind(), ScopeKind::Global);
        assert_eq!(setting.default_text(), default);
        assert!(!setting.label().is_empty() && !setting.hint().is_empty());
        assert!(setting.check_scope(&Scope::Repo(RepoId::new())).is_err());
    }
    assert_eq!(Setting::LinearTeam.name(), "linear.team");
    assert_eq!(Setting::LinearTeam.kind(), Kind::Text);
    assert_eq!(
        Setting::LinearWeekTargetHours.name(),
        "linear.week_target_hours"
    );
    assert_eq!(
        Setting::LinearWeekTargetHours.kind(),
        Kind::Number { min: 1, max: 80 }
    );
}

#[test]
fn the_team_key_has_no_spaces_and_may_be_empty() {
    let t = Setting::LinearTeam;
    assert_eq!(t.parse("").unwrap().text(), "");
    assert_eq!(t.parse(" ENG ").unwrap().text(), "ENG");
    assert_eq!(t.parse("Dev Ops").unwrap_err(), "a team key has no spaces");
}

#[test]
fn the_default_labels_row_is_gone_from_every_listing() {
    assert!(
        Setting::ALL
            .iter()
            .all(|s| s.name() != "linear.default_labels")
    );
    assert_eq!(
        Setting::ALL.len(),
        54,
        "AgentBypass, TerminalCopy, AgentTools, Glass, LinearRefreshSecs, GlassOpacity, Sounds, Banners, LinearProjects, LinearPlanner added; CodeColours added; PushPolicy and ProjectGroup removed (docs/02 2.5)"
    );
    let linear: Vec<Setting> = Setting::ALL
        .into_iter()
        .filter(|s| s.section() == Section::Linear)
        .collect();
    assert_eq!(
        linear,
        [
            Setting::LinearToken,
            Setting::LinearEndpoint,
            Setting::LinearKeyFile,
            Setting::LinearTeam,
            Setting::LinearProjects,
            Setting::LinearPlanner,
            Setting::LinearWeekTargetHours,
            Setting::LinearRefreshSecs,
        ]
    );
}

#[test]
fn rows_written_before_the_change_still_load() {
    let s = settings();
    let g = Scope::Global.text();
    {
        let guard = s.store();
        let c = guard.conn();
        for (key, json) in [
            ("linear.endpoint", "\"https://example.com/graphql\""),
            ("linear.key_file", "\"/keys/linear\""),
            ("linear.team", "\"ENG\""),
            ("linear.week_target_hours", "36"),
            ("linear.default_labels", "\"Ops, Planning\""),
        ] {
            store::settings::set_text(c, &g, key, json).unwrap();
        }
    }
    let got = LinearSettings::load(&s).unwrap();
    assert_eq!(got.endpoint, "https://example.com/graphql");
    assert_eq!(got.key_file, "/keys/linear");
    assert_eq!(got.team, "ENG");
    assert_eq!(got.week_target_hours, 36);
    let o = s.overview().unwrap();
    assert!(
        o.global
            .iter()
            .all(|(s, _)| s.name() != "linear.default_labels")
    );
}

#[test]
fn the_token_is_a_secret_kept_out_of_rows_and_overview() {
    let t = Setting::LinearToken;
    assert_eq!(t.kind(), Kind::Secret);
    assert_eq!(t.section(), Section::Linear);
    assert_eq!(t.scope_kind(), ScopeKind::Global);
    assert_eq!(t.name(), "linear.token");
    let s = settings();
    assert_eq!(s.secret(t).unwrap(), None);
    s.set_secret(t, "  lin_api_secret  ").unwrap();
    assert_eq!(s.secret(t).unwrap().as_deref(), Some("lin_api_secret"));
    let o = s.overview().unwrap();
    assert_eq!(o.secrets_set, [t]);
    assert!(o.global.iter().all(|(s, _)| *s != t));
    assert!(!format!("{o:?}").contains("lin_api_secret"));
    {
        let guard = s.store();
        assert_eq!(
            store::settings::get_text(guard.conn(), &Scope::Global.text(), "linear.token").unwrap(),
            None,
            "never a setting row"
        );
    }
    assert!(s.clear_secret(t).unwrap());
    assert!(!s.clear_secret(t).unwrap());
    assert_eq!(s.secret(t).unwrap(), None);
    assert!(s.overview().unwrap().secrets_set.is_empty());
}

#[test]
fn the_token_is_checked_and_its_errors_do_not_echo_it() {
    let t = Setting::LinearToken;
    let s = settings();
    for bad in ["", "   ", "two words", "tab\tbed", &"x".repeat(513)] {
        let err = s.set_secret(t, bad).unwrap_err().to_string();
        assert!(!err.contains(bad) || bad.is_empty(), "{err}");
    }
    assert_eq!(s.secret(t).unwrap(), None);
    assert!(s.set_secret(t, &"x".repeat(512)).is_ok());
    assert!(t.parse("a b").is_err());
    let err = s.set_secret(Setting::Theme, "x").unwrap_err().to_string();
    assert!(err.contains("not a secret"));
    assert!(s.clear_secret(Setting::Theme).is_err());
    assert!(s.secret(Setting::Theme).is_err());
}

#[test]
fn a_secret_cannot_be_written_or_cleared_as_a_row() {
    let s = settings();
    let t = Setting::LinearToken;
    let parsed = p(t, "tok");
    assert!(s.write(&Scope::Global, t, &parsed).is_err());
    assert!(s.clear(&Scope::Global, t).is_err());
    assert_eq!(s.secret(t).unwrap(), None);
}

#[test]
fn a_token_change_wakes_its_watchers() {
    let s = settings();
    let t = Setting::LinearToken;
    let rx = s.watch_setting(t);
    s.set_secret(t, "tok").unwrap();
    assert_eq!(rx.borrow().seq, 1);
    s.clear_secret(t).unwrap();
    assert_eq!(rx.borrow().seq, 2);
    s.clear_secret(t).unwrap();
    assert_eq!(rx.borrow().seq, 2, "nothing cleared, nothing sent");
}

#[test]
fn the_endpoint_key_file_and_sensitive_files_are_advanced_and_the_target_has_no_row() {
    let advanced: Vec<Setting> = Setting::ALL.into_iter().filter(|s| s.advanced()).collect();
    assert_eq!(
        advanced,
        [
            Setting::LinearEndpoint,
            Setting::LinearKeyFile,
            Setting::LinearProjects,
            Setting::LinearRefreshSecs,
            Setting::AuditSensitiveFiles
        ]
    );
    let hidden: Vec<Setting> = Setting::ALL
        .into_iter()
        .filter(|s| !s.in_overlay())
        .collect();
    assert_eq!(
        hidden,
        [
            Setting::DiffWrap,
            Setting::LinearPlanner,
            Setting::LinearWeekTargetHours,
            Setting::AgentProfile,
            Setting::AgentCheckout,
            Setting::SessionEnv,
            Setting::AuditRules
        ]
    );
}

#[test]
fn the_project_knobs_are_explicit_rows_and_the_mode_a_fixed_list() {
    let help = include_str!("../../../../tests/fixtures/claude/help.txt");
    let cli: Vec<&str> = help
        .split("--permission-mode <mode>")
        .nth(1)
        .and_then(|t| t.split(')').next())
        .unwrap()
        .split('"')
        .skip(1)
        .step_by(2)
        .collect();
    let Kind::Choice(words) = Setting::AgentMode.kind() else {
        panic!("the mode is a fixed list");
    };
    assert_eq!(words, cli.as_slice(), "the captured --help's list");
    for s in [
        Setting::AgentModel,
        Setting::AgentMode,
        Setting::AgentEffort,
    ] {
        assert!(s.in_overlay(), "{s:?}");
        assert_eq!(s.section(), Section::Agents);
        assert!(!s.hint().to_lowercase().contains("default"), "{s:?}");
    }
    assert_eq!(Setting::AgentModel.kind(), Kind::Text);
    assert_eq!(Setting::AgentEffort.kind(), Kind::Text);
    assert!(Setting::AgentMode.parse("plan").is_ok());
    assert!(Setting::AgentMode.parse("").is_ok(), "nothing saved yet");
    assert!(
        Setting::AgentMode.parse("default").is_err(),
        "shown as manual"
    );
    assert!(Setting::AgentMode.parse("sometimes").is_err());
    let s = settings();
    let repo = with_repo(&s, "/src/acme").id;
    AgentSettings::choose_mode(&s, repo, Some("bypassPermissions")).unwrap();
    AgentSettings::choose_model(&s, repo, Some("claude-haiku-5-5")).unwrap();
    AgentSettings::choose_effort(&s, repo, Some("xhigh")).unwrap();
    let got = AgentSettings::chosen(&s, repo).unwrap();
    assert_eq!(
        (
            got.model.as_deref(),
            got.mode.as_deref(),
            got.effort.as_deref()
        ),
        (
            Some("claude-haiku-5-5"),
            Some("bypassPermissions"),
            Some("xhigh")
        )
    );
    assert!(AgentSettings::choose_mode(&s, repo, Some("default")).is_err());
}

#[test]
fn the_checkout_is_per_repo_and_defaults_to_an_own_worktree() {
    let s = settings();
    let repo = crate::domain::RepoId::new();
    assert_eq!(
        AgentSettings::checkout(&s, repo).unwrap(),
        Checkout::Worktree
    );
    AgentSettings::choose_checkout(&s, repo, Checkout::Current).unwrap();
    assert_eq!(
        AgentSettings::checkout(&s, repo).unwrap(),
        Checkout::Current
    );
    let other = crate::domain::RepoId::new();
    assert_eq!(
        AgentSettings::checkout(&s, other).unwrap(),
        Checkout::Worktree
    );
    let c = Setting::AgentCheckout;
    assert_eq!(c.scope_kind(), ScopeKind::Repo);
    assert_eq!(c.default_text(), "worktree");
    assert_eq!(c.parse(" current ").unwrap().text(), "current");
    assert!(
        c.parse("elsewhere")
            .unwrap_err()
            .contains("worktree, current")
    );
    AgentSettings::choose_checkout(&s, repo, Checkout::Worktree).unwrap();
    assert_eq!(Checkout::Worktree.word(), "worktree");
}

#[test]
fn bypass_is_a_per_repo_switch_off_until_allowed() {
    let s = settings();
    let repo = crate::domain::RepoId::new();
    assert!(!AgentSettings::bypass(&s, repo).unwrap());
    AgentSettings::allow_bypass(&s, repo, true).unwrap();
    assert!(AgentSettings::bypass(&s, repo).unwrap());
    assert!(!AgentSettings::bypass(&s, crate::domain::RepoId::new()).unwrap());
    AgentSettings::allow_bypass(&s, repo, false).unwrap();
    assert!(!AgentSettings::bypass(&s, repo).unwrap());
    let b = Setting::AgentBypass;
    assert_eq!((b.scope_kind(), b.kind()), (ScopeKind::Repo, Kind::Bool));
    assert_eq!(b.default_text(), "false");
    assert_eq!(b.section(), Section::Agents);
    assert!(b.parse("yes").is_err());
}

#[test]
fn the_week_target_is_between_one_and_eighty() {
    let w = Setting::LinearWeekTargetHours;
    assert_eq!(w.parse(" 1 ").unwrap().text(), "1");
    assert_eq!(w.parse("80").unwrap().text(), "80");
    assert_eq!(w.parse("0").unwrap_err(), "between 1 and 80");
    assert_eq!(w.parse("81").unwrap_err(), "between 1 and 80");
    for bad in ["", "-1", "1.5", "week"] {
        assert_eq!(w.parse(bad).unwrap_err(), "a whole number", "{bad}");
    }
    let s = settings();
    s.write(&Scope::Global, w, &p(w, "36")).unwrap();
    assert_eq!(LinearSettings::load(&s).unwrap().week_target_hours, 36);
    let set = s.set(&Scope::Global, &linear::WEEK_TARGET, &90);
    assert!(set.is_err());
}

#[test]
fn linear_values_are_checked() {
    let e = Setting::LinearEndpoint;
    for ok in [
        "",
        "https://example.com/graphql",
        "http://127.0.0.1:9/graphql",
        "http://localhost/graphql",
        "http://[::1]:8080",
    ] {
        assert!(e.parse(ok).is_ok(), "{ok}");
    }
    for bad in [
        "ftp://x",
        "http://example.com/graphql",
        "http://localhost.example.com/",
        "https://a b",
    ] {
        assert_eq!(
            e.parse(bad).unwrap_err(),
            "https, or http to 127.0.0.1, localhost or [::1]",
            "{bad}"
        );
    }
    let k = Setting::LinearKeyFile;
    assert!(k.parse("").is_ok());
    assert_eq!(
        k.parse("key").unwrap_err(),
        "the key file must be an absolute path"
    );
    assert!(
        Setting::LinearKeyFile
            .check_scope(&Scope::Repo(RepoId::new()))
            .is_err()
    );
}

#[test]
fn the_long_line_cap_is_a_global_git_number_of_characters() {
    let s = Setting::DiffLongLineChars;
    assert_eq!(s.name(), "diff.long_line_chars");
    assert_eq!(s.section(), Section::Git);
    assert_eq!(s.scope_kind(), ScopeKind::Global);
    assert_eq!(
        s.kind(),
        Kind::Number {
            min: 100,
            max: 60_000
        }
    );
    assert_eq!(s.default_text(), "10000");
    assert_eq!(s.parse(" 2000 ").unwrap().text(), "2000");
    assert_eq!(s.parse("99").unwrap_err(), "between 100 and 60000");
    assert_eq!(s.parse("60001").unwrap_err(), "between 100 and 60000");
    assert_eq!(s.parse("long").unwrap_err(), "a whole number");
}

#[test]
fn the_refresh_period_is_a_global_git_number_from_zero_to_an_hour() {
    let s = Setting::ForgeRefreshSecs;
    assert_eq!(s.name(), "forge.refresh_secs");
    assert_eq!(s.section(), Section::Git);
    assert_eq!(s.scope_kind(), ScopeKind::Global);
    assert_eq!(s.kind(), Kind::Number { min: 0, max: 3600 });
    assert_eq!(s.default_text(), "60");
    assert_eq!(s.parse(" 0 ").unwrap().text(), "0");
    assert_eq!(s.parse("3600").unwrap().text(), "3600");
    assert_eq!(s.parse("3601").unwrap_err(), "between 0 and 3600");
    for bad in ["", "-1", "1.5", "soon"] {
        assert_eq!(s.parse(bad).unwrap_err(), "a whole number", "{bad}");
    }
    assert!(s.check_scope(&Scope::Repo(RepoId::new())).is_err());
    assert!(!s.label().is_empty() && !s.hint().is_empty());
}

#[test]
fn lint_switches_are_on_by_default_and_overridable_per_repo() {
    let s = settings();
    let repo = RepositorySettings::register(&s, Path::new("/src/acme"), "acme")
        .unwrap()
        .id;
    let lint = [
        (Setting::LintTflint, "lint.tflint"),
        (Setting::LintAnsibleLint, "lint.ansible_lint"),
        (Setting::LintGolangciLint, "lint.golangci_lint"),
        (Setting::LintGovulncheck, "lint.govulncheck"),
    ];
    for (setting, name) in lint {
        assert_eq!(setting.name(), name);
        assert_eq!(setting.section(), Section::Repositories);
        assert_eq!(setting.scope_kind(), ScopeKind::Both);
        assert_eq!(setting.kind(), Kind::Bool);
        assert_eq!(setting.default_text(), "true");
        assert!(setting.parse("maybe").is_err());
        let key: Key<bool> = Key::new(setting, || true);
        let off = setting.parse("false").unwrap();
        s.write(&Scope::Repo(repo), setting, &off).unwrap();
        assert!(!s.get(&Scope::Repo(repo), &key).unwrap());
        assert!(s.get(&Scope::Global, &key).unwrap());
        s.write(&Scope::Global, setting, &off).unwrap();
        assert!(!s.get(&Scope::Global, &key).unwrap());
        let on = setting.parse("true").unwrap();
        s.write(&Scope::Repo(repo), setting, &on).unwrap();
        assert!(s.get(&Scope::Repo(repo), &key).unwrap());
    }
}

#[test]
fn inline_blame_is_a_general_flag_that_defaults_on() {
    let b = Setting::InlineBlame;
    assert_eq!(b.section(), Section::General);
    assert_eq!((b.kind(), b.scope_kind()), (Kind::Bool, ScopeKind::Global));
    assert_eq!(b.default_text(), "true");
    assert_eq!(b.label(), "Inline blame");
    assert!(!b.hint().is_empty());
}

#[test]
fn diff_layout_is_a_general_choice_that_defaults_to_mirror() {
    let d = Setting::DiffLayout;
    assert_eq!(d.section(), Section::General);
    assert_eq!(
        (d.kind(), d.scope_kind()),
        (Kind::Choice(&["mirror", "stacked"]), ScopeKind::Global)
    );
    assert_eq!(d.default_text(), "mirror");
    assert_eq!(d.label(), "Diff layout");
    assert!(!d.hint().is_empty());
    let s = settings();
    s.write(&Scope::Global, d, &d.parse("stacked").unwrap())
        .unwrap();
    let g = GeneralSettings::load(&s).unwrap();
    assert_eq!(g.diff_layout, DiffLayout::Stacked);
}

#[test]
fn soft_wrap_is_a_general_choice_that_defaults_to_the_editor_width() {
    let w = Setting::SoftWrap;
    assert_eq!(w.section(), Section::General);
    assert_eq!(
        (w.kind(), w.scope_kind()),
        (Kind::Choice(&["editor_width", "none"]), ScopeKind::Global)
    );
    assert_eq!(w.default_text(), "editor_width");
    assert_eq!((w.name(), w.label()), ("editor.soft_wrap", "Soft wrap"));
    assert!(!w.hint().is_empty());
    assert!(SoftWrap::default().wraps() && !SoftWrap::None.wraps());
    let s = settings();
    s.write(&Scope::Global, w, &w.parse("none").unwrap())
        .unwrap();
    assert_eq!(GeneralSettings::load(&s).unwrap().soft_wrap, SoftWrap::None);
}

#[test]
fn the_overview_has_no_token_row() {
    let s = settings();
    s.set_secret(Setting::LinearToken, "lin_api_secret")
        .unwrap();
    let o = s.overview().unwrap();
    assert!(o.global.iter().all(|(k, _)| *k != Setting::LinearToken));
}

#[test]
fn only_secret_settings_are_secret_names() {
    assert!(is_secret_name("linear.token"));
    assert!(!is_secret_name("general.theme"));
    assert!(!is_secret_name("deploy.token"));
}

#[test]
fn a_theme_stored_as_one_keeps_its_stone_look_and_the_new_words_parse() {
    let s = settings();
    store::settings::set_text(s.store().conn(), "global", "general.theme", "\"one\"").unwrap();
    assert_eq!(GeneralSettings::load(&s).unwrap().theme, Theme::Stone);
    for word in ["graphite", "soft_black", "stone", "black"] {
        assert!(Setting::Theme.parse(word).is_ok(), "{word}");
    }
    for word in ["muted", "vivid"] {
        assert!(Setting::CodeColours.parse(word).is_ok(), "{word}");
    }
    assert!(Setting::CodeColours.parse("neon").is_err());
}

#[test]
fn a_theme_stored_as_grey_before_the_rename_loads_as_one() {
    let s = settings();
    store::settings::set_text(s.store().conn(), "global", "general.theme", "\"grey\"").unwrap();
    assert_eq!(GeneralSettings::load(&s).unwrap().theme, Theme::Stone);
    assert!(
        Setting::Theme.parse("grey").is_err(),
        "the old word is not offered"
    );
}

#[test]
fn file_icons_default_to_material_and_store_seti_grey() {
    let s = settings();
    assert_eq!(
        GeneralSettings::load(&s).unwrap().file_icons,
        FileIcons::Material
    );
    s.write(
        &Scope::Global,
        Setting::FileIcons,
        &p(Setting::FileIcons, "seti_grey"),
    )
    .unwrap();
    assert_eq!(
        GeneralSettings::load(&s).unwrap().file_icons,
        FileIcons::SetiGrey
    );
    assert!(Setting::FileIcons.parse("seti").is_err());
}

#[test]
fn diff_wrap_is_on_by_default_and_stores_off() {
    let s = settings();
    assert!(GeneralSettings::load(&s).unwrap().diff_wrap);
    s.write(
        &Scope::Global,
        Setting::DiffWrap,
        &p(Setting::DiffWrap, "false"),
    )
    .unwrap();
    assert!(!GeneralSettings::load(&s).unwrap().diff_wrap);
    assert_eq!(Setting::DiffWrap.name(), "diff.wrap");
    assert_eq!(Setting::DiffWrap.section(), Section::General);
    assert!(Setting::DiffWrap.parse("off").is_err());
    assert_eq!(Setting::DiffWrap.default_text(), "true");
}

#[test]
fn the_minimap_is_on_by_default_and_stores_off() {
    let s = settings();
    assert!(GeneralSettings::load(&s).unwrap().minimap);
    s.write(
        &Scope::Global,
        Setting::Minimap,
        &p(Setting::Minimap, "false"),
    )
    .unwrap();
    assert!(!GeneralSettings::load(&s).unwrap().minimap);
    assert_eq!(Setting::Minimap.name(), "general.minimap");
    assert!(Setting::Minimap.parse("off").is_err());
}

#[test]
fn motion_is_on_by_default_and_stores_off() {
    let s = settings();
    assert!(GeneralSettings::load(&s).unwrap().motion);
    s.write(
        &Scope::Global,
        Setting::Motion,
        &p(Setting::Motion, "false"),
    )
    .unwrap();
    assert!(!GeneralSettings::load(&s).unwrap().motion);
    assert_eq!(Setting::Motion.name(), "general.motion");
    assert_eq!(Setting::Motion.section(), Section::General);
    assert!(Setting::Motion.parse("off").is_err());
}

#[test]
fn glass_is_off_by_default_and_stores_on() {
    let s = settings();
    assert!(!GeneralSettings::load(&s).unwrap().glass);
    s.write(&Scope::Global, Setting::Glass, &p(Setting::Glass, "true"))
        .unwrap();
    assert!(GeneralSettings::load(&s).unwrap().glass);
    assert_eq!(Setting::Glass.name(), "general.glass");
    assert_eq!(Setting::Glass.section(), Section::General);
    assert!(Setting::Glass.parse("on").is_err());
}

#[test]
fn terminal_copy_is_on_by_default_and_stores_off() {
    let s = settings();
    assert!(GeneralSettings::load(&s).unwrap().terminal_copy);
    let off = p(Setting::TerminalCopy, "false");
    s.write(&Scope::Global, Setting::TerminalCopy, &off)
        .unwrap();
    assert!(!GeneralSettings::load(&s).unwrap().terminal_copy);
    assert_eq!(Setting::TerminalCopy.name(), "general.terminal_copy");
    assert_eq!(Setting::TerminalCopy.section(), Section::General);
}

#[test]
fn profile_lines_parse_and_round_trip() {
    use super::agents::{model, profile_name, profiles};
    let p = parse_profile(" work = /home/acme/.claude-work ").unwrap();
    assert_eq!(p.name, "work");
    assert_eq!(p.config_dir, Path::new("/home/acme/.claude-work"));
    assert_eq!(p.text(), "work = /home/acme/.claude-work");
    assert_eq!(parse_profile(&p.text()).unwrap(), p);
    let rel = parse_profile("rel = acme/dir").unwrap();
    assert_eq!(rel.config_dir, Path::new("acme/dir"));
    assert_eq!(parse_profile(&rel.text()).unwrap(), rel);
    let tilde = parse_profile("t = ~/.claude-work").unwrap();
    assert_eq!(tilde.config_dir, Path::new("~/.claude-work"));
    for bad in ["", " = /x", "plain", "empty = ", "a\u{7}b = /x"] {
        assert!(parse_profile(bad).is_err(), "{bad}");
    }
    assert!(parse_profile(&format!("{} = /x", "x".repeat(41))).is_err());
    assert_eq!(
        profiles("a = /x\n\n b = /y").unwrap(),
        json!(["a = /x", "b = /y"])
    );
    assert!(profiles("a = /x\nA = /y").unwrap_err().contains("twice"));
    assert!(profiles("a = /x\nb").unwrap_err().contains("folder"));
    assert!(model("alias-a").is_ok() && model("").is_ok());
    assert!(model("two words").is_err());
    assert_eq!(profile_name("").unwrap(), json!(""));
    assert_eq!(profile_name("work").unwrap(), json!("work"));
    assert!(profile_name("work = /x").is_err());
}

#[test]
fn an_emptied_knob_is_unset_and_a_missing_row_is_never_saved() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme").id;
    let fresh = AgentSettings::chosen(&s, repo).unwrap();
    assert!(!fresh.is_unset(Setting::AgentMode), "no row: never saved");
    let empty = Setting::AgentMode.parse("").unwrap();
    s.write(&Scope::Repo(repo), Setting::AgentMode, &empty)
        .unwrap();
    let field = Setting::AgentModel.parse("").unwrap();
    s.write(&Scope::Repo(repo), Setting::AgentModel, &field)
        .unwrap();
    let got = AgentSettings::chosen(&s, repo).unwrap();
    assert_eq!((got.mode.as_deref(), got.model.as_deref()), (None, None));
    assert!(got.is_unset(Setting::AgentMode), "the Settings pill");
    assert!(got.is_unset(Setting::AgentModel), "an emptied text field");
    assert!(!got.is_unset(Setting::AgentEffort), "never saved");
    AgentSettings::choose_mode(&s, repo, Some("plan")).unwrap();
    AgentSettings::choose_model(&s, repo, None).unwrap();
    let got = AgentSettings::chosen(&s, repo).unwrap();
    assert!(!got.is_unset(Setting::AgentMode), "a value again");
    assert!(
        !got.is_unset(Setting::AgentModel),
        "row removed: never saved"
    );
    assert_eq!(got.mode.as_deref(), Some("plan"));
}

#[test]
fn agent_choices_are_repo_settings_and_profiles_global() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme").id;
    assert_eq!(AgentSettings::chosen(&s, repo).unwrap(), Chosen::default());
    AgentSettings::choose_model(&s, repo, Some("alias-a")).unwrap();
    AgentSettings::choose_profile(&s, repo, Some("work")).unwrap();
    let got = AgentSettings::chosen(&s, repo).unwrap();
    assert_eq!(got.model.as_deref(), Some("alias-a"));
    assert_eq!(got.profile.as_deref(), Some("work"));
    AgentSettings::choose_mode(&s, repo, Some("plan")).unwrap();
    AgentSettings::choose_effort(&s, repo, Some("high")).unwrap();
    let got = AgentSettings::chosen(&s, repo).unwrap();
    assert_eq!(
        (got.mode.as_deref(), got.effort.as_deref()),
        (Some("plan"), Some("high"))
    );
    assert_eq!(Setting::AgentMode.scope_kind(), ScopeKind::Repo);
    assert_eq!(Setting::AgentEffort.scope_kind(), ScopeKind::Repo);
    assert!(Setting::AgentEffort.parse("two words").is_err());
    AgentSettings::choose_model(&s, repo, None).unwrap();
    AgentSettings::choose_mode(&s, repo, None).unwrap();
    AgentSettings::choose_effort(&s, repo, None).unwrap();
    AgentSettings::choose_profile(&s, repo, None).unwrap();
    assert_eq!(AgentSettings::chosen(&s, repo).unwrap(), Chosen::default());
    assert!(AgentSettings::choose_model(&s, repo, Some("a b")).is_err());
    assert!(AgentSettings::profiles(&s).unwrap().is_empty());
    let lines = vec![
        parse_profile("work = /home/acme/.claude-work").unwrap(),
        parse_profile("me = ~/.claude-me").unwrap(),
    ];
    AgentSettings::set_profiles(&s, &lines).unwrap();
    assert_eq!(AgentSettings::profiles(&s).unwrap(), lines);
    let twice = vec![lines[0].clone(), lines[0].clone()];
    assert!(AgentSettings::set_profiles(&s, &twice).is_err());
    assert!(Setting::AgentProfiles.parse("x = rel").is_ok());
    assert!(Setting::AgentProfiles.parse("x = rel\nX = /y").is_err());
}

#[test]
fn the_log_level_is_a_general_choice_defaulting_to_info() {
    let s = settings();
    assert_eq!(GeneralSettings::log_level(&s).unwrap(), LogLevel::Info);
    assert_eq!(Setting::LogLevel.section(), Section::General);
    assert!(Setting::LogLevel.parse("trace").is_err());
    s.write(
        &Scope::Global,
        Setting::LogLevel,
        &p(Setting::LogLevel, "debug"),
    )
    .unwrap();
    assert_eq!(GeneralSettings::log_level(&s).unwrap(), LogLevel::Debug);
    let words: Vec<&str> = [
        LogLevel::Error,
        LogLevel::Warn,
        LogLevel::Info,
        LogLevel::Debug,
    ]
    .map(LogLevel::as_str)
    .to_vec();
    assert_eq!(words, ["error", "warn", "info", "debug"]);
}

#[test]
fn the_audit_section_holds_retention_and_hook_scripts() {
    let s = settings();
    assert_eq!(AuditSettings::load(&s).unwrap(), AuditSettings::default());
    assert!(Setting::AuditRetentionDays.parse("3651").is_err());
    assert!(Setting::AuditRetentionDays.parse("x").is_err());
    s.write(
        &Scope::Global,
        Setting::AuditRetentionDays,
        &p(Setting::AuditRetentionDays, "30"),
    )
    .unwrap();
    let a = AuditSettings::load(&s).unwrap();
    assert_eq!(a.retention_days, 30);
    let setting = Setting::AuditRetentionDays;
    assert_eq!(setting.section(), Section::Audit);
    assert_eq!(setting.scope_kind(), ScopeKind::Global);
}

#[test]
fn the_proxy_rules_and_upstream_load_with_the_project_first() {
    use crate::redact::{Match, Rule, builtin_rules};
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let own = Scope::Repo(repo.id);
    let fresh = SessionAudit::load(&s, &own).unwrap();
    assert!(fresh.proxy);
    assert_eq!(fresh.upstream, DEFAULT_UPSTREAM);
    assert_eq!(fresh.rules, builtin_rules());
    let mut mine = Rule::new("mine", Match::Secret("acme-token".into()));
    pin_to_project(&mut mine, repo.id);
    let mut rules = builtin_rules();
    rules.insert(0, mine);
    let text = serde_json::to_string(&rules).unwrap();
    let rows = p(Setting::AuditRules, &text);
    assert!(
        s.write_unlocked(&own, Setting::AuditRules, &rows).is_err(),
        "global only"
    );
    s.write_unlocked(&Scope::Global, Setting::AuditRules, &rows)
        .unwrap();
    s.write(&own, Setting::AuditProxy, &p(Setting::AuditProxy, "false"))
        .unwrap();
    s.write(
        &Scope::Global,
        Setting::ApiUpstream,
        &p(Setting::ApiUpstream, "https://api.example.com/"),
    )
    .unwrap();
    let got = SessionAudit::load(&s, &own).unwrap();
    assert!(!got.proxy);
    assert_eq!(got.upstream, "https://api.example.com");
    let mut unpinned = rules.clone();
    unpinned[0].project = None;
    assert_eq!(got.rules, unpinned, "the session's own rule, then the rest");
    let global = SessionAudit::load(&s, &Scope::Global).unwrap();
    assert!(global.proxy);
    assert_eq!(global.rules, builtin_rules());
    assert_eq!(Setting::AuditRules.scope_kind(), ScopeKind::Global);
    assert_eq!(Setting::AuditProxy.scope_kind(), ScopeKind::Both);
    assert_eq!(Setting::ApiUpstream.scope_kind(), ScopeKind::Global);
    for setting in [
        Setting::AuditRules,
        Setting::AuditProxy,
        Setting::ApiUpstream,
    ] {
        assert_eq!(setting.section(), Section::Audit);
    }
}

#[test]
fn rules_are_one_global_list_and_an_old_project_list_is_folded_in() {
    use crate::redact::{Match, Rule, builtin_rules};
    let s = settings();
    let acme = with_repo(&s, "/src/acme");
    let shared = Rule::new("mask-1", Match::Pattern("shared-[0-9]{4}".into()));
    let mut global = builtin_rules();
    global.insert(0, shared.clone());
    let mut fork = global.clone();
    fork.insert(
        0,
        Rule::new("mask-2", Match::Pattern("acme-[0-9]{4}".into())),
    );
    fork.iter_mut().find(|r| r.id == "vault").unwrap().enabled = false;
    let taken = Rule::new("mask-2", Match::Pattern("taken-[0-9]{4}".into()));
    global.insert(0, taken.clone());
    let text = serde_json::to_string(&global).unwrap();
    s.write_unlocked(
        &Scope::Global,
        Setting::AuditRules,
        &p(Setting::AuditRules, &text),
    )
    .unwrap();
    let own = Scope::Repo(acme.id);
    store::settings::set_text(
        s.store().conn(),
        &own.text(),
        Setting::AuditRules.name(),
        &serde_json::to_string(&serde_json::to_string(&fork).unwrap()).unwrap(),
    )
    .unwrap();
    let all = stored_rules(&s).unwrap();
    assert_eq!(
        s.get_own(&own, &audit::RULES).unwrap(),
        None,
        "the row is gone"
    );
    assert_eq!(all[0].id, "mask-2-2", "a free id");
    assert_eq!(
        all[0].project.as_deref(),
        Some(project_key(acme.id).as_str())
    );
    assert_eq!(
        all[1..3],
        [taken, shared],
        "the copy of a global rule is dropped"
    );
    assert!(all.iter().find(|r| r.id == "vault").unwrap().enabled);
    let later = Rule::new("mask-3", Match::Pattern("later-[0-9]{4}".into()));
    let mut next = all;
    next.insert(0, later.clone());
    let text = serde_json::to_string(&next).unwrap();
    s.write_unlocked(
        &Scope::Global,
        Setting::AuditRules,
        &p(Setting::AuditRules, &text),
    )
    .unwrap();
    let session = SessionAudit::load(&s, &own).unwrap().rules;
    assert_eq!(session[0].id, "mask-2-2", "its own rule first");
    assert!(session.contains(&later), "a later global rule reaches it");
    let elsewhere = SessionAudit::load(&s, &Scope::Global).unwrap().rules;
    assert!(elsewhere.iter().all(|r| r.id != "mask-2-2"));
    assert_eq!(rules_for(&next, &Scope::Global).len(), next.len() - 1);
}

#[test]
fn a_session_start_first_after_an_upgrade_folds_a_readable_project_list() {
    use crate::redact::{Match, Rule, builtin_rules};
    let s = settings();
    let acme = with_repo(&s, "/src/acme");
    let shared = Rule::new("mask-1", Match::Pattern("shared-[0-9]{4}".into()));
    let mut global = builtin_rules();
    global.insert(0, shared.clone());
    let text = serde_json::to_string(&global).unwrap();
    s.write_unlocked(
        &Scope::Global,
        Setting::AuditRules,
        &p(Setting::AuditRules, &text),
    )
    .unwrap();
    let mut fork = global.clone();
    let mine = Rule::new("mask-2", Match::Pattern("acme-[0-9]{4}".into()));
    fork.insert(0, mine.clone());
    let own = Scope::Repo(acme.id);
    store::settings::set_text(
        s.store().conn(),
        &own.text(),
        Setting::AuditRules.name(),
        &serde_json::to_string(&serde_json::to_string(&fork).unwrap()).unwrap(),
    )
    .unwrap();
    let rules = SessionAudit::load(&s, &own).unwrap().rules;
    assert_eq!(
        rules[0].matcher, mine.matcher,
        "the project's own rule first"
    );
    assert_eq!(rules[1], shared, "then the global ones");
    assert_eq!(rules.len(), global.len() + 1);
    assert_eq!(s.get_own(&own, &audit::RULES).unwrap(), None, "folded");
}

#[test]
fn an_unreadable_old_project_list_refuses_only_that_project() {
    let s = settings();
    let acme = with_repo(&s, "/src/acme");
    let own = Scope::Repo(acme.id);
    store::settings::set_text(
        s.store().conn(),
        &own.text(),
        Setting::AuditRules.name(),
        &serde_json::to_string("not a list").unwrap(),
    )
    .unwrap();
    let err = SessionAudit::load(&s, &own).unwrap_err().to_string();
    assert!(err.contains("audit.rules"), "{err}");
    assert!(SessionAudit::load(&s, &Scope::Global).is_ok());
}

#[test]
fn a_rule_list_is_checked_whole_before_it_is_stored() {
    use crate::redact::{Match, Rule, builtin_rules};
    let t = Setting::AuditRules;
    assert!(t.parse("[").is_err());
    assert!(t.parse("{}").is_err());
    let without: Vec<Rule> = builtin_rules().into_iter().skip(1).collect();
    let err = t
        .parse(&serde_json::to_string(&without).unwrap())
        .unwrap_err();
    assert!(err.contains("vault"), "{err}");
    let mut bad = builtin_rules();
    bad.push(Rule::new("p", Match::Pattern("(".into())));
    assert!(t.parse(&serde_json::to_string(&bad).unwrap()).is_err());
    let text = Setting::AuditRules.default_text();
    assert_eq!(parse_rules(&text), Ok(builtin_rules()));
    assert!(parse_rules("not json").is_err());
    let partial = serde_json::to_string(&[Rule::new("x", Match::Secret("y".into()))]).unwrap();
    assert_eq!(
        parse_rules(&partial).unwrap().len(),
        builtin_rules().len() + 1
    );
    let literal = serde_json::to_string(&[Rule::new("x", Match::Literal("y".into()))]).unwrap();
    assert!(parse_rules(&literal).is_err());
    let mut lit = builtin_rules();
    lit.push(Rule::new("x", Match::Literal("acme-token-1".into())));
    assert!(t.parse(&serde_json::to_string(&lit).unwrap()).is_err());
}

#[test]
fn the_upstream_is_an_http_url_without_credentials() {
    let u = Setting::ApiUpstream;
    assert_eq!(u.parse("").unwrap().text(), "");
    assert_eq!(
        u.parse("https://gw.example.com/anthropic/").unwrap().text(),
        "https://gw.example.com/anthropic"
    );
    assert!(u.parse("http://127.0.0.1:8080").is_ok());
    for bad in [
        "ftp://example.com",
        "https://",
        "https://user:pw@example.com",
        "http://gw.example.com",
        "https://example.com/?key=1",
        "https://exa mple.com",
    ] {
        assert!(u.parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_inherited_base_url_fills_an_unset_upstream_once() {
    let s = settings();
    assert!(!SessionAudit::prefill_upstream(&s, None).unwrap());
    assert!(!SessionAudit::prefill_upstream(&s, Some("not a url")).unwrap());
    assert!(SessionAudit::prefill_upstream(&s, Some("https://gw.example.com")).unwrap());
    assert!(!SessionAudit::prefill_upstream(&s, Some("https://other.example.com")).unwrap());
    let got = SessionAudit::load(&s, &Scope::Global).unwrap();
    assert_eq!(got.upstream, "https://gw.example.com");
}

#[test]
fn an_unset_or_blank_upstream_is_the_public_api_and_the_env_still_wins() {
    let s = settings();
    let u = Setting::ApiUpstream;
    assert_eq!(u.default_text(), "https://api.anthropic.com");
    assert_eq!(u.parse(DEFAULT_UPSTREAM).unwrap().text(), DEFAULT_UPSTREAM);
    let load = || SessionAudit::load(&s, &Scope::Global).unwrap().upstream;
    assert_eq!(load(), DEFAULT_UPSTREAM);
    assert!(SessionAudit::prefill_upstream(&s, Some("https://gw.example.com")).unwrap());
    assert_eq!(load(), "https://gw.example.com");
    s.write(&Scope::Global, u, &p(u, "")).unwrap();
    assert_eq!(load(), DEFAULT_UPSTREAM);
}

#[test]
fn a_projects_audit_values_are_found_by_its_root() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    s.write(
        &Scope::Repo(repo.id),
        Setting::AuditProxy,
        &p(Setting::AuditProxy, "false"),
    )
    .unwrap();
    let (id, a) = SessionAudit::for_project(&s, Path::new("/src/acme")).unwrap();
    assert_eq!(id, Some(repo.id));
    assert!(!a.proxy);
    let (none, g) = SessionAudit::for_project(&s, Path::new("/src/other")).unwrap();
    assert!(none.is_none() && g.proxy);
}

#[test]
fn a_stored_rule_list_that_no_longer_reads_refuses_the_session() {
    let s = settings();
    store::settings::set_text(
        s.store().conn(),
        &Scope::Global.text(),
        Setting::AuditRules.name(),
        &serde_json::to_string("not a list").unwrap(),
    )
    .unwrap();
    let err = SessionAudit::load(&s, &Scope::Global)
        .unwrap_err()
        .to_string();
    assert!(err.contains("audit.rules"), "{err}");
}

#[test]
fn loopback_hosts_are_named_with_or_without_a_port() {
    for h in ["127.0.0.1", "127.0.0.1:8080", "localhost:1", "[::1]:9"] {
        assert!(loopback(h), "{h}");
    }
    for h in ["example.com", "10.0.0.1:80", "[2001:db8::1]"] {
        assert!(!loopback(h), "{h}");
    }
}

#[test]
fn sensitive_files_default_to_the_built_in_globs_and_refuse_a_bad_one() {
    let s = settings();
    let a = SessionAudit::load(&s, &Scope::Global).unwrap();
    assert_eq!(a.sensitive_files, crate::redact::SENSITIVE_FILES);
    assert!(
        Setting::AuditSensitiveFiles
            .parse("*.conf\n\n.env*")
            .is_ok()
    );
    assert!(Setting::AuditSensitiveFiles.parse("[").is_err());
}

#[test]
fn with_store_reads_the_same_file() {
    let s = Settings::new(Store::open_in_memory().unwrap());
    s.set(&Scope::Global, &BINARY, &"/usr/bin/git".to_owned())
        .unwrap();
    let got = s.with_store(|st| {
        crate::store::settings::get_text(st.conn(), "global", "git.binary").unwrap()
    });
    assert_eq!(got.as_deref(), Some("\"/usr/bin/git\""));
}

#[test]
fn a_value_of_the_wrong_json_type_names_the_type_it_needs() {
    let s = Settings::new(Store::open_in_memory().unwrap());
    let wrong: Key<bool> = Key::new(Setting::BranchPattern, || false);
    let err = s.set(&Scope::Global, &wrong, &true).unwrap_err();
    assert!(err.to_string().contains("expected a string"), "{err}");
}

#[test]
fn a_stored_secret_allow_refuses_sessions_but_reads_marked_for_the_page() {
    use crate::redact::{Action, Match, Rule, builtin_rules};
    let s = settings();
    let marked = stored_rules_marked(&s).unwrap();
    assert_eq!(marked, (builtin_rules(), Vec::new()), "a clean list");
    let mut bad = Rule::new("db-allow", Match::Secret("ACME_DB".into()));
    bad.action = Action::Allow;
    let mut list = builtin_rules();
    list.insert(0, bad.clone());
    let store_text = |text: &str| {
        store::settings::set_text(
            s.store().conn(),
            &Scope::Global.text(),
            Setting::AuditRules.name(),
            &serde_json::to_string(text).unwrap(),
        )
        .unwrap();
    };
    store_text(&serde_json::to_string(&list).unwrap());
    assert!(stored_rules(&s).is_err());
    assert!(
        SessionAudit::load(&s, &Scope::Global).is_err(),
        "fail closed"
    );
    let (rules, faults) = stored_rules_marked(&s).unwrap();
    assert_eq!(rules[0], bad, "the list is shown");
    assert_eq!(faults.len(), 1);
    assert_eq!((faults[0].0, faults[0].1.id.as_str()), (0, "db-allow"));
    store_text("not a list");
    assert!(
        stored_rules_marked(&s).is_err(),
        "unreadable stays an error"
    );
}

#[test]
fn own_and_default_are_ordinary_names_now() {
    for name in ["own", "Default"] {
        let p = parse_profile(&format!("{name} = /home/acme/.claude-x")).unwrap();
        assert_eq!(p.name, name);
    }
}

#[test]
fn a_refused_list_is_written_only_as_it_loses_faults() {
    use crate::redact::{Action, Match, Rule, builtin_rules};
    let s = settings();
    let allow = |id: &str| {
        let mut r = Rule::new(id, Match::Secret(id.to_uppercase()));
        r.action = Action::Allow;
        r
    };
    let mut two = builtin_rules();
    two.insert(0, allow("a"));
    two.insert(1, allow("b"));
    let text = serde_json::to_string(&serde_json::to_string(&two).unwrap()).unwrap();
    store::settings::set_text(
        s.store().conn(),
        &Scope::Global.text(),
        Setting::AuditRules.name(),
        &text,
    )
    .unwrap();
    let watch = s.watch_setting(Setting::AuditRules);
    let err = write_shrinking(&s, &two).unwrap_err().to_string();
    assert!(err.contains("marked rule first"), "{err}");
    write_shrinking(&s, &two[1..]).unwrap();
    assert!(watch.has_changed().unwrap(), "the watchers hear it");
    assert!(stored_rules(&s).is_err(), "sessions stay refused");
    assert_eq!(stored_rules_marked(&s).unwrap().0, two[1..]);
    write_shrinking(&s, &two[2..]).unwrap();
    assert_eq!(stored_rules(&s).unwrap(), builtin_rules(), "valid again");
}

#[test]
fn each_profile_keeps_its_own_projects_and_groups() {
    let s = settings();
    let (a, b) = (with_repo(&s, "/src/a"), with_repo(&s, "/src/b"));
    assert_eq!(
        RepositorySettings::shelf(&s, "Personal").unwrap(),
        Shelf::default(),
        "a profile starts empty"
    );
    RepositorySettings::shelve(&s, "Personal", a.id).unwrap();
    RepositorySettings::shelve(&s, "Personal", a.id).unwrap();
    RepositorySettings::shelve(&s, "Work", a.id).unwrap();
    RepositorySettings::shelve(&s, "Work", b.id).unwrap();
    assert!(RepositorySettings::shelve(&s, "Work", RepoId::new()).is_err());
    RepositorySettings::edit_shelf(&s, "Personal", |sh| sh.set_group(a.id, " Home ")).unwrap();
    RepositorySettings::edit_shelf(&s, "Work", |sh| {
        sh.set_group(a.id, "Platform")?;
        sh.set_colour("Platform", Some("teal"))
    })
    .unwrap();
    let personal = RepositorySettings::shelf(&s, "Personal").unwrap();
    let work = RepositorySettings::shelf(&s, "Work").unwrap();
    assert_eq!(personal.members.len(), 1);
    assert_eq!(personal.members[&a.id], "Home");
    assert_eq!(
        work.members[&a.id], "Platform",
        "one project, a group per profile"
    );
    assert_eq!(work.members[&b.id], "");
    assert_eq!(work.groups["Platform"].colour.as_deref(), Some("teal"));
    assert!(!personal.groups.contains_key("Platform"));
    assert!(
        RepositorySettings::edit_shelf(&s, "Personal", |sh| sh.set_group(b.id, "X")).is_err(),
        "a project outside the profile"
    );
    assert!(
        RepositorySettings::edit_shelf(&s, "Work", |sh| sh.set_colour("Platform", Some("NO")))
            .is_err()
    );
    assert_eq!(
        RepositorySettings::shelf(&s, "Work").unwrap(),
        work,
        "a refused edit writes nothing"
    );
    RepositorySettings::unshelve(&s, "Personal", a.id).unwrap();
    assert_eq!(
        RepositorySettings::shelf(&s, "Personal").unwrap(),
        Shelf::default(),
        "its last project takes the group's colours with it"
    );
}

#[test]
fn a_shelf_renames_deletes_and_folds_its_own_groups() {
    let (a, b) = (RepoId::new(), RepoId::new());
    let mut sh = Shelf::default();
    sh.members.insert(a, "Ops".into());
    sh.members.insert(b, "Ops".into());
    sh.set_glyph("Ops", Some("owl")).unwrap();
    assert!(sh.set_glyph("Ops", Some("nope")).is_err());
    sh.set_collapsed(&["Ops".into()], true);
    sh.rename_group("Ops", " Infra ").unwrap();
    assert!(sh.rename_group("Infra", " ").is_err());
    assert_eq!(
        (sh.members[&a].as_str(), sh.members[&b].as_str()),
        ("Infra", "Infra")
    );
    assert!(sh.groups["Infra"].collapsed && sh.groups["Infra"].glyph.is_some());
    assert!(!sh.groups.contains_key("Ops"));
    sh.set_group(a, "").unwrap();
    assert_eq!(sh.members[&a], "");
    sh.delete_group("Infra");
    assert!(sh.members.values().all(String::is_empty) && sh.groups.is_empty());
}

#[test]
fn a_profile_can_name_the_git_identity_its_commits_carry() {
    let p = parse_profile("own = /cfg | Ann Lee <ann@users.noreply.github.com>").unwrap();
    let git = p.git.clone().unwrap();
    assert_eq!(
        (git.name.as_str(), git.email.as_str()),
        ("Ann Lee", "ann@users.noreply.github.com")
    );
    assert_eq!(p.config_dir, std::path::Path::new("/cfg"));
    assert_eq!(
        p.text(),
        "own = /cfg | Ann Lee <ann@users.noreply.github.com>"
    );
    assert_eq!(parse_profile(&p.text()).unwrap(), p);
    assert_eq!(parse_profile("plain = /cfg").unwrap().git, None);
    assert_eq!(
        git.env(),
        [
            ("GIT_AUTHOR_NAME", "Ann Lee"),
            ("GIT_AUTHOR_EMAIL", "ann@users.noreply.github.com"),
            ("GIT_COMMITTER_NAME", "Ann Lee"),
            ("GIT_COMMITTER_EMAIL", "ann@users.noreply.github.com"),
        ]
    );
    for bad in [
        "own = /cfg | Ann Lee",
        "own = /cfg | <ann@x.io>",
        "own = /cfg | Ann <not-an-email>",
        "own = /cfg | Ann <a b@x.io>",
        "own = /cfg | Ann <@x.io>",
        "own = | Ann <ann@x.io>",
    ] {
        assert!(parse_profile(bad).is_err(), "{bad}");
    }
}

#[test]
fn notifications_read_sounds_and_banners_globally_and_events_per_project() {
    let s = settings();
    let repo = with_repo(&s, "/src/acme");
    let n = NotifySettings::load(&s, Some(repo.id)).unwrap();
    assert_eq!(
        n,
        NotifySettings {
            sounds: true,
            banners: false,
            agent_done: true,
            needs_input: true,
            ci_failed: true,
        },
        "sounds on, banners asked for, every event on"
    );
    let set = |scope: &Scope, setting: Setting, v: &str| {
        s.write(scope, setting, &p(setting, v)).unwrap();
    };
    set(&Scope::Global, Setting::Banners, "true");
    set(&Scope::Global, Setting::NotifyAgentDone, "false");
    set(&Scope::Repo(repo.id), Setting::NotifyAgentDone, "true");
    set(&Scope::Repo(repo.id), Setting::NotifyNeedsInput, "false");
    let here = NotifySettings::load(&s, Some(repo.id)).unwrap();
    assert!(here.banners && here.agent_done && !here.needs_input);
    let global = NotifySettings::load(&s, None).unwrap();
    assert!(
        !global.agent_done && global.needs_input,
        "the project's own values stay its own"
    );
    assert!(
        s.write(
            &Scope::Repo(repo.id),
            Setting::Sounds,
            &p(Setting::Sounds, "false")
        )
        .is_err()
    );
}

#[test]
fn the_rule_list_is_written_only_through_the_locked_editors() {
    let s = Settings::new(Store::open_in_memory().unwrap());
    let rows = p(Setting::AuditRules, &Setting::AuditRules.default_text());
    let err = s
        .write(&Scope::Global, Setting::AuditRules, &rows)
        .unwrap_err();
    assert!(err.to_string().contains("edit_rules"), "{err}");
    edit_rules(&s, |rules| Ok((rules, ()))).unwrap();
}
