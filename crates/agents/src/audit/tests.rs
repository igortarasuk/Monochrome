use super::*;

#[test]
fn every_kind_reads_back_from_its_column_text() {
    for k in Kind::ALL {
        assert_eq!(Kind::parse(k.as_str()), Some(k));
        let json = serde_json::to_value(k).unwrap();
        assert_eq!(json, serde_json::json!(k.as_str()));
    }
    assert_eq!(Kind::parse("nope"), None);
    assert_eq!(Kind::default(), Kind::Command);
}

#[test]
fn a_new_entry_is_stamped_now_and_bare() {
    let before = OffsetDateTime::now_utc();
    let e = Entry::new(Kind::Text, "agent", "text", "allowed");
    assert!(e.at >= before);
    assert_eq!(
        (e.kind, e.actor.as_str(), e.subject.as_str()),
        (Kind::Text, "agent", "text")
    );
    assert!(e.session.is_none() && e.payload.is_none() && e.parent.is_none());
}

#[test]
fn filters_refuse_unknown_fields() {
    let ok: Filters =
        serde_json::from_value(serde_json::json!({"kind": "text", "limit": 3})).unwrap();
    assert_eq!(ok.limit, Some(3));
    assert!(serde_json::from_value::<Filters>(serde_json::json!({"nope": 1})).is_err());
}

#[test]
fn every_source_reads_back_and_a_new_entry_starts_unknown() {
    for s in Source::ALL {
        assert_eq!(Source::parse(s.as_str()), Some(s));
        assert_eq!(
            serde_json::to_value(s).unwrap(),
            serde_json::json!(s.as_str())
        );
    }
    let e = Entry::new(Kind::Text, "agent", "text", "allowed");
    assert_eq!(e.source, Source::Unknown);
    assert_eq!(e.with_source(Source::Shim).source, Source::Shim);
    let f: Filters =
        serde_json::from_value(serde_json::json!({"actor": "agent", "after": 3})).unwrap();
    assert_eq!((f.actor.as_deref(), f.after), (Some("agent"), Some(3)));
}

#[test]
fn an_engineer_action_on_the_trail_is_an_audit_row_by_the_engineer() {
    use mono_core::audit::Trail;
    let dir = tempfile::tempdir().unwrap();
    let store = AuditStore::open(&dir.path().join("audit.db"), None).unwrap();
    store
        .engineer("share record a:1 to team:acme", "shared")
        .unwrap();
    store.flush().unwrap();
    let rows = store.search("share", &Filters::default()).unwrap();
    assert_eq!(rows.len(), 1);
    let h = &rows[0];
    assert_eq!(
        (
            h.kind.as_str(),
            h.actor.as_str(),
            h.subject.as_str(),
            h.outcome.as_str()
        ),
        (
            "audit",
            "engineer",
            "share record a:1 to team:acme",
            "shared"
        )
    );
}
