-- The key that attachments_comment_fkey points to.
ALTER TABLE comments ADD CONSTRAINT comments_workspace_task_id_key UNIQUE (workspace_id, task_id, id);

-- The bytes are in S3, under <workspace_id>/<id>. An upload that a client gave up leaves a row
-- without them.
CREATE TABLE attachments (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    workspace_id uuid NOT NULL,
    task_id uuid NOT NULL,
    -- The first comment that named the file.
    comment_id uuid,
    file_name text NOT NULL
        CONSTRAINT attachments_file_name_not_blank CHECK (file_name ~ '\S')
        CONSTRAINT attachments_file_name_length CHECK (char_length(file_name) <= 255),
    -- It is signed as an HTTP header, which drops the spaces at both ends.
    mime_type text NOT NULL
        CONSTRAINT attachments_mime_type_printable CHECK (mime_type ~ '^[!-~]([ -~]*[!-~])?$')
        CONSTRAINT attachments_mime_type_length CHECK (char_length(mime_type) <= 255),
    -- 100 MiB.
    size_bytes bigint NOT NULL
        CONSTRAINT attachments_size_range CHECK (size_bytes BETWEEN 1 AND 104857600),
    uploaded_by uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    CONSTRAINT attachments_task_fkey
        FOREIGN KEY (workspace_id, task_id) REFERENCES tasks (workspace_id, id),
    -- With the task, so that a file and its comment are of the same one.
    CONSTRAINT attachments_comment_fkey
        FOREIGN KEY (workspace_id, task_id, comment_id)
        REFERENCES comments (workspace_id, task_id, id),
    CONSTRAINT attachments_uploaded_by_fkey
        FOREIGN KEY (workspace_id, uploaded_by) REFERENCES actors (workspace_id, id)
);
