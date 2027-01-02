//! What goes over the network: the push and the pull, and the loop that waits for changes.

use std::{
    collections::BTreeSet,
    error::Error as StdError,
    iter::successors,
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};

use dorure_domain::{HlcTime, Notice, Pulled, Push, PushResult, Pushed, Rejection, SettingsPatch};
use futures_util::{FutureExt, StreamExt};
use reqwest::{
    RequestBuilder, StatusCode, Url,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue},
    redirect::Policy,
};
use rustls::{ClientConfig, RootCertStore, crypto::ring};
use serde::{Serialize, de::DeserializeOwned};
use tokio::{
    net::TcpStream,
    time::{Instant, sleep, timeout, timeout_at},
};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{self, Message, client::IntoClientRequest},
};
use uuid::Uuid;

use super::{Change, Client, Error, lock};

/// The limits of a batch. The server takes 2 MB, but a slow network has to send it in `ANSWER`.
const BATCH: usize = 100;
// ponytail: one long text still goes whole, so 1.5 MB needs 200 kbit/s.
const BATCH_BYTES: usize = 250_000;

const CONNECT: Duration = Duration::from_secs(30);
/// How long a request waits for the next bytes. Sending a whole batch has to fit in it.
const ANSWER: Duration = Duration::from_secs(60);
/// The server sends a ping every 30 seconds.
const SILENCE: Duration = Duration::from_secs(90);

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The server, and the token of the account, or `None` before sign-in. It has no `Debug`, because
/// of the token.
pub(crate) struct Net {
    http: Mutex<reqwest::Client>,
    server: Url,
    authorization: Option<HeaderValue>,
    tls: Arc<ClientConfig>,
}

/// With every cause, because the outer error only says that a request failed.
fn offline(error: &dyn StdError) -> Error {
    let causes = successors(Some(error), |&error| error.source()).map(ToString::to_string);
    Error::Offline {
        message: causes.collect::<Vec<_>>().join(": "),
    }
}

fn lost(error: reqwest::Error) -> Error {
    offline(&error.without_url())
}

fn unreadable(error: &serde_json::Error) -> Error {
    Error::Server {
        message: format!("the answer is not readable: {error}"),
    }
}

/// The error of the server, or `None` when something in front of it answered.
fn refusal(body: &[u8]) -> Option<Rejection> {
    serde_json::from_slice(body).ok()
}

fn unexpected(status: StatusCode) -> String {
    format!("the server answered {status}")
}

fn failure(status: StatusCode, body: &[u8]) -> Error {
    Error::Server {
        message: refusal(body).map_or_else(|| unexpected(status), |refusal| refusal.message),
    }
}

fn http(tls: &ClientConfig) -> Result<reqwest::Client, Error> {
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls.clone())
        // A socket cannot follow one either, and a push would turn into a GET.
        .redirect(Policy::none())
        .connect_timeout(CONNECT)
        .read_timeout(ANSWER)
        .build()
        .map_err(|error| offline(&error))
}

pub(crate) fn server(url: &str) -> Result<Url, Error> {
    let url = Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or_else(|| Error::refused("invalid", "the server needs an http or https URL"))?;
    // A link to `https://known.example@other.example` would hide its host from a person.
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::refused(
            "invalid",
            "the server URL cannot have a user name or a password",
        ));
    }
    Ok(url)
}

fn bearer(token: &str) -> Result<HeaderValue, Error> {
    let mut value = HeaderValue::try_from(format!("Bearer {token}"))
        .map_err(|_| Error::refused("invalid", "this is not a token"))?;
    value.set_sensitive(true);
    Ok(value)
}

