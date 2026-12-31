-- The API shows constraint names in its error messages, so each one says what it refuses.
-- Times default to the start of the statement. now() is the start of the transaction, which can be
-- before its wait for the workspace lock, and then times would run against events.seq.
-- References inside a workspace include workspace_id, so a row cannot point into another workspace.

CREATE TABLE users (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    email text NOT NULL
        CONSTRAINT users_email_not_blank CHECK (email ~ '\S')
        CONSTRAINT users_email_length CHECK (char_length(email) <= 254),
    display_name text NOT NULL CONSTRAINT users_display_name_not_blank CHECK (display_name ~ '\S'),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp()
);
CREATE UNIQUE INDEX users_email_key ON users (lower(email));

CREATE TABLE workspaces (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    name text NOT NULL CONSTRAINT workspaces_name_not_blank CHECK (name ~ '\S'),
    kind text NOT NULL CONSTRAINT workspaces_kind_known CHECK (kind IN ('personal', 'shared')),
    last_seq bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    deleted_at timestamptz
);

CREATE TABLE actors (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL CONSTRAINT actors_workspace_fkey REFERENCES workspaces (id),
    kind text NOT NULL CONSTRAINT actors_kind_known CHECK (kind IN ('user', 'bot')),
    user_id uuid CONSTRAINT actors_user_fkey REFERENCES users (id),
    role text NOT NULL DEFAULT 'member'
        CONSTRAINT actors_role_known CHECK (role IN ('owner', 'admin', 'member')),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    deactivated_at timestamptz,
    CONSTRAINT actors_user_matches_kind CHECK ((kind = 'user') = (user_id IS NOT NULL)),
    CONSTRAINT actors_user_key UNIQUE (workspace_id, user_id),
    -- Targets of the composite foreign keys below.
    CONSTRAINT actors_workspace_id_key UNIQUE (workspace_id, id),
    CONSTRAINT actors_workspace_id_kind_key UNIQUE (workspace_id, id, kind)
);
CREATE INDEX actors_user_idx ON actors (user_id);

CREATE TABLE projects (
    -- tasks.project_key uses the zero id for the Inbox.
    id uuid PRIMARY KEY DEFAULT uuidv7()
        CONSTRAINT projects_id_not_zero CHECK (id <> '00000000-0000-0000-0000-000000000000'),
    workspace_id uuid NOT NULL CONSTRAINT projects_workspace_fkey REFERENCES workspaces (id),
    parent_id uuid CONSTRAINT projects_not_own_parent CHECK (parent_id <> id),
    name text NOT NULL CONSTRAINT projects_name_not_blank CHECK (name ~ '\S'),
    color text,
    icon text,
    -- An index entry has a size limit, so the length is bounded. "C" sorts by byte, like the
    -- order keys of the domain crate.
    position text COLLATE "C" NOT NULL
        CONSTRAINT projects_position_length CHECK (char_length(position) BETWEEN 1 AND 255),
    archived_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    deleted_at timestamptz,
    CONSTRAINT projects_workspace_id_key UNIQUE (workspace_id, id),
    CONSTRAINT projects_parent_fkey
        FOREIGN KEY (workspace_id, parent_id) REFERENCES projects (workspace_id, id)
);
-- NULLS NOT DISTINCT covers the rows at the root, whose parent is null.
CREATE UNIQUE INDEX projects_position_key ON projects (workspace_id, parent_id, position)
    NULLS NOT DISTINCT WHERE deleted_at IS NULL;

