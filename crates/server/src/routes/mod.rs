use axum::{Json, Router, http::StatusCode, routing::get};
use utoipa::OpenApi;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{AppState, error::Error};

mod accounts;
mod attachments;
mod bots;
mod closing;
mod comments;
mod deliveries;
mod invitations;
mod labels;
mod links;
mod members;
mod oauth;
mod pages;
mod payload;
mod projects;
pub(crate) mod reminders;
pub(crate) mod runs;
mod search;
mod settings;
mod sync;
mod tasks;
mod tokens;
mod workspaces;

pub use invitations::invite_admin;
pub(crate) use payload::build as payload;

#[derive(OpenApi)]
#[openapi(info(title = "Dorure"))]
struct ApiDoc;

pub fn app(state: AppState) -> Router {
    let (router, api) = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(accounts::sign_up))
        .routes(routes!(accounts::sign_in))
        .routes(routes!(accounts::sign_out))
        .routes(routes!(accounts::verify_email))
        .routes(routes!(accounts::forgot_password))
        .routes(routes!(accounts::reset_password))
        .routes(routes!(accounts::accept_invitation))
        .routes(routes!(oauth::authorize_device))
        .routes(routes!(oauth::issue_token))
        .routes(routes!(oauth::answer_device))
        .routes(routes!(invitations::create_server_invitation))
        .routes(routes!(tokens::get_me))
        .routes(routes!(settings::get_settings, settings::update_settings))
        .routes(routes!(tokens::list_tokens, tokens::create_token))
        .routes(routes!(tokens::delete_token))
        .routes(routes!(
            workspaces::list_workspaces,
            workspaces::create_workspace
        ))
        .routes(routes!(
            workspaces::get_workspace,
            workspaces::update_workspace,
            workspaces::delete_workspace
        ))
        .routes(routes!(members::list_members))
        .routes(routes!(members::update_member, members::delete_member))
        .routes(routes!(
            invitations::list_invitations,
            invitations::create_invitation
        ))
        .routes(routes!(invitations::delete_invitation))
        .routes(routes!(bots::list_bots, bots::create_bot))
        .routes(routes!(bots::update_bot, bots::delete_bot))
        .routes(routes!(bots::get_bot_secret, bots::rotate_bot_secret))
        .routes(routes!(deliveries::list_deliveries))
        .routes(routes!(deliveries::send_test_event))
        .routes(routes!(deliveries::redeliver))
        .routes(routes!(runs::list_runs))
        .routes(routes!(runs::list_inbox))
        .routes(routes!(runs::claim_run))
        .routes(routes!(runs::acknowledge_run))
        .routes(routes!(runs::ask_question))
        .routes(routes!(bots::list_bot_tokens, bots::create_bot_token))
        .routes(routes!(bots::delete_bot_token))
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
        .routes(routes!(tasks::create_follow_up))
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
        .routes(routes!(attachments::create_attachment))
        .routes(routes!(attachments::get_attachment))
        .routes(routes!(search::search))
        .routes(routes!(sync::push))
        .routes(routes!(sync::pull))
        .split_for_parts();
    router
        // OpenAPI has no words for a socket.
        .route("/v1/sync/ws", get(sync::watch))
        .route("/v1/openapi.json", get(async || Json(api)))
        .merge(pages::router())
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