impl Net {
    pub fn new(server_url: &str, token: Option<&str>) -> Result<Self, Error> {
        let server = server(server_url)?;
        let authorization = token.map(bearer).transpose()?;
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        // Its own provider and roots, because those of the platform need a setup on Android.
        #[expect(
            deprecated,
            reason = "the provider with post-quantum keys is harder to build for phones"
        )]
        let provider = Arc::new(ring::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| offline(&error))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Self {
            http: Mutex::new(http(&tls)?),
            server,
            authorization,
            tls: Arc::new(tls),
        })
    }

    fn http(&self) -> reqwest::Client {
        lock(&self.http).clone()
    }

    /// Leaves the open connections, which can be dead without a sign.
    fn renew(&self) {
        // The same settings built one before, so it cannot fail.
        if let Ok(http) = http(&self.tls) {
            *lock(&self.http) = http;
        }
    }

    /// The URL of an endpoint, from its path after `v1`. The server can be under a path.
    fn endpoint(&self, segments: [&str; 2]) -> Url {
        let mut url = self.server.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().push("v1").extend(segments);
        }
        url.set_query(None);
        url.set_fragment(None);
        url
    }

    fn socket_url(&self) -> Url {
        let mut url = self.endpoint(["sync", "ws"]);
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        // Both schemes have a host and the same default port, so it cannot fail.
        let _ = url.set_scheme(scheme);
        url
    }

    async fn send(
        &self,
        mut request: RequestBuilder,
    ) -> Result<(StatusCode, impl AsRef<[u8]> + use<>), Error> {
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.clone());
        }
        let response = request.send().await.map_err(lost)?;
        let status = response.status();
        let body = response.bytes().await.map_err(lost)?;
        // Without a token, it is about the password.
        if status == StatusCode::UNAUTHORIZED && self.authorization.is_some() {
            // Something in front of the server can ask for a sign-in of its own.
            let ended = refusal(&body).is_some_and(|refusal| refusal.code == "unauthorized");
            return Err(if ended {
                Error::Unauthorized
            } else {
                failure(status, &body)
            });
        }
        Ok((status, body))
    }

    /// Calls an endpoint of `auth`. An answer without a body is `()`.
    pub async fn post<T: DeserializeOwned>(
        &self,
        name: &str,
        body: &impl Serialize,
    ) -> Result<T, Error> {
        let request = self
            .http()
            .post(self.endpoint(["auth", name]))
            .header(CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(body)?);
        let (status, body) = self.send(request).await?;
        let body = body.as_ref();
        if status.is_success() {
            let body = if body.is_empty() { b"null" } else { body };
            return serde_json::from_slice(body).map_err(|error| unreadable(&error));
        }
        match refusal(body) {
            Some(Rejection { code, message }) if status.is_client_error() => {
                Err(Error::Refused { code, message })
            }
            _ => Err(failure(status, body)),
        }
    }

    pub async fn sign_out(&self) -> Result<(), Error> {
        self.post("sign-out", &()).await
    }

    async fn set_time_zone(&self, time_zone: String) -> Result<(), Error> {
        let patch = SettingsPatch {
            time_zone: Some(time_zone),
        };
        let request = self
            .http()
            .patch(self.endpoint(["me", "settings"]))
            .header(CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(&patch)?);
        let (status, body) = self.send(request).await?;
        // A device can have a zone that the server does not know, such as `GMT+02:30` on Android. The
        // server keeps the last one, because no sync would work when this failed.
        let unknown = refusal(body.as_ref()).is_some_and(|found| found.code == "invalid_time_zone");
        if status.is_success() || unknown {
            Ok(())
        } else {
            Err(failure(status, body.as_ref()))
        }
    }

    /// The inner error says that the server does not take this batch, now or later.
    async fn push(&self, push: &Push) -> Result<Result<Pushed, Rejection>, Error> {
        let request = self
            .http()
            .post(self.endpoint(["sync", "push"]))
            .header(CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(push)?);
        let (status, body) = self.send(request).await?;
        match status {
            StatusCode::OK => serde_json::from_slice(body.as_ref())
                .map(Ok)
                .map_err(|error| unreadable(&error)),
            // A proxy has a limit too, and it stays the same for the next try.
            StatusCode::PAYLOAD_TOO_LARGE => {
                Ok(Err(refusal(body.as_ref()).unwrap_or_else(|| Rejection {
                    code: "too_large".to_owned(),
                    message: unexpected(status),
                })))
            }
            // Only the server itself can refuse an operation for good.
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => refusal(body.as_ref())
                .map(Err)
                .ok_or_else(|| failure(status, body.as_ref())),
            _ => Err(failure(status, body.as_ref())),
        }
    }

    async fn pull(&self, cursor: &str) -> Result<Pulled, Error> {
        let mut url = self.endpoint(["sync", "pull"]);
        url.query_pairs_mut().append_pair("cursor", cursor);
        let (status, body) = self.send(self.http().get(url)).await?;
        if status != StatusCode::OK {
            return Err(failure(status, body.as_ref()));
        }
        serde_json::from_slice(body.as_ref()).map_err(|error| unreadable(&error))
    }

    async fn connect(&self) -> Result<Socket, Error> {
        let url = self.socket_url();
        let mut request = url
            .as_str()
            .into_client_request()
            .map_err(|error| offline(&error))?;
        if let Some(authorization) = &self.authorization {
            let headers = request.headers_mut();
            headers.insert(AUTHORIZATION, authorization.clone());
        }
        let tls = Connector::Rustls(self.tls.clone());
        let connecting = connect_async_tls_with_config(request, None, false, Some(tls));
        match timeout(CONNECT, connecting).await {
            Ok(Ok((socket, _))) => Ok(socket),
            // Also a 401, because its body can be incomplete. The next sync finds out who sent it.
            Ok(Err(error)) => Err(offline(&error)),
            Err(error) => Err(offline(&error)),
        }
    }
}

