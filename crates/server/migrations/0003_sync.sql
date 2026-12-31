-- When each field was last written by a person, so that the last write wins per field. A field
-- without a row has the value of its create or of a side effect, and any write beats it.
CREATE TABLE field_clocks (
    workspace_id uuid NOT NULL CONSTRAINT field_clocks_workspace_fkey REFERENCES workspaces (id),
    entity_id uuid NOT NULL,
    -- Fields that only make sense together share one name.
    field text NOT NULL,
    -- "C" sorts by byte, which is the order of the clock.
    hlc text COLLATE "C" NOT NULL,
    PRIMARY KEY (workspace_id, entity_id, field)
);

-- The settled operations of devices. One that comes again gets the same answer and changes nothing.
-- ponytail: never pruned. When it gets large, delete the rows whose created_at is older than any
-- device can still hold an unanswered push, for example a year.
CREATE TABLE operations (
    workspace_id uuid NOT NULL,
    actor_id uuid NOT NULL,
    -- The device makes it.
    operation_id uuid NOT NULL,
    -- Null when it applied.
    rejection jsonb,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    PRIMARY KEY (workspace_id, actor_id, operation_id),
    CONSTRAINT operations_actor_fkey
        FOREIGN KEY (workspace_id, actor_id) REFERENCES actors (workspace_id, id)
);
