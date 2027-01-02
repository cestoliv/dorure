-- An IANA name. The server checks it, because Postgres has its own list of zones.
-- An account from before this has UTC, until a device of the person sends another one.
ALTER TABLE users ADD COLUMN time_zone text NOT NULL DEFAULT 'UTC';
ALTER TABLE users ALTER COLUMN time_zone DROP DEFAULT;

ALTER TABLE tasks
    -- The JSON of `Recurrence`.
    ADD COLUMN recurrence jsonb,
    -- It stays after the last occurrence, so the history of a series stays together.
    ADD COLUMN series_id uuid,
    ADD CONSTRAINT tasks_recurrence_needs_date
        CHECK (recurrence IS NULL OR num_nonnulls(start_date, due_date) > 0),
    ADD CONSTRAINT tasks_recurrence_needs_series CHECK (recurrence IS NULL OR series_id IS NOT NULL);

CREATE INDEX tasks_series_idx ON tasks (workspace_id, series_id) WHERE series_id IS NOT NULL;
CREATE UNIQUE INDEX tasks_series_open_key ON tasks (workspace_id, series_id)
    WHERE deleted_at IS NULL AND status NOT IN ('done', 'cancelled');

CREATE TABLE task_reminders (
    workspace_id uuid NOT NULL,
    task_id uuid NOT NULL,
    relative_to text NOT NULL
        CONSTRAINT task_reminders_relative_to_known CHECK (relative_to IN ('due', 'start')),
    minutes_before integer NOT NULL
        CONSTRAINT task_reminders_minutes_range CHECK (minutes_before BETWEEN 0 AND 527040),
    -- The date and the time of the task that it fired for, or that were past when someone wrote them.
    -- It fires again only for other ones.
    handled_date date,
    handled_time timestamptz,
    PRIMARY KEY (workspace_id, task_id, relative_to, minutes_before),
    CONSTRAINT task_reminders_task_fkey
        FOREIGN KEY (workspace_id, task_id) REFERENCES tasks (workspace_id, id)
);
