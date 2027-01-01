//! What a bot gets about a run: everything it needs to start.

use std::{
    collections::{BTreeSet, HashMap},
    iter::successors,
};

use dorure_domain::{
    AttachmentDownload, Payload, PayloadComment, PayloadEvent, PayloadLink, Run, RunContext, Task,
};
use jiff::Timestamp;
use sqlx::{PgConnection, types::Json as Row};
use uuid::Uuid;

use super::{attachments, comments, labels, links, projects, tasks, workspaces};
use crate::{AppState, auth::Scope, error::Error, mail::page};

/// `scope` is the one of the bot. Without a run, it is a test event.
pub(crate) async fn build(
    state: &AppState,
    db: &mut PgConnection,
    scope: &Scope,
    run: Option<&Run>,
    now: Timestamp,
) -> Result<Payload, Error> {
    let event = match run {
        None => PayloadEvent::TestPing,
        Some(run) => {
            let context = Box::new(context(state, db, scope, run).await?);
            if run.answer_comment_id.is_some() {
                PayloadEvent::TaskAnswered(context)
            } else {
                PayloadEvent::TaskReady(context)
            }
        }
    };
    Ok(Payload {
        version: 1,
        timestamp: now,
        bot_id: scope.actor_id,
        workspace: workspaces::find(db, scope.workspace_id).await?,
        event,
    })
}

async fn context(
    state: &AppState,
    db: &mut PgConnection,
    scope: &Scope,
    run: &Run,
) -> Result<RunContext, Error> {
    let task = tasks::find(db, scope, run.task_id).await?;
    let view = tasks::view(db, scope, task).await?;
    let task = view.task;

    let mut label_ids = task.label_ids.clone();
    label_ids.retain(|id| !view.out_of_scope_label_ids.contains(id));
    let labels = labels::rows(&mut *db, scope, Some(&label_ids)).await?;

    let projects = projects::rows(&mut *db, scope, None).await?;
    let projects: HashMap<Uuid, _> = projects.into_iter().map(|Row(p)| (p.id, p)).collect();
    let project = |id: Option<Uuid>| projects.get(&id?);
    let path = successors(project(task.project_id), |p| project(p.parent_id));
    let mut project_path: Vec<String> = path.map(|project| project.name.clone()).collect();
    project_path.reverse();

    let comments = comments::of_task(&mut *db, scope, task.id).await?;
    let answer = comments
        .iter()
        .find(|comment| Some(comment.id) == run.answer_comment_id)
        .map(|Row(comment)| comment.clone());
    let comments = with_authors(db, scope, comments).await?;

    let links = links::of_task(&mut *db, scope, task.id).await?;
    let others: BTreeSet<Uuid> = links
        .iter()
        .flat_map(|link| [link.source_task_id, link.target_task_id])
        .filter(|id| *id != task.id)
        .collect();
    let others = tasks::rows(&mut *db, scope, Some(&Vec::from_iter(others))).await?;
    let others: HashMap<Uuid, Task> = others.into_iter().map(|Row(t)| (t.id, t)).collect();
    let links = links.into_iter().filter_map(|Row(link)| {
        let other = others
            .get(&link.source_task_id)
            .or_else(|| others.get(&link.target_task_id))?;
        Some(PayloadLink {
            link,
            other_task: other.clone(),
        })
    });

    let mut downloads = Vec::new();
    for Row(attachment) in attachments::of_task(&mut *db, scope, task.id).await? {
        downloads.push(AttachmentDownload {
            download_url: state.config.s3.download_url(&attachment).await?,
            attachment,
        });
    }
    Ok(RunContext {
        run: run.clone(),
        project_path,
        labels: labels.into_iter().map(|Row(label)| label).collect(),
        subtasks: tasks::children(&mut *db, scope, task.id).await?,
        comments,
        links: links.collect(),
        attachments: downloads,
        answer,
        url: page(&state.config.public_url, &format!("t/{}", task.id)),
        task,
    })
}

async fn with_authors(
    db: &mut PgConnection,
    scope: &Scope,
    comments: Vec<Row<dorure_domain::Comment>>,
) -> Result<Vec<PayloadComment>, Error> {
    let authors: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT a.id, coalesce(u.display_name, b.name, ''), a.kind = 'bot' FROM actors a
         LEFT JOIN users u ON u.id = a.user_id
         LEFT JOIN bots b ON b.workspace_id = a.workspace_id AND b.actor_id = a.id
         WHERE a.workspace_id = $1 AND a.id = ANY($2)",
    )
    .bind(scope.workspace_id)
    .bind(Vec::from_iter(comments.iter().map(|c| c.author_id)))
    .fetch_all(db)
    .await?;
    let authors: HashMap<Uuid, (String, bool)> = authors
        .into_iter()
        .map(|(id, name, is_bot)| (id, (name, is_bot)))
        .collect();
    let comments = comments.into_iter().map(|Row(comment)| {
        let (author_name, author_is_bot) = authors[&comment.author_id].clone();
        PayloadComment {
            comment,
            author_name,
            author_is_bot,
        }
    });
    Ok(comments.collect())
}
