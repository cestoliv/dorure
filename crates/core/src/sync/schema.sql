-- `client_id`, `clock` (the time of the last change, as in `HlcTime`), `cursor` of the last pull and
-- `time_zone`, the last one that this device sent.
CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;

-- Who the user is in each workspace.
CREATE TABLE actors (
    workspace_id TEXT PRIMARY KEY,
    actor_id TEXT NOT NULL
) STRICT, WITHOUT ROWID;

-- `base` is the row of the server, null when the server does not know it. `view` is what shows: the
-- base with the queue on top, null when it is hidden. Both are the JSON of the domain type. A row
-- is dirty when the two can differ.
CREATE TABLE entities (
    -- The search index refers to it.
    rowid INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    base TEXT,
    view TEXT,
    dirty INTEGER NOT NULL,
    project_id TEXT AS (view ->> 'project_id'),
    -- The parent of a project or of a task.
    parent_id TEXT AS (coalesce(view ->> 'parent_task_id', view ->> 'parent_id')),
    -- The task of a comment, or the source of a link.
    task_id TEXT AS (coalesce(view ->> 'task_id', view ->> 'source_task_id')),
    target_id TEXT AS (view ->> 'target_task_id'),
    status TEXT AS (view ->> 'status'),
    due_date TEXT AS (view ->> 'due_date'),
    UNIQUE (kind, id)
) STRICT;
CREATE INDEX entities_place_idx ON entities (kind, project_id, parent_id, workspace_id);
CREATE INDEX entities_parent_idx ON entities (parent_id) WHERE parent_id IS NOT NULL;
CREATE INDEX entities_task_idx ON entities (task_id) WHERE task_id IS NOT NULL;
CREATE INDEX entities_target_idx ON entities (target_id) WHERE target_id IS NOT NULL;
CREATE INDEX entities_status_idx ON entities (status) WHERE status IS NOT NULL;
CREATE INDEX entities_due_date_idx ON entities (due_date) WHERE due_date IS NOT NULL;
CREATE INDEX entities_dirty_idx ON entities (dirty) WHERE dirty;

-- The changes of this device, in order. `state` is `pending`, then `sent` until the next pull or
-- `rejected` until the user dismisses it.
CREATE TABLE operations (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    workspace_id TEXT NOT NULL,
    time TEXT NOT NULL,
    command TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'sent', 'rejected')),
    code TEXT,
    message TEXT
) STRICT;

-- It holds only the index. The text stays in `entities`.
CREATE VIRTUAL TABLE search USING fts5 (
    title, body,
    content = '', contentless_delete = 1, tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER search_insert AFTER INSERT ON entities
WHEN new.view IS NOT NULL AND new.kind IN ('task', 'comment') BEGIN
    INSERT INTO search (rowid, title, body) VALUES (
        new.rowid, new.view ->> 'title', coalesce(new.view ->> 'description_md', new.view ->> 'body_md')
    );
END;
CREATE TRIGGER search_update AFTER UPDATE OF view ON entities
WHEN old.view IS NOT new.view AND new.kind IN ('task', 'comment') BEGIN
    DELETE FROM search WHERE rowid = old.rowid;
    INSERT INTO search (rowid, title, body)
        SELECT new.rowid, new.view ->> 'title', coalesce(new.view ->> 'description_md', new.view ->> 'body_md')
        WHERE new.view IS NOT NULL;
END;
CREATE TRIGGER search_delete AFTER DELETE ON entities
WHEN old.view IS NOT NULL AND old.kind IN ('task', 'comment') BEGIN
    DELETE FROM search WHERE rowid = old.rowid;
END;
