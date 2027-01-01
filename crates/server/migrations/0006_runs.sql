ALTER TABLE bots
    ADD COLUMN icon text,
    ADD COLUMN color text,
    -- Null for a bot that only pulls its inbox.
    ADD COLUMN webhook_url text
        CONSTRAINT bots_webhook_url_length CHECK (char_length(webhook_url) <= 2048),
    ADD COLUMN ack_timeout_minutes smallint NOT NULL DEFAULT 5
        CONSTRAINT bots_ack_timeout_range CHECK (ack_timeout_minutes BETWEEN 1 AND 60),
    ADD COLUMN max_concurrent_runs smallint NOT NULL DEFAULT 3
        CONSTRAINT bots_max_concurrent_runs_range CHECK (max_concurrent_runs BETWEEN 1 AND 10),
    -- In the format of Standard Webhooks. It is not a hash, because the server signs with it. Each
    -- uuid has 122 random bits.
    ADD COLUMN webhook_secret text NOT NULL DEFAULT 'whsec_' || encode(
        uuid_send(gen_random_uuid()) || uuid_send(gen_random_uuid()), 'base64'
    ),
    ADD COLUMN previous_secret text,
    ADD COLUMN secret_rotated_at timestamptz;

CREATE TABLE bot_runs (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL,
    task_id uuid NOT NULL,
    bot_id uuid NOT NULL,
    state text NOT NULL DEFAULT 'pending' CONSTRAINT bot_runs_state_known CHECK (state IN (
        'pending', 'delivered', 'acknowledged', 'active', 'awaiting_input', 'done', 'error',
        'cancelled'
    )),
    error text,
    question_comment_id uuid,
    choices text[] NOT NULL DEFAULT '{}'
        CONSTRAINT bot_runs_choices_count CHECK (cardinality(choices) <= 3),
    answer_comment_id uuid,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    -- When the run took one of the slots of the bot. Null in the queue.
    dispatched_at timestamptz,
    delivered_at timestamptz,
    ack_by timestamptz,
    acknowledged_at timestamptz,
    started_at timestamptz,
    ended_at timestamptz,
    CONSTRAINT bot_runs_ended_matches_state
        CHECK ((state IN ('done', 'error', 'cancelled')) = (ended_at IS NOT NULL)),
    CONSTRAINT bot_runs_delivered_has_deadline
        CHECK ((state = 'delivered') = (ack_by IS NOT NULL)),
    CONSTRAINT bot_runs_queued_is_pending
        CHECK (dispatched_at IS NOT NULL OR state = 'pending' OR ended_at IS NOT NULL),
    CONSTRAINT bot_runs_workspace_id_key UNIQUE (workspace_id, id),
    CONSTRAINT bot_runs_task_fkey
        FOREIGN KEY (workspace_id, task_id) REFERENCES tasks (workspace_id, id),
    CONSTRAINT bot_runs_bot_fkey
        FOREIGN KEY (workspace_id, bot_id) REFERENCES bots (workspace_id, actor_id),
    CONSTRAINT bot_runs_question_fkey
        FOREIGN KEY (workspace_id, task_id, question_comment_id)
        REFERENCES comments (workspace_id, task_id, id),
    CONSTRAINT bot_runs_answer_fkey
        FOREIGN KEY (workspace_id, task_id, answer_comment_id)
        REFERENCES comments (workspace_id, task_id, id)
);
CREATE UNIQUE INDEX bot_runs_open_key ON bot_runs (workspace_id, task_id) WHERE ended_at IS NULL;
CREATE INDEX bot_runs_task_idx ON bot_runs (workspace_id, task_id);
CREATE INDEX bot_runs_bot_idx ON bot_runs (bot_id, created_at) WHERE ended_at IS NULL;

-- One row per message. It is the queue of the worker and the log of the bot.
CREATE TABLE webhook_deliveries (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL,
    bot_id uuid NOT NULL,
    -- Null for a test event.
    run_id uuid,
    event text NOT NULL,
    status text NOT NULL CONSTRAINT webhook_deliveries_status_known
        CHECK (status IN ('pending', 'delivered', 'failed', 'cancelled')),
    -- As in `Attempt`, oldest first.
    attempts jsonb NOT NULL DEFAULT '[]',
    next_attempt_at timestamptz,
    -- A request is on its way, so the bot can have the message already.
    sending boolean NOT NULL DEFAULT false,
    -- An attempt reached the bot and got no answer in time, so the bot can have the message too.
    unanswered boolean NOT NULL DEFAULT false,
    body text,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    CONSTRAINT webhook_deliveries_pending_has_next
        CHECK ((status = 'pending') = (next_attempt_at IS NOT NULL)),
    CONSTRAINT webhook_deliveries_bot_fkey
        FOREIGN KEY (workspace_id, bot_id) REFERENCES bots (workspace_id, actor_id),
    CONSTRAINT webhook_deliveries_run_fkey
        FOREIGN KEY (workspace_id, run_id) REFERENCES bot_runs (workspace_id, id)
);
CREATE UNIQUE INDEX webhook_deliveries_pending_key ON webhook_deliveries (run_id)
    WHERE status = 'pending';
CREATE INDEX webhook_deliveries_next_idx ON webhook_deliveries (next_attempt_at)
    WHERE status = 'pending';
CREATE INDEX webhook_deliveries_bot_idx ON webhook_deliveries (bot_id, created_at);
CREATE INDEX webhook_deliveries_created_idx ON webhook_deliveries (created_at);
