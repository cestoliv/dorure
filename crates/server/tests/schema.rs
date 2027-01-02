//! What the database itself refuses, whatever the caller does.

use sqlx::PgPool;

/// Two workspaces, `a` and `b`, with a valid row in every table. `id('a-task')` is a stable id made
/// from a name. The rows of `a` fill every optional column, so the seed also proves that a full
/// row is accepted.
const SEED: &str = "
CREATE FUNCTION id(name text) RETURNS uuid LANGUAGE sql IMMUTABLE RETURN md5(name)::uuid;

INSERT INTO users (id, email, display_name, time_zone) VALUES
    (id('user'), 'olive@example.com', 'Olive', 'UTC'),
    (id('other-user'), 'basil@example.com', 'Basil', 'UTC');
INSERT INTO workspaces (id, name, kind) VALUES
    (id('a'), 'A', 'personal'),
    (id('b'), 'B', 'shared');
INSERT INTO actors (id, workspace_id, kind, user_id, role) VALUES
    (id('a-user'), id('a'), 'user', id('user'), 'owner'),
    (id('a-bot'), id('a'), 'bot', NULL, 'member'),
    (id('b-user'), id('b'), 'user', id('user'), 'admin'),
    (id('b-bot'), id('b'), 'bot', NULL, 'member');
INSERT INTO projects (id, workspace_id, parent_id, name, color, icon, position, archived_at) VALUES
    (id('a-project'), id('a'), NULL, 'Home', NULL, NULL, 'V', NULL),
    (id('a-child-project'), id('a'), id('a-project'), 'Kitchen', '#ff0000', 'fork-knife', 'V', now()),
    (id('b-project'), id('b'), NULL, 'Work', NULL, NULL, 'V', NULL);
INSERT INTO tasks (id, workspace_id, project_id, title, priority, status, assignee_id, position, created_by) VALUES
    (id('a-task'), id('a'), id('a-project'), 'Cook', 4, 'todo', id('a-user'), 'V', id('a-user')),
    (id('b-task'), id('b'), id('b-project'), 'Ship', 4, 'todo', id('b-user'), 'V', id('b-user'));
INSERT INTO tasks (
    id, workspace_id, project_id, parent_task_id, title, description_md, priority,
    start_date, start_time, due_date, due_time,
    status, close_kind, close_url, close_note, close_task_id, closed_at, closed_by,
    assignee_id, delegate_id, position, created_by
) VALUES (
    id('a-subtask'), id('a'), id('a-project'), id('a-task'), 'Buy milk', 'Two litres', 1,
    '2026-03-01', '2026-03-01T08:00Z', '2026-03-02', '2026-03-02T08:00Z',
    'done', 'duplicate', 'https://example.com', 'Same as the other', id('a-task'), now(), id('a-bot'),
    id('a-user'), id('a-bot'), 'V', id('a-bot')
);
INSERT INTO labels (id, workspace_id, name, color, prompt) VALUES
    (id('a-label'), id('a'), 'Shop', '#00ff00', 'Compare prices'),
    (id('b-label'), id('b'), 'Shop', NULL, '');
INSERT INTO label_projects (workspace_id, label_id, project_id) VALUES
    (id('a'), id('a-label'), id('a-project'));
INSERT INTO task_labels (workspace_id, task_id, label_id) VALUES
    (id('a'), id('a-task'), id('a-label'));
INSERT INTO task_links (id, workspace_id, source_task_id, target_task_id, kind) VALUES
    (id('a-link'), id('a'), id('a-subtask'), id('a-task'), 'superseded_by');
INSERT INTO comments (id, workspace_id, task_id, author_id, body_md, edited_at) VALUES
    (id('a-comment'), id('a'), id('a-task'), id('a-user'), 'Hello', now());
INSERT INTO attachments (id, workspace_id, task_id, comment_id, file_name, mime_type, size_bytes, uploaded_by) VALUES
    (id('a-attachment'), id('a'), id('a-task'), id('a-comment'), 'a.txt', 'text/plain', 1, id('a-user'));
