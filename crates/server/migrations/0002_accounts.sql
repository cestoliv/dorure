-- Secrets are stored as their SHA-256. They are random, so they need no slow hash and no salt.

ALTER TABLE users
    -- Null until the user sets a password.
    ADD COLUMN password_hash text,
    ADD COLUMN email_verified_at timestamptz,
    ADD COLUMN is_admin boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT users_display_name_length CHECK (char_length(display_name) <= 255);

ALTER TABLE workspaces
    ADD CONSTRAINT workspaces_name_length CHECK (char_length(name) <= 255);

ALTER TABLE actors
    ADD CONSTRAINT actors_bot_is_member CHECK (kind = 'user' OR role = 'member');

CREATE TABLE bots (
    actor_id uuid PRIMARY KEY,
    workspace_id uuid NOT NULL,
    -- A constant column, so the foreign key can require a bot.
    actor_kind text NOT NULL GENERATED ALWAYS AS ('bot') STORED,
    name text NOT NULL
        CONSTRAINT bots_name_not_blank CHECK (name ~ '\S')
        CONSTRAINT bots_name_length CHECK (char_length(name) <= 255),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    -- Target of the composite foreign key of tokens.
    CONSTRAINT bots_workspace_actor_key UNIQUE (workspace_id, actor_id),
    CONSTRAINT bots_actor_fkey
        FOREIGN KEY (workspace_id, actor_id, actor_kind)
        REFERENCES actors (workspace_id, id, kind)
);

CREATE TABLE tokens (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    kind text NOT NULL
        CONSTRAINT tokens_kind_known CHECK (kind IN ('session', 'cli', 'personal', 'bot')),
    secret_hash bytea NOT NULL CONSTRAINT tokens_secret_hash_key UNIQUE,
    last_four text NOT NULL,
    name text NOT NULL
        CONSTRAINT tokens_name_not_blank CHECK (name ~ '\S')
        CONSTRAINT tokens_name_length CHECK (char_length(name) <= 255),
    user_id uuid CONSTRAINT tokens_user_fkey REFERENCES users (id),
    workspace_id uuid,
    bot_id uuid,
    created_by uuid NOT NULL CONSTRAINT tokens_created_by_fkey REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    last_used_at timestamptz,
    CONSTRAINT tokens_holder_matches_kind CHECK (
        (kind = 'bot') = (user_id IS NULL)
        AND (kind = 'bot') = (workspace_id IS NOT NULL)
        AND (kind = 'bot') = (bot_id IS NOT NULL)
    ),
    CONSTRAINT tokens_bot_fkey
        FOREIGN KEY (workspace_id, bot_id) REFERENCES bots (workspace_id, actor_id)
);
CREATE INDEX tokens_user_idx ON tokens (user_id);
CREATE INDEX tokens_bot_idx ON tokens (workspace_id, bot_id);

CREATE TABLE invitations (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    email text NOT NULL
        CONSTRAINT invitations_email_not_blank CHECK (email ~ '\S')
        CONSTRAINT invitations_email_length CHECK (char_length(email) <= 254),
    -- Null for an invitation to the server only.
    workspace_id uuid CONSTRAINT invitations_workspace_fkey REFERENCES workspaces (id),
    role text CONSTRAINT invitations_role_known CHECK (role IN ('owner', 'admin', 'member')),
    -- Makes a server admin.
    is_admin boolean NOT NULL DEFAULT false,
    -- A mailed secret proves the address. A printed one does not.
    mailed boolean NOT NULL,
    secret_hash bytea NOT NULL CONSTRAINT invitations_secret_hash_key UNIQUE,
    -- Null when the command line made it.
    created_by uuid CONSTRAINT invitations_created_by_fkey REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    expires_at timestamptz NOT NULL,
    CONSTRAINT invitations_role_with_workspace
        CHECK ((workspace_id IS NULL) = (role IS NULL)),
    CONSTRAINT invitations_admin_without_workspace CHECK (NOT is_admin OR workspace_id IS NULL)
);
-- NULLS NOT DISTINCT covers the invitations to the server only.
CREATE UNIQUE INDEX invitations_email_key ON invitations (workspace_id, lower(email))
    NULLS NOT DISTINCT;

CREATE TABLE email_links (
    secret_hash bytea PRIMARY KEY,
    kind text NOT NULL CONSTRAINT email_links_kind_known CHECK (kind IN ('verify', 'reset')),
    user_id uuid NOT NULL CONSTRAINT email_links_user_fkey REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    expires_at timestamptz NOT NULL
);
CREATE INDEX email_links_user_idx ON email_links (user_id, kind);

CREATE TABLE device_grants (
    device_hash bytea PRIMARY KEY,
    user_code text NOT NULL CONSTRAINT device_grants_user_code_key UNIQUE,
    -- Null until someone approves the device.
    user_id uuid CONSTRAINT device_grants_user_fkey REFERENCES users (id),
    denied boolean NOT NULL DEFAULT false,
    interval_secs int NOT NULL DEFAULT 5,
    last_polled_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    expires_at timestamptz NOT NULL
);
CREATE INDEX device_grants_user_idx ON device_grants (user_id);
