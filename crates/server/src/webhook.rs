//! Signs and sends a webhook, as Standard Webhooks says.

use std::{
    error::Error as StdError,
    fmt::Write as _,
    iter::successors,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::http::header::{CONTENT_TYPE, USER_AGENT};
use base64::{Engine, prelude::BASE64_STANDARD};
use dorure_domain::Attempt;
use hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use reqwest::{
    Client, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use rustls::{ClientConfig, RootCertStore, crypto::ring};
use sha2::Sha256;
use uuid::Uuid;

use crate::{AppState, error::Error};

const TIMEOUT: Duration = Duration::from_secs(10);
/// How much of an answer the log keeps.
const KEPT: usize = 2048;
const PRIVATE: &str = "the webhook leads to a private address, which this server does not allow";

pub fn client(private: bool) -> Client {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    #[expect(
        deprecated,
        reason = "the same provider as in dorure-core and for the mails"
    )]
    let provider = Arc::new(ring::default_provider());
    let tls = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring has these versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    let builder = Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(Policy::none())
        // A proxy would resolve the names itself.
        .no_proxy()
        .timeout(TIMEOUT);
    let builder = if private {
        builder
    } else {
        builder.dns_resolver(Arc::new(PublicOnly))
    };
    builder.build().expect("these settings always work")
}

/// Resolves a name to its public addresses. It is at the moment of the connection, so a name cannot
/// lead elsewhere after a check.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<_> = found.filter(|address| is_public(address.ip())).collect();
            if public.is_empty() {
                return Err(PRIVATE.into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(ip) => {
            let parts = ip.segments();
            // NAT64 and 6to4 hold an IPv4 address.
            let inner = match parts {
                [0x64, 0xff9b, 0, 0, 0, 0, high, low] | [0x2002, high, low, ..] => {
                    let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
                    Some(Ipv4Addr::new(a, b, c, d))
                }
                _ => None,
            };
            // Only 2000::/3 is public.
            inner.map_or(parts[0] & 0xe000 == 0x2000, |ip| is_public(ip.into()))
        }
    }
}

/// An http or https URL. Every member can read it, so it holds no password.
pub fn check_url(url: &str) -> Result<(), Error> {
    Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .filter(|url| url.username().is_empty() && url.password().is_none())
        .map(|_| ())
        .ok_or_else(|| {
            let message = "the webhook needs an http or https URL without a user or a password";
            Error::unprocessable("invalid", message)
        })
}

/// `v1,` and the signature in base64. A secret is `whsec_` and the key in base64.
fn sign(secret: &str, id: &str, timestamp: i64, body: &str) -> String {
    let key = secret.strip_prefix("whsec_").unwrap_or(secret);
    let key = BASE64_STANDARD
        .decode(key)
        .expect("the database makes the secrets");
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).expect("HMAC takes any key");
    mac.update(format!("{id}.{timestamp}.{body}").as_bytes());
    format!("v1,{}", BASE64_STANDARD.encode(mac.finalize().into_bytes()))
}

/// Sends the body once. The bot can check any of the signatures. The second value is true when the
/// bot can have the message although it did not answer.
pub async fn send(
    state: &AppState,
    url: &str,
    secrets: &[String],
    id: Uuid,
    body: String,
    now: Timestamp,
) -> (Attempt, bool) {
    let start = Instant::now();
    let (id, timestamp) = (id.to_string(), now.as_second());
    let signatures: Vec<String> = secrets
        .iter()
        .map(|secret| sign(secret, &id, timestamp, &body))
        .collect();
    let mut unanswered = false;
    let answer = if let Some(error) = refusal(state, url) {
        Err(error)
    } else {
        let request = state
            .webhooks
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .header(USER_AGENT, "Dorure")
            .header("webhook-id", &id)
            .header("webhook-timestamp", timestamp)
            .header("webhook-signature", signatures.join(" "))
            .body(body);
        request.send().await.map_err(|error| {
            unanswered = !error.is_connect();
            cause(&error)
        })
    };
    let (status, error, response) = match answer {
        Ok(mut answer) => {
            let status = answer.status().as_u16();
            let mut kept = Vec::new();
            // The status counts, also when the rest does not arrive.
            while kept.len() < KEPT
                && let Ok(Some(chunk)) = answer.chunk().await
            {
                kept.extend_from_slice(&chunk);
            }
            kept.truncate(KEPT);
            // jsonb refuses NUL.
            let text = String::from_utf8_lossy(&kept).replace('\0', "");
            (Some(status), None, Some(text))
        }
        Err(error) => (None, Some(error), None),
    };
    let attempt = Attempt {
        sent_at: now,
        latency_ms: i64::try_from(start.elapsed().as_millis()).unwrap_or(i64::MAX),
        status,
        error,
        response,
    };
    (attempt, unanswered)
}

/// An address in the URL needs no resolver, so it is checked here.
fn refusal(state: &AppState, url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?.trim_matches(['[', ']']);
    let ip: IpAddr = host.parse().ok()?;
    (!state.config.private_webhooks && !is_public(ip)).then(|| PRIVATE.to_owned())
}

fn cause(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return format!("no answer within {} seconds", TIMEOUT.as_secs());
    }
    let first: &dyn StdError = error;
    let last = successors(Some(first), |&error| error.source()).last();
    let mut text = String::new();
    write!(text, "{}", last.unwrap_or(first)).expect("a String takes any text");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of the Standard Webhooks libraries.
    #[test]
    fn signature() {
        let signature = sign(
            "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw",
            "msg_p5jXN8AQM9LWM0D4loKWxJek",
            1_614_265_330,
            r#"{"test": 2432232314}"#,
        );
        assert_eq!(signature, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
    }

    #[test]
    fn public_addresses() {
        for ip in ["1.1.1.1", "192.0.1.1", "100.128.0.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.17.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:a00:1::",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