/// The cursor of a notice, or `None` for the messages that only show life.
fn read(message: Option<Result<Message, tungstenite::Error>>) -> Result<Option<String>, Error> {
    match message {
        Some(Ok(Message::Text(text))) => serde_json::from_str(&text)
            .map(|Notice { cursor }| Some(cursor))
            .map_err(|error| unreadable(&error)),
        Some(Ok(Message::Close(_))) | None => Err(Error::Offline {
            message: "the server closed the socket".to_owned(),
        }),
        Some(Ok(_)) => Ok(None),
        Some(Err(error)) => Err(offline(&error)),
    }
}

/// These need a tokio runtime with its timers and its network, of any kind.
#[cfg_attr(feature = "uniffi", uniffi::export(async_runtime = "tokio"))]
impl Client {
    /// Sends the queue, then fetches what changed. Calls run one after the other. Dropping it is
    /// safe at any point: the next one repeats what was not finished.
    ///
    /// In Kotlin, the work runs on the dispatcher of the caller, so call it on `Dispatchers.IO`.
    pub async fn sync(&self) -> Result<(), Error> {
        let turn = self.turn.lock().await;
        let done = self.exchange().await;
        let (offline, broken) = match &done {
            Ok(()) => (false, false),
            Err(Error::Unauthorized) => return done,
            // The connection works, or nobody knows.
            Err(Error::Storage { .. }) => (self.is_offline(), true),
            Err(_) => (true, self.is_broken()),
        };
        // Still in the turn, so that an older result does not replace a newer one.
        let before = (
            self.offline.swap(offline, Ordering::Relaxed),
            self.broken.swap(broken, Ordering::Relaxed),
        );
        let connection = before != (offline, broken);
        drop(turn);
        self.notify(&Change {
            connection,
            ..Change::default()
        });
        done
    }

    /// Revokes the token on the server. Call `stop` first. The store stays, with the changes that
    /// the server does not have.
    pub async fn sign_out(&self) -> Result<(), Error> {
        self.net.sign_out().await
    }
}

impl Client {
    /// Only the holder of the turn calls it.
    async fn exchange(&self) -> Result<(), Error> {
        // Before the push, because the server uses it for the next occurrence of a closed task.
        let time_zone = lock(&self.time_zone).clone();
        if let Some(name) = time_zone
            && self.store().sent_time_zone()?.as_ref() != Some(&name)
        {
            self.net.set_time_zone(name.clone()).await?;
            self.store().set_sent_time_zone(&name)?;
        }
        self.push().await?;
        let cursor = self.store().cursor()?;
        let start = Instant::now();
        let pulled = self.net.pull(&cursor).await?;
        // The answer took a while to arrive, and an edit made meanwhile must not look older.
        let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or_default() << 16;
        let latest = HlcTime(pulled.time.0.saturating_add(elapsed));
        let change = self.store().apply_pull(&pulled, latest)?;
        self.notify(&change);
        Ok(())
    }

    /// Only the holder of the turn settles, so the queue keeps its first operations meanwhile.
    async fn push(&self) -> Result<(), Error> {
        let client_id = self.store().client_id();
        // How many operations go one by one, because the server refused them together.
        let mut alone: usize = 0;
        loop {
            let limit = if alone > 0 { 1 } else { BATCH };
            let operations = self.store().pending(limit, BATCH_BYTES)?;
            if operations.is_empty() {
                return Ok(());
            }
            let ids: BTreeSet<Uuid> = operations.iter().map(|operation| operation.id).collect();
            let push = Push {
                client_id,
                operations,
            };
            let results = match self.net.push(&push).await? {
                Ok(Pushed { mut results }) => {
                    results.retain(|result| ids.contains(&result.id));
                    results
                }
                Err(_) if ids.len() > 1 => {
                    alone = ids.len();
                    continue;
                }
                Err(rejection) => ids
                    .into_iter()
                    .map(|id| PushResult {
                        id,
                        rejection: Some(rejection.clone()),
                    })
                    .collect(),
            };
            // The same batch would go out again, forever.
            if results.is_empty() {
                return Err(Error::Server {
                    message: "the answer settles nothing".to_owned(),
                });
            }
            let change = self.store().settle(&results)?;
            self.notify(&change);
            alone = alone.saturating_sub(1);
        }
    }