CREATE TABLE tasks (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL,
    -- Null for a task in the Inbox.
    project_id uuid,
    -- The project, or the zero id in the Inbox. A foreign key skips a null column, and an index
    -- finds a value faster than a null-safe comparison.
    project_key uuid NOT NULL GENERATED ALWAYS AS (
        coalesce(project_id, '00000000-0000-0000-0000-000000000000')
    ) STORED,
    parent_task_id uuid CONSTRAINT tasks_not_own_parent CHECK (parent_task_id <> id),
    title text NOT NULL CONSTRAINT tasks_title_not_blank CHECK (title ~ '\S'),
    description_md text NOT NULL DEFAULT '',
    priority smallint NOT NULL CONSTRAINT tasks_priority_range CHECK (priority BETWEEN 1 AND 4),
    start_date date,
    start_time timestamptz,
    due_date date,
    due_time timestamptz,
    status text NOT NULL CONSTRAINT tasks_status_known
        CHECK (status IN ('draft', 'todo', 'in_progress', 'error', 'cancelled', 'done')),
    close_kind text CONSTRAINT tasks_close_kind_known CHECK (
        close_kind IN ('completed', 'merged_pr', 'duplicate', 'wont_do', 'superseded', 'failed')
    ),
    close_url text,
    close_note text,
    close_task_id uuid CONSTRAINT tasks_close_task_not_itself CHECK (close_task_id <> id),
    closed_at timestamptz,
    closed_by uuid,
    assignee_id uuid NOT NULL,
    -- Constant columns, so the foreign keys can require a user and a bot.
    assignee_kind text NOT NULL GENERATED ALWAYS AS ('user') STORED,
    delegate_id uuid,
    delegate_kind text NOT NULL GENERATED ALWAYS AS ('bot') STORED,
    position text COLLATE "C" NOT NULL
        CONSTRAINT tasks_position_length CHECK (char_length(position) BETWEEN 1 AND 255),
    created_by uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    deleted_at timestamptz,
    CONSTRAINT tasks_start_time_needs_date CHECK (start_time IS NULL OR start_date IS NOT NULL),
    CONSTRAINT tasks_due_time_needs_date CHECK (due_time IS NULL OR due_date IS NOT NULL),
    CONSTRAINT tasks_closed_has_reason CHECK (
        (status IN ('done', 'cancelled')) = (close_kind IS NOT NULL)
        AND (close_kind IS NOT NULL) = (closed_at IS NOT NULL)
        AND (close_kind IS NOT NULL) = (closed_by IS NOT NULL)
        AND (close_kind IS NOT NULL OR num_nonnulls(close_url, close_note, close_task_id) = 0)
    ),
    -- A CHECK passes when it is null, so a null close_kind has to give false here.
    CONSTRAINT tasks_close_task_matches_kind CHECK (
        (close_kind IS NOT NULL AND close_kind IN ('duplicate', 'superseded'))
            = (close_task_id IS NOT NULL)
    ),
    CONSTRAINT tasks_workspace_id_key UNIQUE (workspace_id, id),
    CONSTRAINT tasks_workspace_project_id_key UNIQUE (workspace_id, project_key, id),
    CONSTRAINT tasks_project_fkey
        FOREIGN KEY (workspace_id, project_id) REFERENCES projects (workspace_id, id),
    -- A subtask shares its parent's project, or its place in the Inbox. NO ACTION checks at the end
    -- of the statement, so one UPDATE can move a whole subtree.
    CONSTRAINT tasks_parent_fkey
        FOREIGN KEY (workspace_id, project_key, parent_task_id)
        REFERENCES tasks (workspace_id, project_key, id) ON UPDATE NO ACTION,
    CONSTRAINT tasks_close_task_fkey
        FOREIGN KEY (workspace_id, close_task_id) REFERENCES tasks (workspace_id, id),
    CONSTRAINT tasks_closed_by_fkey
        FOREIGN KEY (workspace_id, closed_by) REFERENCES actors (workspace_id, id),
    CONSTRAINT tasks_created_by_fkey
        FOREIGN KEY (workspace_id, created_by) REFERENCES actors (workspace_id, id),
    CONSTRAINT tasks_assignee_fkey
        FOREIGN KEY (workspace_id, assignee_id, assignee_kind)
        REFERENCES actors (workspace_id, id, kind),
    CONSTRAINT tasks_delegate_fkey
        FOREIGN KEY (workspace_id, delegate_id, delegate_kind)
        REFERENCES actors (workspace_id, id, kind)
);
CREATE UNIQUE INDEX tasks_position_key
    ON tasks (workspace_id, project_key, parent_task_id, position)
    NULLS NOT DISTINCT WHERE deleted_at IS NULL;