INSERT INTO events (workspace_id, seq, actor_id, entity_type, entity_id, kind, payload) VALUES
    (id('a'), 1, id('a-user'), 'task', id('a-task'), 'task.created', '{}'),
    (id('a'), 2, NULL, 'task', id('a-task'), 'task.updated', '{}');
UPDATE users SET password_hash = 'x', email_verified_at = now(), is_admin = true WHERE id = id('user');
INSERT INTO bots (actor_id, workspace_id, name) VALUES
    (id('a-bot'), id('a'), 'Robot'),
    (id('b-bot'), id('b'), 'Robot');
INSERT INTO tokens (id, kind, secret_hash, last_four, name, user_id, workspace_id, bot_id, created_by, last_used_at) VALUES
    (id('user-token'), 'session', 'user', 'aaaa', 'Phone', id('user'), NULL, NULL, id('user'), now()),
    (id('bot-token'), 'bot', 'bot', 'bbbb', 'Server', NULL, id('a'), id('a-bot'), id('user'), NULL);
INSERT INTO invitations (id, email, workspace_id, role, is_admin, mailed, secret_hash, created_by, expires_at) VALUES
    (id('a-invitation'), 'fern@example.com', id('a'), 'member', false, true, 'a', id('user'), now()),
    (id('invitation'), 'fern@example.com', NULL, NULL, true, false, 'server', NULL, now());
INSERT INTO email_links (secret_hash, kind, user_id, expires_at) VALUES ('a', 'verify', id('user'), now());
INSERT INTO device_grants (device_hash, user_code, user_id, last_polled_at, expires_at) VALUES
    ('a', 'WDJBMJHT', id('user'), now(), now());
UPDATE bots SET icon = 'robot', color = 'cobalt', webhook_url = 'https://example.com',
    previous_secret = webhook_secret, secret_rotated_at = now() WHERE actor_id = id('a-bot');
INSERT INTO bot_runs (
    id, workspace_id, task_id, bot_id, state, error, question_comment_id, choices, answer_comment_id,
    dispatched_at, delivered_at, ack_by, acknowledged_at, started_at, ended_at
) VALUES
    (id('a-run'), id('a'), id('a-task'), id('a-bot'), 'error', 'It failed', id('a-comment'), '{Yes,No}', id('a-comment'),
    now(), now(), NULL, now(), now(), now()),
    (id('a-open-run'), id('a'), id('a-task'), id('a-bot'), 'delivered', NULL, NULL, '{}', NULL,
    now(), now(), now(), NULL, NULL, NULL);
INSERT INTO webhook_deliveries (id, workspace_id, bot_id, run_id, event, status, attempts, next_attempt_at, body) VALUES
    (id('a-delivery'), id('a'), id('a-bot'), id('a-run'), 'task.ready', 'pending', '[]', now(), '{}');
UPDATE tasks SET recurrence = '{}', series_id = id('a-series') WHERE id = id('a-subtask');
INSERT INTO task_reminders (workspace_id, task_id, relative_to, minutes_before, handled_date, handled_time) VALUES
    (id('a'), id('a-subtask'), 'due', 0, '2026-03-02', '2026-03-02T08:00Z');
";

async fn accept(pool: &PgPool, sql: &'static str) {
    if let Err(error) = sqlx::raw_sql(sql).execute(pool).await {
        panic!("{error}\n{sql}");
    }
}