    /// Keeps this device up to date until `stop`, or until the token ends, which is
    /// `Error::Unauthorized`. It syncs at once, after each local change and when the server has
    /// something new, and it tries again after any other error. Dropping it is safe.
    pub fn run(&self) -> impl Future<Output = Result<(), Error>> + Send {
        // Not inside the future, so that a `stop` before its first poll counts.
        let mut stops = self.stops.subscribe();
        async move {
            tokio::select! {
                biased;
                _ = stops.changed() => Ok(()),
                error = self.follow() => Err(error),
            }
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Client {
    /// Whether the last sync failed because of the network or the server. It starts with `false`. An
    /// ended token and a broken store leave it as it is.
    pub fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }

    /// Whether the last sync could not read or write the local store. It starts with `false`. Only a
    /// sync that works clears it.
    pub fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    /// Ends every `run` that was called before, at once. Without one it does nothing: a later `run`
    /// starts as usual.
    pub fn stop(&self) {
        self.stops.send_replace(());
    }

    /// Gives the IANA name of the time zone of the device, such as `Europe/Paris`. Call it after `open`,
    /// and when the app comes to the front. The next sync sends it, once for each new zone. So the
    /// zone of the person follows the device that moved last.
    pub fn set_time_zone(&self, name: String) {
        let changed = lock(&self.time_zone).replace(name.clone()) != Some(name);
        if changed {
            self.writes.notify_one();
        }
    }

    /// Makes `run` start over at once with new connections. Call it when the network is back or
    /// the app comes to the front, because the old ones can be dead without a sign.
    pub fn wake(&self) {
        self.net.renew();
        self.wakes.notify_one();
    }
}

impl Client {
    /// Returns when the token has ended.
    async fn follow(&self) -> Error {
        let mut wait = FIRST_WAIT;
        loop {
            tokio::select! {
                // It never ends without an error.
                failed = self.stay_connected(&mut wait) => {
                    if failed == Err(Error::Unauthorized) {
                        return Error::Unauthorized;
                    }
                }
                () = self.wakes.notified() => {
                    wait = FIRST_WAIT;
                    continue;
                }
            }
            tokio::select! {
                () = sleep(wait) => wait = (wait * 2).min(LONGEST_WAIT),
                () = self.wakes.notified() => wait = FIRST_WAIT,
                () = self.writes.notified() => wait = FIRST_WAIT,
            }
        }
    }

    /// Syncs on every reason to, until something fails. Sets `wait` back once the socket works.
    async fn stay_connected(&self, wait: &mut Duration) -> Result<(), Error> {
        self.sync().await?;
        let mut socket = self.net.connect().await?;
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                message = timeout_at(heard + SILENCE, socket.next()) => {
                    let mut cursor = read(message.map_err(|error| offline(&error))?)?;
                    // A long push of another device gives many notices, and the last one is enough.
                    while let Some(message) = socket.next().now_or_never() {
                        cursor = read(message)?.or(cursor);
                    }
                    heard = Instant::now();
                    *wait = FIRST_WAIT;
                    if cursor.is_none_or(|cursor| self.store().cursor() == Ok(cursor)) {
                        continue;
                    }
                }
                () = self.writes.notified() => {}
            }
            self.sync().await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_can_be_under_a_path() {
        for (server, push, socket) in [
            (
                "https://a.test",
                "https://a.test/v1/sync/push",
                "wss://a.test/v1/sync/ws",
            ),
            (
                "http://a.test:81/",
                "http://a.test:81/v1/sync/push",
                "ws://a.test:81/v1/sync/ws",
            ),
            (
                "https://a.test/x/y/?z#z",
                "https://a.test/x/y/v1/sync/push",
                "wss://a.test/x/y/v1/sync/ws",
            ),
        ] {
            let net = Net::new(server, Some("dct_a")).unwrap();
            assert_eq!(net.endpoint(["sync", "push"]).as_str(), push);
            assert_eq!(net.socket_url().as_str(), socket);
        }
    }

    #[test]
    fn a_wrong_server_or_token_is_refused_without_the_token() {
        for (server, token) in [
            ("a.test", "dct_a"),
            ("ftp://a.test", "dct_a"),
            ("http://a.test", "dct_a\n"),
        ] {
            let Err(error) = Net::new(server, Some(token)) else {
                panic!("{server} {token:?}");
            };
            assert!(matches!(error, Error::Refused { .. }));
            assert!(!format!("{error:?} {error}").contains("dct_a"));
        }
    }
}