-- Not limited to live rows, because a move takes the deleted subtasks along.
CREATE INDEX tasks_parent_idx ON tasks (workspace_id, parent_task_id);
CREATE INDEX tasks_assignee_idx ON tasks (workspace_id, assignee_id) WHERE deleted_at IS NULL;
CREATE INDEX tasks_delegate_idx ON tasks (workspace_id, delegate_id)
    WHERE deleted_at IS NULL AND delegate_id IS NOT NULL;

CREATE TABLE labels (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL CONSTRAINT labels_workspace_fkey REFERENCES workspaces (id),
    name text NOT NULL
        CONSTRAINT labels_name_not_blank CHECK (name ~ '\S')
        CONSTRAINT labels_name_length CHECK (char_length(name) <= 255),
    color text,
    prompt text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    deleted_at timestamptz,
    CONSTRAINT labels_workspace_id_key UNIQUE (workspace_id, id)
);
CREATE UNIQUE INDEX labels_name_key ON labels (workspace_id, lower(name)) WHERE deleted_at IS NULL;

CREATE TABLE label_projects (
    workspace_id uuid NOT NULL,
    label_id uuid NOT NULL,
    project_id uuid NOT NULL,
    PRIMARY KEY (workspace_id, label_id, project_id),
    CONSTRAINT label_projects_label_fkey
        FOREIGN KEY (workspace_id, label_id) REFERENCES labels (workspace_id, id),
    CONSTRAINT label_projects_project_fkey
        FOREIGN KEY (workspace_id, project_id) REFERENCES projects (workspace_id, id)
);

CREATE TABLE task_labels (
    workspace_id uuid NOT NULL,
    task_id uuid NOT NULL,
    label_id uuid NOT NULL,
    PRIMARY KEY (workspace_id, task_id, label_id),
    CONSTRAINT task_labels_task_fkey
        FOREIGN KEY (workspace_id, task_id) REFERENCES tasks (workspace_id, id),
    CONSTRAINT task_labels_label_fkey
        FOREIGN KEY (workspace_id, label_id) REFERENCES labels (workspace_id, id)
);

CREATE TABLE task_links (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL,
    source_task_id uuid NOT NULL,
    target_task_id uuid NOT NULL,
    kind text NOT NULL CONSTRAINT task_links_kind_known
        CHECK (kind IN ('next_to_start', 'implemented_by', 'superseded_by')),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    CONSTRAINT task_links_not_to_itself CHECK (source_task_id <> target_task_id),
    CONSTRAINT task_links_key UNIQUE (source_task_id, target_task_id, kind),
    CONSTRAINT task_links_source_fkey
        FOREIGN KEY (workspace_id, source_task_id) REFERENCES tasks (workspace_id, id),
    CONSTRAINT task_links_target_fkey
        FOREIGN KEY (workspace_id, target_task_id) REFERENCES tasks (workspace_id, id)
);
CREATE INDEX task_links_target_idx ON task_links (workspace_id, target_task_id);

CREATE TABLE comments (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL,
    task_id uuid NOT NULL,
    author_id uuid NOT NULL,
    body_md text NOT NULL CONSTRAINT comments_body_not_blank CHECK (body_md ~ '\S'),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    edited_at timestamptz,
    deleted_at timestamptz,
    CONSTRAINT comments_task_fkey
        FOREIGN KEY (workspace_id, task_id) REFERENCES tasks (workspace_id, id),
    CONSTRAINT comments_author_fkey
        FOREIGN KEY (workspace_id, author_id) REFERENCES actors (workspace_id, id)
);
CREATE INDEX comments_task_idx ON comments (workspace_id, task_id) WHERE deleted_at IS NULL;

CREATE TABLE events (
    workspace_id uuid NOT NULL CONSTRAINT events_workspace_fkey REFERENCES workspaces (id),
    seq bigint NOT NULL,
    id uuid NOT NULL DEFAULT uuidv7(),
    -- Null when the server itself made the change.
    actor_id uuid,
    entity_type text NOT NULL,
    entity_id uuid NOT NULL,
    kind text NOT NULL,
    payload jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    PRIMARY KEY (workspace_id, seq),
    CONSTRAINT events_actor_fkey
        FOREIGN KEY (workspace_id, actor_id) REFERENCES actors (workspace_id, id)
);
CREATE INDEX events_entity_idx ON events (workspace_id, entity_type, entity_id, seq);