/// Runs each statement and compares the constraint that refused it. A NOT NULL refusal carries no
/// constraint name, so its SQLSTATE stands in.
async fn refuse(pool: &PgPool, cases: &[(&'static str, &str)]) {
    for &(sql, expected) in cases {
        let error = match sqlx::raw_sql(sql).execute(pool).await {
            Ok(_) => panic!("accepted, expected {expected}\n{sql}"),
            Err(sqlx::Error::Database(error)) => error,
            Err(error) => panic!("{error}\n{sql}"),
        };
        let code = error.code().unwrap_or_default();
        let refused_by = error.constraint().unwrap_or(&code);
        assert_eq!(refused_by, expected, "{error}\n{sql}");
    }
}

const NOT_NULL: &str = "23502";

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn cross_workspace_references_are_refused(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(&pool, &[
        ("UPDATE projects SET parent_id = id('b-project') WHERE id = id('a-project')", "projects_parent_fkey"),
        ("UPDATE tasks SET project_id = id('b-project'), parent_task_id = NULL WHERE id = id('a-subtask')", "tasks_project_fkey"),
        ("UPDATE tasks SET parent_task_id = id('b-task') WHERE id = id('a-task')", "tasks_parent_fkey"),
        ("WITH inbox AS (UPDATE tasks SET project_id = NULL WHERE id = id('b-task'))
          UPDATE tasks SET project_id = NULL, parent_task_id = id('b-task') WHERE id = id('a-subtask')", "tasks_parent_fkey"),
        ("UPDATE tasks SET assignee_id = id('b-user') WHERE id = id('a-task')", "tasks_assignee_fkey"),
        ("UPDATE tasks SET delegate_id = id('b-bot') WHERE id = id('a-task')", "tasks_delegate_fkey"),
        ("UPDATE tasks SET created_by = id('b-user') WHERE id = id('a-task')", "tasks_created_by_fkey"),
        ("UPDATE tasks SET closed_by = id('b-user') WHERE id = id('a-subtask')", "tasks_closed_by_fkey"),
        ("UPDATE tasks SET close_task_id = id('b-task') WHERE id = id('a-subtask')", "tasks_close_task_fkey"),
        ("INSERT INTO task_labels VALUES (id('a'), id('a-subtask'), id('b-label'))", "task_labels_label_fkey"),
        ("INSERT INTO task_labels VALUES (id('a'), id('b-task'), id('a-label'))", "task_labels_task_fkey"),
        ("INSERT INTO label_projects VALUES (id('a'), id('a-label'), id('b-project'))", "label_projects_project_fkey"),
        ("INSERT INTO label_projects VALUES (id('a'), id('b-label'), id('a-project'))", "label_projects_label_fkey"),
        ("UPDATE task_links SET target_task_id = id('b-task')", "task_links_target_fkey"),
        ("UPDATE task_links SET source_task_id = id('b-task')", "task_links_source_fkey"),
        // Without its file and its run, whose keys would refuse the change first.
        ("WITH untied AS (UPDATE attachments SET comment_id = NULL),
            unasked AS (UPDATE bot_runs SET question_comment_id = NULL, answer_comment_id = NULL)
          UPDATE comments SET task_id = id('b-task')", "comments_task_fkey"),
        ("UPDATE comments SET author_id = id('b-user')", "comments_author_fkey"),
        ("UPDATE attachments SET task_id = id('b-task'), comment_id = NULL", "attachments_task_fkey"),
        ("UPDATE attachments SET task_id = id('a-subtask')", "attachments_comment_fkey"),
        ("UPDATE attachments SET uploaded_by = id('b-user')", "attachments_uploaded_by_fkey"),
        ("UPDATE events SET actor_id = id('b-user')", "events_actor_fkey"),
        ("UPDATE bots SET workspace_id = id('a') WHERE actor_id = id('b-bot')", "bots_actor_fkey"),
        ("UPDATE bot_runs SET task_id = id('b-task'), question_comment_id = NULL, answer_comment_id = NULL
          WHERE id = id('a-run')", "bot_runs_task_fkey"),
        ("UPDATE bot_runs SET bot_id = id('b-bot')", "bot_runs_bot_fkey"),
        ("UPDATE bot_runs SET question_comment_id = id('nothing')", "bot_runs_question_fkey"),
        ("UPDATE bot_runs SET answer_comment_id = id('nothing')", "bot_runs_answer_fkey"),
        ("UPDATE webhook_deliveries SET bot_id = id('b-bot')", "webhook_deliveries_bot_fkey"),
        ("UPDATE webhook_deliveries SET run_id = id('nothing')", "webhook_deliveries_run_fkey"),
        ("UPDATE tokens SET bot_id = id('b-bot') WHERE id = id('bot-token')", "tokens_bot_fkey"),
        // A workspace or a user that does not exist.
        ("UPDATE tokens SET user_id = id('nothing') WHERE id = id('user-token')", "tokens_user_fkey"),
        ("UPDATE tokens SET created_by = id('nothing')", "tokens_created_by_fkey"),
        ("UPDATE invitations SET workspace_id = id('nothing') WHERE id = id('a-invitation')", "invitations_workspace_fkey"),
        ("UPDATE invitations SET created_by = id('nothing')", "invitations_created_by_fkey"),
        ("UPDATE email_links SET user_id = id('nothing')", "email_links_user_fkey"),
        ("UPDATE device_grants SET user_id = id('nothing')", "device_grants_user_fkey"),
        ("INSERT INTO projects (workspace_id, name, position) VALUES (id('nothing'), 'x', 'V')", "projects_workspace_fkey"),
        ("INSERT INTO labels (workspace_id, name) VALUES (id('nothing'), 'x')", "labels_workspace_fkey"),
        ("INSERT INTO actors (workspace_id, kind) VALUES (id('nothing'), 'bot')", "actors_workspace_fkey"),
        ("INSERT INTO actors (workspace_id, kind, user_id) VALUES (id('a'), 'user', id('nothing'))", "actors_user_fkey"),
        ("INSERT INTO events (workspace_id, seq, entity_type, entity_id, kind, payload)
          VALUES (id('nothing'), 1, 'task', id('a-task'), 'task.created', '{}')", "events_workspace_fkey"),
    ]).await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn close_without_reason_is_refused(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(&pool, &[
        ("UPDATE tasks SET status = 'done' WHERE id = id('a-task')", "tasks_closed_has_reason"),
        ("UPDATE tasks SET status = 'cancelled' WHERE id = id('a-task')", "tasks_closed_has_reason"),
        // Who and when are there, only the reason is missing.
        ("UPDATE tasks SET status = 'done', closed_at = now(), closed_by = id('a-user') WHERE id = id('a-task')", "tasks_closed_has_reason"),
        ("INSERT INTO tasks (workspace_id, project_id, title, priority, status, closed_at, closed_by, assignee_id, position, created_by)
          VALUES (id('a'), id('a-project'), 'x', 4, 'done', now(), id('a-user'), id('a-user'), 'a', id('a-user'))", "tasks_closed_has_reason"),
        ("INSERT INTO tasks (workspace_id, project_id, title, priority, status, closed_at, closed_by, assignee_id, position, created_by)
          VALUES (id('a'), id('a-project'), 'x', 4, 'cancelled', now(), id('a-user'), id('a-user'), 'a', id('a-user'))", "tasks_closed_has_reason"),
        // The reason is there, who or when is missing.
        ("UPDATE tasks SET status = 'done', close_kind = 'completed', closed_by = id('a-user') WHERE id = id('a-task')", "tasks_closed_has_reason"),
        ("UPDATE tasks SET status = 'done', close_kind = 'completed', closed_at = now() WHERE id = id('a-task')", "tasks_closed_has_reason"),
    ]).await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn every_status_and_close_kind_is_accepted(pool: PgPool) {
    accept(&pool, SEED).await;
    for status in ["draft", "todo", "in_progress", "error"] {
        sqlx::query("UPDATE tasks SET status = $1 WHERE id = id('a-task')")
            .bind(status)
            .execute(&pool)
            .await
            .expect(status);
    }
    for status in ["done", "cancelled"] {
        for (kind, other_task) in [
            ("completed", None),
            ("merged_pr", None),
            ("wont_do", None),
            ("failed", None),
            ("duplicate", Some("a-subtask")),
            ("superseded", Some("a-subtask")),
        ] {
            sqlx::query(
                "UPDATE tasks SET status = $1, close_kind = $2, close_task_id = id($3),
                    closed_at = now(), closed_by = id('a-user')
                 WHERE id = id('a-task')",
            )
            .bind(status)
            .bind(kind)
            .bind(other_task)
            .execute(&pool)
            .await
            .expect(kind);
        }
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn duplicate_without_the_other_task_is_refused(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(&pool, &[
        ("UPDATE tasks SET close_task_id = NULL WHERE id = id('a-subtask')", "tasks_close_task_matches_kind"),
        ("UPDATE tasks SET close_kind = 'superseded', close_task_id = NULL WHERE id = id('a-subtask')", "tasks_close_task_matches_kind"),
        ("UPDATE tasks SET close_task_id = id WHERE id = id('a-subtask')", "tasks_close_task_not_itself"),
        ("UPDATE tasks SET close_kind = 'completed' WHERE id = id('a-subtask')", "tasks_close_task_matches_kind"),
        ("UPDATE tasks SET close_task_id = id('nothing') WHERE id = id('a-subtask')", "tasks_close_task_fkey"),
    ]).await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn reason_on_open_task_is_refused(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(
        &pool,
        &[
            (
                "UPDATE tasks SET status = 'todo' WHERE id = id('a-subtask')",
                "tasks_closed_has_reason",
            ),
            (
                "UPDATE tasks SET close_kind = 'completed' WHERE id = id('a-task')",
                "tasks_closed_has_reason",
            ),
            (
                "UPDATE tasks SET close_url = 'https://example.com' WHERE id = id('a-task')",
                "tasks_closed_has_reason",
            ),
            (
                "UPDATE tasks SET close_note = 'x' WHERE id = id('a-task')",
                "tasks_closed_has_reason",
            ),
            (
                "UPDATE tasks SET closed_at = now() WHERE id = id('a-task')",
                "tasks_closed_has_reason",
            ),
            (
                "UPDATE tasks SET closed_by = id('a-user') WHERE id = id('a-task')",
                "tasks_closed_has_reason",
            ),
            (
                "UPDATE tasks SET close_task_id = id('a-subtask') WHERE id = id('a-task')",
                "tasks_close_task_matches_kind",
            ),
        ],
    )
    .await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn subtask_in_another_project_is_refused(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(
        &pool,
        &[
            (
                "UPDATE tasks SET project_id = id('a-child-project') WHERE id = id('a-subtask')",
                "tasks_parent_fkey",
            ),
            (
                "UPDATE tasks SET project_id = id('a-child-project') WHERE id = id('a-task')",
                "tasks_parent_fkey",
            ),
            // A null project does not switch the check off.
            (
                "UPDATE tasks SET project_id = NULL WHERE id = id('a-subtask')",
                "tasks_parent_fkey",
            ),
            (
                "UPDATE tasks SET project_id = NULL WHERE id = id('a-task')",
                "tasks_parent_fkey",
            ),
        ],
    )
    .await;
    // One statement moves the whole subtree.
    accept(&pool, "UPDATE tasks SET project_id = id('a-child-project') WHERE id IN (id('a-task'), id('a-subtask'))").await;
    accept(
        &pool,
        "UPDATE tasks SET project_id = NULL WHERE id IN (id('a-task'), id('a-subtask'))",
    )
    .await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn assignee_must_be_a_user_and_delegate_a_bot(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(
        &pool,
        &[
            (
                "UPDATE tasks SET assignee_id = id('a-bot') WHERE id = id('a-task')",
                "tasks_assignee_fkey",
            ),
            (
                "UPDATE tasks SET assignee_id = NULL WHERE id = id('a-task')",
                NOT_NULL,
            ),
            (
                "UPDATE tasks SET delegate_id = id('a-user') WHERE id = id('a-task')",
                "tasks_delegate_fkey",
            ),
            (
                "UPDATE actors SET user_id = NULL WHERE id = id('a-user')",
                "actors_user_matches_kind",
            ),
            (
                "UPDATE actors SET user_id = id('other-user') WHERE id = id('a-bot')",
                "actors_user_matches_kind",
            ),
        ],
    )
    .await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn malformed_values_are_refused(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(&pool, &[
        ("UPDATE users SET email = ' '", "users_email_not_blank"),
        ("UPDATE users SET email = repeat('x', 255) WHERE id = id('user')", "users_email_length"),
        ("UPDATE users SET display_name = ''", "users_display_name_not_blank"),
        ("UPDATE workspaces SET name = E' \\t\\n'", "workspaces_name_not_blank"),
        ("UPDATE workspaces SET name = repeat('x', 256)", "workspaces_name_length"),
        ("UPDATE workspaces SET kind = 'x'", "workspaces_kind_known"),
        ("UPDATE actors SET kind = 'x', user_id = NULL WHERE id = id('b-bot')", "actors_kind_known"),
        ("UPDATE actors SET role = 'x'", "actors_role_known"),
        ("UPDATE projects SET name = ' '", "projects_name_not_blank"),
        ("UPDATE projects SET parent_id = id WHERE id = id('a-project')", "projects_not_own_parent"),
        ("INSERT INTO projects (id, workspace_id, name, position)
          VALUES ('00000000-0000-0000-0000-000000000000', id('a'), 'x', 'x')", "projects_id_not_zero"),
        ("UPDATE projects SET position = ''", "projects_position_length"),
        ("UPDATE projects SET position = repeat('x', 256)", "projects_position_length"),
        ("UPDATE tasks SET title = ' '", "tasks_title_not_blank"),
        ("UPDATE tasks SET priority = 0", "tasks_priority_range"),
        ("UPDATE tasks SET priority = 5", "tasks_priority_range"),
        ("UPDATE tasks SET start_date = NULL WHERE id = id('a-subtask')", "tasks_start_time_needs_date"),
        ("UPDATE tasks SET due_date = NULL WHERE id = id('a-subtask')", "tasks_due_time_needs_date"),
        ("UPDATE tasks SET status = 'x' WHERE id = id('a-task')", "tasks_status_known"),
        ("UPDATE tasks SET close_kind = 'x', close_task_id = NULL WHERE id = id('a-subtask')", "tasks_close_kind_known"),
        ("UPDATE tasks SET parent_task_id = id WHERE id = id('a-task')", "tasks_not_own_parent"),
        ("UPDATE tasks SET position = ''", "tasks_position_length"),
        ("UPDATE tasks SET position = repeat('x', 256)", "tasks_position_length"),
        ("UPDATE labels SET name = ' '", "labels_name_not_blank"),
        ("UPDATE labels SET name = repeat('x', 256)", "labels_name_length"),
        ("UPDATE task_links SET target_task_id = source_task_id", "task_links_not_to_itself"),
        ("UPDATE task_links SET kind = 'x'", "task_links_kind_known"),
        ("UPDATE comments SET body_md = E'\\n'", "comments_body_not_blank"),
        ("UPDATE users SET display_name = repeat('x', 256)", "users_display_name_length"),
        ("UPDATE bots SET name = ' '", "bots_name_not_blank"),
        ("UPDATE bots SET name = repeat('x', 256)", "bots_name_length"),
        ("UPDATE tokens SET kind = 'x' WHERE id = id('user-token')", "tokens_kind_known"),
        ("UPDATE tokens SET name = ' '", "tokens_name_not_blank"),
        ("UPDATE tokens SET name = repeat('x', 256)", "tokens_name_length"),
        ("UPDATE invitations SET email = ' ' WHERE id = id('invitation')", "invitations_email_not_blank"),
        ("UPDATE invitations SET email = repeat('x', 255) WHERE id = id('invitation')", "invitations_email_length"),
        ("UPDATE invitations SET role = 'x' WHERE id = id('a-invitation')", "invitations_role_known"),
        ("UPDATE email_links SET kind = 'x'", "email_links_kind_known"),
        ("UPDATE bots SET webhook_url = repeat('x', 2049)", "bots_webhook_url_length"),
        ("UPDATE bots SET ack_timeout_minutes = 0", "bots_ack_timeout_range"),
        ("UPDATE bots SET ack_timeout_minutes = 61", "bots_ack_timeout_range"),
        ("UPDATE bots SET max_concurrent_runs = 0", "bots_max_concurrent_runs_range"),
        ("UPDATE bots SET max_concurrent_runs = 11", "bots_max_concurrent_runs_range"),
        ("UPDATE bot_runs SET state = 'x', ended_at = NULL WHERE id = id('a-run')", "bot_runs_state_known"),
        ("UPDATE bot_runs SET choices = '{a,b,c,d}'", "bot_runs_choices_count"),
        ("UPDATE bot_runs SET ended_at = NULL WHERE id = id('a-run')", "bot_runs_ended_matches_state"),
        ("UPDATE bot_runs SET ack_by = NULL WHERE id = id('a-open-run')", "bot_runs_delivered_has_deadline"),
        ("UPDATE bot_runs SET dispatched_at = NULL WHERE id = id('a-open-run')", "bot_runs_queued_is_pending"),
        ("UPDATE webhook_deliveries SET status = 'x', next_attempt_at = NULL", "webhook_deliveries_status_known"),
        ("UPDATE webhook_deliveries SET status = 'failed'", "webhook_deliveries_pending_has_next"),
        ("UPDATE tasks SET recurrence = '{}', series_id = id WHERE id = id('a-task')", "tasks_recurrence_needs_date"),
        ("UPDATE tasks SET series_id = NULL WHERE id = id('a-subtask')", "tasks_recurrence_needs_series"),
        ("UPDATE task_reminders SET relative_to = 'x'", "task_reminders_relative_to_known"),
        ("UPDATE task_reminders SET minutes_before = -1", "task_reminders_minutes_range"),
        ("UPDATE task_reminders SET minutes_before = 527041", "task_reminders_minutes_range"),
    ]).await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn accounts_are_consistent(pool: PgPool) {
    accept(&pool, SEED).await;
    refuse(&pool, &[
        ("UPDATE actors SET role = 'admin' WHERE id = id('a-bot')", "actors_bot_is_member"),
        ("INSERT INTO bots (actor_id, workspace_id, name) VALUES (id('a-user'), id('a'), 'x')", "bots_actor_fkey"),
        // Each kind of token has its own holder, and only that one.
        ("UPDATE tokens SET kind = 'bot' WHERE id = id('user-token')", "tokens_holder_matches_kind"),
        ("UPDATE tokens SET kind = 'personal' WHERE id = id('bot-token')", "tokens_holder_matches_kind"),
        ("UPDATE tokens SET user_id = NULL WHERE id = id('user-token')", "tokens_holder_matches_kind"),
        ("UPDATE tokens SET user_id = id('user') WHERE id = id('bot-token')", "tokens_holder_matches_kind"),
        ("UPDATE tokens SET bot_id = NULL WHERE id = id('bot-token')", "tokens_holder_matches_kind"),
        ("UPDATE tokens SET workspace_id = NULL WHERE id = id('bot-token')", "tokens_holder_matches_kind"),
        ("UPDATE tokens SET workspace_id = id('a') WHERE id = id('user-token')", "tokens_holder_matches_kind"),
        ("UPDATE invitations SET role = NULL WHERE id = id('a-invitation')", "invitations_role_with_workspace"),
        ("UPDATE invitations SET role = 'member' WHERE id = id('invitation')", "invitations_role_with_workspace"),
        ("UPDATE invitations SET is_admin = true WHERE id = id('a-invitation')", "invitations_admin_without_workspace"),
        ("UPDATE tokens SET secret_hash = 'user'", "tokens_secret_hash_key"),
        ("UPDATE invitations SET secret_hash = 'a'", "invitations_secret_hash_key"),
        ("INSERT INTO invitations (email, workspace_id, role, mailed, secret_hash, expires_at)
          VALUES ('FERN@example.com', id('a'), 'admin', true, 'x', now())", "invitations_email_key"),
        ("INSERT INTO invitations (email, mailed, secret_hash, expires_at)
          VALUES ('FERN@example.com', true, 'x', now())", "invitations_email_key"),
        ("INSERT INTO device_grants (device_hash, user_code, expires_at) VALUES ('x', 'WDJBMJHT', now())", "device_grants_user_code_key"),
    ]).await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn doubles_are_refused_among_live_rows(pool: PgPool) {
    accept(&pool, SEED).await;
    accept(
        &pool,
        "UPDATE tasks SET series_id = id('a-open-series') WHERE id = id('a-task')",
    )
    .await;
    let doubles = [
        // Both at the root, where the parent is null.
        ("INSERT INTO projects (workspace_id, name, position) VALUES (id('a'), 'x', 'V')", "projects_position_key"),
        ("INSERT INTO tasks (workspace_id, project_id, title, priority, status, assignee_id, position, created_by)
          VALUES (id('a'), id('a-project'), 'x', 4, 'todo', id('a-user'), 'V', id('a-user'))", "tasks_position_key"),
        ("INSERT INTO labels (workspace_id, name) VALUES (id('a'), 'sHOP')", "labels_name_key"),
        ("INSERT INTO tasks (workspace_id, title, priority, status, assignee_id, position, created_by, series_id)
          VALUES (id('a'), 'x', 4, 'todo', id('a-user'), 'W', id('a-user'), id('a-open-series'))", "tasks_series_open_key"),
    ];
    refuse(&pool, &doubles).await;
    refuse(&pool, &[
        ("INSERT INTO users (email, display_name, time_zone) VALUES ('OLIVE@example.com', 'x', 'UTC')", "users_email_key"),
        ("INSERT INTO actors (workspace_id, kind, user_id) VALUES (id('a'), 'user', id('user'))", "actors_user_key"),
        ("INSERT INTO task_links (workspace_id, source_task_id, target_task_id, kind)
          VALUES (id('a'), id('a-subtask'), id('a-task'), 'superseded_by')", "task_links_key"),
        ("INSERT INTO events (workspace_id, seq, entity_type, entity_id, kind, payload)
          VALUES (id('a'), 1, 'task', id('a-task'), 'task.updated', '{}')", "events_pkey"),
        ("INSERT INTO bot_runs (workspace_id, task_id, bot_id) VALUES (id('a'), id('a-task'), id('a-bot'))", "bot_runs_open_key"),
        ("INSERT INTO webhook_deliveries (workspace_id, bot_id, run_id, event, status, next_attempt_at)
          VALUES (id('a'), id('a-bot'), id('a-run'), 'task.ready', 'pending', now())", "webhook_deliveries_pending_key"),
    ]).await;

    accept(
        &pool,
        "
        UPDATE projects SET deleted_at = now();
        UPDATE tasks SET deleted_at = now();
        UPDATE labels SET deleted_at = now();
    ",
    )
    .await;
    for (sql, _) in doubles {
        accept(&pool, sql).await;
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn positions_sort_by_byte(pool: PgPool) {
    accept(&pool, SEED).await;
    accept(&pool, "
        INSERT INTO projects (workspace_id, name, position) VALUES (id('a'), 'x', 'a');
        INSERT INTO tasks (workspace_id, project_id, title, priority, status, assignee_id, position, created_by)
        VALUES (id('a'), id('a-project'), 'x', 4, 'todo', id('a-user'), 'a', id('a-user'));
    ").await;
    for sql in [
        "SELECT position FROM projects WHERE workspace_id = id('a') AND parent_id IS NULL ORDER BY position",
        "SELECT position FROM tasks WHERE workspace_id = id('a') AND parent_task_id IS NULL ORDER BY position",
    ] {
        // Most other collations put 'a' first.
        let positions: Vec<String> = sqlx::query_scalar(sql).fetch_all(&pool).await.expect(sql);
        assert_eq!(positions, ["V", "a"]);
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn ids_are_uuid_v7(pool: PgPool) {
    let defaults: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT table_name::text, column_default::text FROM information_schema.columns
         WHERE table_schema = 'public' AND column_name = 'id' ORDER BY table_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let expected = [
        "actors",
        "attachments",
        "bot_runs",
        "comments",
        "events",
        "invitations",
        "labels",
        "projects",
        "task_links",
        "tasks",
        "tokens",
        "users",
        "webhook_deliveries",
        "workspaces",
    ]
    .map(|table| (table.to_owned(), Some("uuidv7()".to_owned())));
    assert_eq!(defaults, expected);

    let version: i16 = sqlx::query_scalar(
        "INSERT INTO workspaces (name, kind) VALUES ('A', 'shared') RETURNING uuid_extract_version(id)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(version, 7);
}
