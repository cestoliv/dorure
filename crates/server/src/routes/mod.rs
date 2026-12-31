use axum::{Json, Router, http::StatusCode, routing::get};
use utoipa::OpenApi;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{AppState, error::Error};

mod closing;
mod comments;
mod labels;
mod links;
mod projects;
mod tasks;
mod workspaces;

#[derive(OpenApi)]
#[openapi(info(title = "Dorure"))]
struct ApiDoc;

pub fn app(state: AppState) -> Router {
    let (router, api) = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(
            workspaces::list_workspaces,
            workspaces::create_workspace
        ))
        .routes(routes!(
            workspaces::get_workspace,
            workspaces::update_workspace,
            workspaces::delete_workspace
        ))
        .routes(routes!(projects::list_projects, projects::create_project))
        .routes(routes!(
            projects::get_project,
            projects::update_project,
            projects::delete_project
        ))
        .routes(routes!(tasks::list_tasks, tasks::create_task))
        .routes(routes!(
            tasks::get_task,
            tasks::update_task,
            tasks::delete_task
        ))
        .routes(routes!(labels::list_labels, labels::create_label))
        .routes(routes!(
            labels::get_label,
            labels::update_label,
            labels::delete_label
        ))
        .routes(routes!(links::list_links, links::create_link))
        .routes(routes!(links::delete_link))
        .routes(routes!(comments::list_comments, comments::create_comment))
        .routes(routes!(comments::update_comment, comments::delete_comment))
        .split_for_parts();
    router
        .route("/v1/openapi.json", get(async || Json(api)))
        .fallback(async || Error::not_found())
        // It covers only the routes above it.
        .method_not_allowed_fallback(async || {
            Error::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "this path does not support this method",
            )
        })
        .with_state(state)
}
