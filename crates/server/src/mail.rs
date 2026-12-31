//! Mails in plain text.

use axum::http::StatusCode;
use lettre::{
    Address, AsyncTransport, Message,
    message::{Mailbox, header::ContentType},
};

use crate::{AppState, auth::secret, error::Error};

/// The address without the spaces around it.
pub fn address(text: &str) -> Result<Address, Error> {
    text.trim()
        .parse()
        .map_err(|_| Error::unprocessable("invalid", "this is not an email address"))
}

/// The URL of a page of the server.
pub fn page(public_url: &str, name: &str) -> String {
    format!("{}/{name}", public_url.trim_end_matches('/'))
}

/// The page that a link opens reads the secret. It is in the fragment, so it reaches no log.
pub fn link(public_url: &str, name: &str, secret: &str) -> String {
    format!("{}#{secret}", page(public_url, name))
}

/// A name for the text of a mail. Line breaks become spaces, so that a name cannot pass for
/// another part of the mail.
pub fn one_line(name: &str) -> String {
    name.replace(
        |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'),
        " ",
    )
}

/// Returns once the mail server took the message. The log has the cause of a failure, and never
/// the body, which can hold a secret.
pub async fn send(state: &AppState, to: &str, subject: &str, body: String) -> Result<(), Error> {
    let failed = |cause: &dyn std::error::Error| {
        tracing::error!("cannot send a mail: {cause}");
        Error::new(
            StatusCode::BAD_GATEWAY,
            "mail_failed",
            "the mail could not be sent",
        )
    };
    let from = state.config.mail_from.clone();
    let id = format!("<{}@{}>", secret(""), from.email.domain());
    let message = Message::builder()
        .from(from)
        .to(Mailbox::new(None, address(to)?))
        .message_id(Some(id))
        .subject(subject)
        // It names the charset. Without it, a mail client garbles the accents in a name.
        .header(ContentType::TEXT_PLAIN)
        .body(body)
        .map_err(|error| failed(&error))?;
    state
        .config
        .smtp
        .send(message)
        .await
        .map_err(|error| failed(&error))?;
    Ok(())
}
