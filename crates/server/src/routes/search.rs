use std::collections::HashMap;

use axum::extract::State;
use dorure_domain::SearchHit;
use serde::Deserialize;
use sqlx::types::Json as Row;
use utoipa::IntoParams;
use uuid::Uuid;

use super::{comments, tasks};
use crate::{
    AppState,
    auth::{Caller, scopes},
    error::Error,
    extract::{Json, Query},
};

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct SearchFilter {
    /// At most 255 characters.
    q: String,
    /// 50 by default, and at most 100.
    limit: Option<u32>,
}

/// The tasks and comments with every word of `q`, best first, in all the workspaces of the caller.
/// The end of a word can be missing, and accents and case do not matter.
#[utoipa::path(get, path = "/v1/search", params(SearchFilter), responses(
    (status = 200, body = Vec<SearchHit>),
    (status = "4XX", body = Error),
))]
pub async fn search(
    State(state): State<AppState>,
    caller: Caller,
    Query(SearchFilter { q, limit }): Query<SearchFilter>,
) -> Result<Json<Vec<SearchHit>>, Error> {
    // Postgres fails on a word of more than 2046 bytes.
    if q.chars().count() > 255 {
        return Err(Error::unprocessable(
            "invalid",
            "q has more than 255 characters",
        ));
    }
    let pieces: Vec<&str> = q.split(|c: char| c.is_whitespace() || c == '\0').collect();
    let mut db = state.pool.acquire().await?;
    let scopes = scopes(&mut *db, &caller).await?;
    let workspaces: Vec<Uuid> = scopes.iter().map(|scope| scope.workspace_id).collect();
    // Without a word the query is null, and nothing matches.
    // ponytail: it ranks every match before the limit, so one letter reads most of the rows. Cap the
    // matches when a server passes tens of thousands of tasks.
    let ranked: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "WITH query AS (
            SELECT to_tsquery('dorure', string_agg(replace(words, ' ', ' <-> ') || ':*', ' & '))
            FROM unnest($1::text[]) piece, trim(search_words(piece)) words WHERE words <> ''
        )
        SELECT task_id, comment_id FROM (
            SELECT id AS task_id, NULL::uuid AS comment_id, created_at, search FROM tasks
            WHERE workspace_id = ANY($2) AND deleted_at IS NULL
                AND search @@ (TABLE query)
            UNION ALL
            SELECT c.task_id, c.id, c.created_at, c.search
            FROM comments c JOIN tasks t ON t.id = c.task_id
            WHERE c.workspace_id = ANY($2) AND c.deleted_at IS NULL AND t.deleted_at IS NULL
                AND c.search @@ (TABLE query)
        ) hits
        ORDER BY ts_rank(search, (TABLE query)) DESC, created_at DESC LIMIT $3",
    )
    .bind(pieces)
    .bind(workspaces)
    .bind(i64::from(limit.unwrap_or(50).min(100)))
    .fetch_all(&mut *db)
    .await?;

    let task_ids: Vec<Uuid> = ranked.iter().map(|(task, _)| *task).collect();
    let comment_ids: Vec<Uuid> = ranked.iter().filter_map(|(_, comment)| *comment).collect();
    let (mut views, mut bodies) = (HashMap::new(), HashMap::new());
    for scope in &scopes {
        let tasks = tasks::rows(&mut *db, scope, Some(&task_ids)).await?;
        if tasks.is_empty() {
            continue;
        }
        let tasks = tasks.into_iter().map(|Row(task)| task).collect();
        let tasks = tasks::views(&mut db, scope, tasks).await?;
        views.extend(tasks.into_iter().map(|view| (view.task.id, view)));
        let comments = comments::rows(&mut *db, scope, Some(&comment_ids)).await?;
        bodies.extend(comments.into_iter().map(|Row(row)| (row.id, row)));
    }
    // A row that was deleted since the first query is left out.
    let hit = |(task, comment): (Uuid, Option<Uuid>)| {
        Some(SearchHit {
            task: views.get(&task)?.clone(),
            comment: match comment {
                Some(id) => Some(bodies.remove(&id)?),
                None => None,
            },
        })
    };
    Ok(Json(ranked.into_iter().filter_map(hit).collect()))
}
