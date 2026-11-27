CREATE TABLE repo (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    default_branch TEXT NOT NULL,
    allow_direct_commits INTEGER NOT NULL DEFAULT 0,
    colour TEXT,
    glyph TEXT,
    logo_path TEXT,
    background_path TEXT,
    pinned INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    muted_until TEXT
);

CREATE TABLE task (
    id TEXT PRIMARY KEY,
    parent TEXT REFERENCES task(id) ON DELETE SET NULL,
    source TEXT NOT NULL,
    title TEXT NOT NULL,
    purpose TEXT NOT NULL DEFAULT '',
    stage TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '[]',
    blocked_by TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL
);

CREATE TABLE workstream (
    id TEXT PRIMARY KEY,
    task TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    branch TEXT NOT NULL,
    merge_request TEXT,
    stage TEXT NOT NULL,
    UNIQUE (repo, branch)
);

CREATE TABLE session (
    id TEXT PRIMARY KEY,
    workstream TEXT REFERENCES workstream(id) ON DELETE SET NULL,
    harness TEXT NOT NULL,
    model TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    transcript_path TEXT NOT NULL,
    cost REAL,
    base_branch TEXT,
    repo TEXT REFERENCES repo(id) ON DELETE SET NULL,
    title TEXT,
    profile TEXT,
    worktree TEXT,
    worktree_branch TEXT,
    worktree_removed_at TEXT,
    synced_tip TEXT,
    synced_head TEXT,
    synced_at TEXT,
    interrupted INTEGER NOT NULL DEFAULT 0,
    mono TEXT REFERENCES mono(id) ON DELETE SET NULL,
    parent TEXT REFERENCES session(id) ON DELETE SET NULL,
    profile_dir TEXT
);

CREATE TABLE infra_node (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    location TEXT NOT NULL DEFAULT '',
    access TEXT NOT NULL DEFAULT '',
    check_cmd TEXT,
    links TEXT NOT NULL DEFAULT '[]',
    provenance TEXT NOT NULL,
    field_origin TEXT NOT NULL DEFAULT '{}',
    repo TEXT REFERENCES repo(id) ON DELETE CASCADE,
    logs TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    UNIQUE (kind, name)
);

CREATE TABLE secret (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    scope TEXT NOT NULL DEFAULT '[]',
    approval TEXT NOT NULL,
    created_at TEXT NOT NULL,
    delivery TEXT NOT NULL DEFAULT 'broker',
    note TEXT NOT NULL DEFAULT '',
    allow_shell INTEGER NOT NULL DEFAULT 0,
    profile TEXT
);

CREATE TABLE secret_audit (
    id INTEGER PRIMARY KEY,
    secret TEXT NOT NULL REFERENCES secret(id) ON DELETE CASCADE,
    session TEXT,
    action TEXT NOT NULL,
    argv TEXT,
    at TEXT NOT NULL,
    exit_code INTEGER,
    reason TEXT
);

