//! Sign-in and sign-up, which work only online.

use dorure_domain::{ForgotPassword, LinkToken, SignIn, SignUp, SignedIn, User, Workspace};
use reqwest::Url;

use crate::sync::{Error, Net, server};

/// What an app keeps to open the `Client` of an account. Swift and Kotlin print every field, also
/// the token, so an app must never log it.
// No `Debug`, because of the token.
#[derive(Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Session {
    /// Ready for `Client::open`.
    pub server_url: String,
    pub token: String,
    pub user: User,
}

/// What the link of an invitation says. Swift and Kotlin print every field, also the token, so an
/// app must never log it.
// No `Debug`, because of the token.
#[derive(Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct InvitationLink {
    pub server_url: String,
    pub token: String,
}

/// A URL as a person types it. It gets `https` when there is no scheme.
fn parse(typed: &str) -> Result<Url, Error> {
    let typed = typed.trim();
    if typed.contains("://") {
        server(typed)
    } else {
        server(&format!("https://{typed}"))
    }
}

/// The URL of a server, ready for `Client::open`.
fn normalize(typed: &str) -> Result<String, Error> {
    let mut url = parse(typed)?;
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Reads a link like `https://example.com/invitation#secret`. The server can be under a path.
#[cfg_attr(feature = "uniffi", uniffi::export)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "a binding gives owned values"
)]
pub fn parse_invitation(link: String) -> Result<InvitationLink, Error> {
    parse(&link)
        .ok()
        .and_then(|mut url| {
            let token = url.fragment().filter(|token| !token.is_empty())?.to_owned();
            let path = url.path().strip_suffix("/invitation")?.to_owned();
            url.set_path(&path);
            let server_url = normalize(url.as_str()).ok()?;
            Some(InvitationLink { server_url, token })
        })
        .ok_or_else(|| Error::refused("invalid_link", "this is not the link of an invitation"))
}

/// Starts a session. A wrong password is `Refused` with the code `invalid_credentials`, and an
/// address that is not verified with `email_not_verified`.
///
/// In Kotlin, the work runs on the dispatcher of the caller, so call it on `Dispatchers.IO`.
#[cfg_attr(feature = "uniffi", uniffi::export(async_runtime = "tokio"))]
pub async fn sign_in(
    server_url: String,
    email: String,
    password: String,
    device_name: String,
) -> Result<Session, Error> {
    let server_url = normalize(&server_url)?;
    let body = SignIn {
        email,
        password,
        device_name,
    };
    let net = Net::new(&server_url, None)?;
    let SignedIn { secret, user } = net.post("sign-in", &body).await?;
    Ok(Session {
        server_url,
        token: secret,
        user,
    })
}

/// Creates an account for the address of the invitation. Call `sign_in` with it next. `time_zone` is
/// the one of the device, as for `Client::set_time_zone`.
#[cfg_attr(feature = "uniffi", uniffi::export(async_runtime = "tokio"))]
pub async fn sign_up(
    invitation: InvitationLink,
    display_name: String,
    password: String,
    time_zone: String,
) -> Result<User, Error> {
    let body = SignUp {
        token: invitation.token,
        display_name,
        password,
        time_zone,
    };
    let net = Net::new(&invitation.server_url, None)?;
    net.post("sign-up", &body).await
}

/// Signs in to an account that exists, and joins the workspace of the invitation.
#[cfg_attr(feature = "uniffi", uniffi::export(async_runtime = "tokio"))]
pub async fn join(
    invitation: InvitationLink,
    email: String,
    password: String,
    device_name: String,
) -> Result<Session, Error> {
    let session = sign_in(invitation.server_url, email, password, device_name).await?;
    let net = Net::new(&session.server_url, Some(&session.token))?;
    let body = LinkToken {
        token: invitation.token,
    };
    if let Err(error) = net.post::<Workspace>("accept-invitation", &body).await {
        // Nobody would use this session. The first error is the one that the person can act on.
        let _ = net.sign_out().await;
        return Err(error);
    }
    Ok(session)
}

/// Asks for a mail with a link to choose a new password. It also works for an address without an
/// account, so that nobody learns which ones have one.
#[cfg_attr(feature = "uniffi", uniffi::export(async_runtime = "tokio"))]
pub async fn forgot_password(server_url: String, email: String) -> Result<(), Error> {
    let net = Net::new(&normalize(&server_url)?, None)?;
    net.post("forgot-password", &ForgotPassword { email }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code<T>(result: Result<T, Error>) -> String {
        match result.err() {
            Some(Error::Refused { code, .. }) => code,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_typed_server_becomes_a_url() {
        for (typed, url) in [
            ("dorure.example.com", "https://dorure.example.com"),
            (
                " https://dorure.example.com/ ",
                "https://dorure.example.com",
            ),
            ("https://a.test/x/", "https://a.test/x"),
            ("http://127.0.0.1:3000", "http://127.0.0.1:3000"),
            ("localhost:3000", "https://localhost:3000"),
        ] {
            assert_eq!(normalize(typed), Ok(url.to_owned()), "{typed}");
        }
        for (typed, why) in [
            ("", "http or https"),
            ("ftp://a.test", "http or https"),
            ("https://", "http or https"),
            (
                "https://dorure.example.com@b.test",
                "user name or a password",
            ),
            ("me:secret@a.test", "user name or a password"),
        ] {
            let Err(Error::Refused { code, message }) = normalize(typed) else {
                panic!("{typed}");
            };
            assert_eq!(code, "invalid", "{typed}");
            assert!(message.contains(why), "{typed}: {message}");
        }
    }

    #[test]
    fn a_link_names_its_server() {
        for (link, server_url) in [
            ("https://a.test/x/invitation#abc", "https://a.test/x"),
            (" https://a.test/x/invitation#abc\n", "https://a.test/x"),
            (
                "http://127.0.0.1:3000/invitation#abc",
                "http://127.0.0.1:3000",
            ),
        ] {
            let invitation = parse_invitation(link.into()).ok().unwrap();
            assert_eq!(invitation.server_url, server_url);
            assert_eq!(invitation.token, "abc");
        }
        for link in [
            "",
            "abc",
            "/invitation#abc",
            "ftp://a.test/invitation#abc",
            "https://a.test/invitation",
            "https://a.test/invitation#",
            "https://a.test/reset-password#abc",
            "https://invitation#abc",
            "https://a.test/my-invitation#abc",
            "https://dorure.example.com@b.test/invitation#abc",
        ] {
            assert_eq!(
                code(parse_invitation(link.into())),
                "invalid_link",
                "{link}"
            );
        }
    }
}