CREATE TABLE setting (
    scope TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE secret_value (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE vault_audit (
    id INTEGER PRIMARY KEY,
    name TEXT,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    outcome TEXT NOT NULL,
    at TEXT NOT NULL
);

CREATE TABLE planning_plans (
    issue_id TEXT PRIMARY KEY,
    identifier TEXT NOT NULL,
    planned_hours REAL NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE planning_time_entries (
    id TEXT PRIMARY KEY,
    issue_id TEXT NOT NULL,
    identifier TEXT NOT NULL,
    day TEXT NOT NULL,
    hours REAL NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE TABLE review_comment (
    id INTEGER PRIMARY KEY,
    session TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    side TEXT NOT NULL CHECK (side IN ('old', 'new')),
    line INTEGER NOT NULL,
    part TEXT NOT NULL CHECK (part IN ('range', 'staged', 'unstaged')),
    hunk TEXT NOT NULL,
    anchor TEXT NOT NULL,
    anchor_before TEXT,
    anchor_after TEXT,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL,
    edited_at TEXT,
    sent_at TEXT,
    outdated INTEGER NOT NULL DEFAULT 0 CHECK (outdated IN (0, 1))
);

CREATE TABLE memory_actor (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL DEFAULT 0 CHECK (clock >= 0)
);

INSERT INTO memory_actor (id, actor) VALUES (1, lower(hex(randomblob(16))));

CREATE TABLE memory (
    seq INTEGER PRIMARY KEY,
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL CHECK (clock >= 0),
    parent_actor TEXT,
    parent_clock INTEGER,
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    session TEXT,
    task TEXT REFERENCES task(id) ON DELETE SET NULL,
    kind TEXT NOT NULL CHECK (kind IN ('decision', 'gotcha', 'convention', 'note')),
    source TEXT NOT NULL CHECK (source IN ('reducer', 'agent', 'engineer')),
    text TEXT NOT NULL,
    created_at TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    uses INTEGER NOT NULL DEFAULT 0 CHECK (uses >= 0),
    stale INTEGER NOT NULL DEFAULT 0 CHECK (stale IN (0, 1)),
    tenant TEXT,
    profile TEXT,
    origin TEXT,
    UNIQUE (actor, clock),
    CHECK ((parent_actor IS NULL) = (parent_clock IS NULL))
);

CREATE TABLE memory_link (
    memory INTEGER NOT NULL REFERENCES memory(seq) ON DELETE CASCADE,
    path TEXT NOT NULL,
    blob TEXT,
    PRIMARY KEY (memory, path)
);

CREATE TABLE memory_evidence (
    memory INTEGER NOT NULL REFERENCES memory(seq) ON DELETE CASCADE,
    ord INTEGER NOT NULL,
    event TEXT NOT NULL,
    excerpt TEXT NOT NULL DEFAULT '',
    actor TEXT,
    clock INTEGER,
    PRIMARY KEY (memory, ord)
);

CREATE TABLE memory_cochange (
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    session TEXT NOT NULL,
    a TEXT NOT NULL,
    b TEXT NOT NULL,
    turns INTEGER NOT NULL CHECK (turns > 0),
    PRIMARY KEY (repo, session, a, b),
    CHECK (a < b)
);

CREATE VIRTUAL TABLE memory_fts USING fts5(
    text, content = 'memory', content_rowid = 'seq', tokenize = 'trigram'
);

CREATE TABLE skill_review (
    skill TEXT PRIMARY KEY REFERENCES skill(id) ON DELETE CASCADE,
    workstreams TEXT NOT NULL DEFAULT '[]',
    proposal TEXT,
    proposed INTEGER NOT NULL DEFAULT 0 CHECK (proposed IN (0, 1)),
    reviewed_at TEXT,
    regenerated_at TEXT
);

CREATE TABLE mono (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    soul TEXT NOT NULL DEFAULT '',
    profile TEXT,
    model TEXT,
    effort TEXT,
    memory_dir TEXT,
    created_at TEXT NOT NULL,
    archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1))
);

CREATE TABLE mono_project (
    mono TEXT NOT NULL REFERENCES mono(id) ON DELETE CASCADE,
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    ord INTEGER NOT NULL,
    PRIMARY KEY (mono, repo)
);

CREATE TABLE note (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 40),
    source TEXT NOT NULL CHECK (source IN ('engineer', 'session', 'agent')),
    session TEXT,
    event TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    tenant TEXT,
    profile TEXT,
    origin TEXT
);

CREATE VIRTUAL TABLE note_fts USING fts5(
    title, body, content = 'note', content_rowid = 'id', tokenize = 'trigram'
);

CREATE TABLE infra_tool (
    id TEXT PRIMARY KEY,
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    kind TEXT NOT NULL CHECK (kind IN ('mcp_stdio', 'mcp_http', 'http_api')),
    target TEXT NOT NULL,
    args TEXT NOT NULL DEFAULT '[]',
    secrets TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    rpc_reads TEXT,
    UNIQUE (repo, name)
);

CREATE TABLE mono_schedule (
    id INTEGER PRIMARY KEY,
    mono TEXT NOT NULL REFERENCES mono(id) ON DELETE CASCADE,
    prompt TEXT NOT NULL,
    every_minutes INTEGER CHECK (every_minutes IS NULL OR every_minutes > 0),
    daily_at TEXT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_run TEXT,
    CHECK ((every_minutes IS NULL) <> (daily_at IS NULL))
);

CREATE TABLE mono_run (
    id INTEGER PRIMARY KEY,
    mono TEXT NOT NULL REFERENCES mono(id) ON DELETE CASCADE,
    repo TEXT REFERENCES repo(id) ON DELETE SET NULL,
    prompt TEXT NOT NULL,
    parent TEXT REFERENCES session(id) ON DELETE SET NULL,
    schedule INTEGER REFERENCES mono_schedule(id) ON DELETE SET NULL,
    session TEXT REFERENCES session(id) ON DELETE SET NULL,
    requested_at TEXT NOT NULL,
    error TEXT,
    failed_at TEXT
);

CREATE TABLE memory_gc (
    id INTEGER PRIMARY KEY,
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    session TEXT NOT NULL,
    at TEXT NOT NULL,
    added TEXT NOT NULL,
    removed TEXT NOT NULL,
    profile TEXT
);

CREATE TABLE repo_mode (
    repo TEXT PRIMARY KEY REFERENCES repo(id) ON DELETE CASCADE,
    mr INTEGER NOT NULL
);

CREATE TABLE event (
    seq INTEGER PRIMARY KEY,
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL CHECK (clock >= 0),
    parent_actor TEXT,
    parent_clock INTEGER,
    session TEXT NOT NULL,
    line INTEGER CHECK (line >= 0),
    kind TEXT NOT NULL,
    at TEXT NOT NULL,
    body TEXT NOT NULL,
    request_id TEXT,
    profile TEXT,
    UNIQUE (actor, clock),
    UNIQUE (session, line),
    CHECK ((parent_actor IS NULL) = (parent_clock IS NULL))
);

CREATE TABLE event_tail (
    session TEXT PRIMARY KEY,
    bytes INTEGER NOT NULL CHECK (bytes >= 0)
);

CREATE TABLE memory_gc_upto (
    session TEXT PRIMARY KEY,
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL CHECK (clock >= 0)
);

CREATE TABLE repo_profile (
    repo TEXT NOT NULL REFERENCES repo(id) ON DELETE CASCADE,
    profile TEXT NOT NULL,
    PRIMARY KEY (repo, profile)
);

CREATE TABLE skill (
    id TEXT PRIMARY KEY,
    repo TEXT REFERENCES repo(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    body TEXT NOT NULL,
    sources TEXT NOT NULL DEFAULT '[]',
    stale INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    tenant TEXT,
    profile TEXT,
    origin TEXT
);

CREATE TABLE shadow_retired (
    key TEXT PRIMARY KEY,
    at TEXT NOT NULL
);

CREATE TABLE share (
    id INTEGER PRIMARY KEY,
    tenant TEXT NOT NULL,
    item_kind TEXT NOT NULL,
    item_key TEXT NOT NULL,
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL CHECK (clock >= 0),
    body TEXT NOT NULL,
    at TEXT NOT NULL,
    retracted_at TEXT,
    UNIQUE (actor, clock)
);

CREATE TABLE share_in (
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL CHECK (clock >= 0),
    tenant TEXT NOT NULL,
    item_kind TEXT NOT NULL,
    item_key TEXT NOT NULL,
    origin TEXT,
    at TEXT NOT NULL,
    retracted_at TEXT,
    PRIMARY KEY (actor, clock)
);

CREATE TABLE share_cursor (
    place TEXT PRIMARY KEY,
    seq INTEGER NOT NULL
);

CREATE TABLE remote_session (
    tenant TEXT NOT NULL,
    session TEXT NOT NULL,
    origin TEXT,
    state TEXT NOT NULL,
    at TEXT NOT NULL,
    PRIMARY KEY (tenant, session)
);

CREATE TABLE log_wrap (
    tenant TEXT NOT NULL,
    key_id TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    algorithm TEXT NOT NULL,
    wrapped BLOB NOT NULL,
    at TEXT NOT NULL,
    retired_at TEXT,
    PRIMARY KEY (tenant, key_id, fingerprint)
);

CREATE TABLE log_out (
    session TEXT NOT NULL,
    part TEXT NOT NULL,
    sent INTEGER NOT NULL CHECK (sent >= 0),
    seq INTEGER NOT NULL CHECK (seq >= 0),
    PRIMARY KEY (session, part)
);

CREATE TABLE log_in (
    tenant TEXT NOT NULL,
    session TEXT NOT NULL,
    part TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq >= 0),
    sealed TEXT NOT NULL,
    origin TEXT,
    at TEXT NOT NULL,
    PRIMARY KEY (tenant, session, part, seq)
);

CREATE TABLE project_team (
    project TEXT NOT NULL,
    profile TEXT NOT NULL DEFAULT '',
    tenant TEXT,
    actor TEXT NOT NULL,
    clock INTEGER NOT NULL CHECK (clock >= 0),
    at TEXT NOT NULL,
    PRIMARY KEY (project, profile)
);

CREATE TABLE vec_model (
    id INTEGER PRIMARY KEY,
    tag TEXT NOT NULL UNIQUE,
    dims INTEGER NOT NULL CHECK (dims > 0),
    at TEXT NOT NULL
);

CREATE TABLE vector (
    kind TEXT NOT NULL CHECK (kind IN ('record', 'note')),
    item INTEGER NOT NULL,
    model INTEGER NOT NULL REFERENCES vec_model(id) ON DELETE CASCADE,
    vec BLOB NOT NULL,
    PRIMARY KEY (kind, item, model)
);

CREATE INDEX vault_audit_name ON vault_audit (name, id);

CREATE INDEX planning_time_entries_issue_day ON planning_time_entries (issue_id, day);

CREATE INDEX session_repo_started ON session (repo, started_at);

CREATE INDEX session_repo_worktree ON session (repo, worktree_removed_at);

CREATE INDEX review_comment_session ON review_comment(session);

CREATE INDEX memory_repo ON memory(repo);

CREATE INDEX memory_session ON memory(session);

CREATE INDEX memory_task ON memory(task);

CREATE INDEX memory_link_path ON memory_link(path);

CREATE INDEX session_mono_started ON session (mono, started_at);

CREATE INDEX note_repo ON note(repo);

CREATE INDEX note_session ON note(session);

CREATE INDEX infra_node_repo ON infra_node (repo);

CREATE INDEX memory_gc_repo ON memory_gc(repo, id);

CREATE INDEX event_session ON event(session, clock, actor);

CREATE INDEX event_request ON event(request_id) WHERE request_id IS NOT NULL;

CREATE INDEX memory_evidence_event ON memory_evidence(actor, clock) WHERE actor IS NOT NULL;

CREATE INDEX memory_profile ON memory(repo, profile);

CREATE INDEX note_profile ON note(repo, profile);

CREATE INDEX memory_gc_profile ON memory_gc(repo, profile);

CREATE UNIQUE INDEX skill_repo_name ON skill (repo, coalesce(profile, ''), name) WHERE repo IS NOT NULL;

CREATE UNIQUE INDEX skill_global_name ON skill (coalesce(profile, ''), name) WHERE repo IS NULL;

CREATE INDEX share_item ON share(item_kind, item_key);

CREATE INDEX vector_model ON vector(model, kind);

CREATE TRIGGER memory_fts_insert AFTER INSERT ON memory BEGIN
    INSERT INTO memory_fts (rowid, text) VALUES (new.seq, new.text);
END;

CREATE TRIGGER memory_fts_delete AFTER DELETE ON memory BEGIN
    INSERT INTO memory_fts (memory_fts, rowid, text) VALUES ('delete', old.seq, old.text);
END;

CREATE TRIGGER memory_fts_update AFTER UPDATE OF text ON memory BEGIN
    INSERT INTO memory_fts (memory_fts, rowid, text) VALUES ('delete', old.seq, old.text);
    INSERT INTO memory_fts (rowid, text) VALUES (new.seq, new.text);
END;

CREATE TRIGGER note_fts_insert AFTER INSERT ON note BEGIN
    INSERT INTO note_fts (rowid, title, body) VALUES (new.id, new.title, new.body);
END;

CREATE TRIGGER note_fts_delete AFTER DELETE ON note BEGIN
    INSERT INTO note_fts (note_fts, rowid, title, body)
    VALUES ('delete', old.id, old.title, old.body);
END;

CREATE TRIGGER note_fts_update AFTER UPDATE OF title, body ON note BEGIN
    INSERT INTO note_fts (note_fts, rowid, title, body)
    VALUES ('delete', old.id, old.title, old.body);
    INSERT INTO note_fts (rowid, title, body) VALUES (new.id, new.title, new.body);
END;

CREATE TRIGGER vector_memory_delete AFTER DELETE ON memory BEGIN
    DELETE FROM vector WHERE kind = 'record' AND item = old.seq;
END;

CREATE TRIGGER vector_memory_update AFTER UPDATE OF text ON memory BEGIN
    DELETE FROM vector WHERE kind = 'record' AND item = old.seq;
END;

CREATE TRIGGER vector_note_delete AFTER DELETE ON note BEGIN
    DELETE FROM vector WHERE kind = 'note' AND item = old.id;
END;

CREATE TRIGGER vector_note_update AFTER UPDATE OF title, body ON note BEGIN
    DELETE FROM vector WHERE kind = 'note' AND item = old.id;
END;
