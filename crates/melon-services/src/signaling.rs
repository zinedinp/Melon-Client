//! `MinecraftServicesSignalingService`: the services' push channel, a JSON-RPC 2.0 WebSocket
//! that tells the client about friends' presence and friend list changes (authlib 13.0.85).
//!
//! authlib runs it on a one-thread scheduled executor over `java.net.http`; here one thread
//! ("Signaling") fetches the configuration, holds the WebSocket, pings and reconnects. Its
//! socket reads time out every [`POLL_INTERVAL`] so it sees [`SignalingService::close`] and
//! the ping schedule without other threads touching the socket.
//!
//! authlib goes through an HTTP proxy when it was given one; this always connects directly.

use crate::client::{USER_AGENT, read_json};
use crate::discovery::{Discovery, Service};
use crate::error::HttpError;
use crate::friends::{FriendDto, FriendUpdate, PresenceStatusDto};
use crate::time::parse_instant;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::fmt;
use std::io::{self, ErrorKind};
use std::net::{TcpStream, ToSocketAddrs};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::{HeaderValue, Uri};
use tungstenite::{HandshakeError, Message, WebSocket};
use uuid::Uuid;

/// `TIMEOUT`: for connecting, the configuration request, each send, and a pong.
const TIMEOUT: Duration = Duration::from_secs(15);
/// `INITIAL_RECONNECT_DELAY_MS`.
const INITIAL_RECONNECT_DELAY_MS: u64 = 1000;
/// `MAX_RECONNECT_DELAY_MS`.
const MAX_RECONNECT_DELAY_MS: u64 = 30_000;
/// How long a socket read waits before the thread looks at `close` and the ping schedule again.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// `PONG`.
const PONG: &str = "System_Pong_v1_0";
/// `SignalingMethod.PRESENCE_UPDATED`.
const PRESENCE_UPDATED: &str = "Java_PresenceUpdated_v1_0";
/// `SignalingMethod.FRIENDS_UPDATED`.
const FRIENDS_UPDATED: &str = "Java_FriendsUpdated_v1_0";

/// `ACCESS_TOKEN_HEADER`.
const ACCESS_TOKEN_HEADER: &str = "x-mojangauth";
/// `SESSION_ID_HEADER` (`Session-Id`); the http crate sends header names in lowercase anyway.
const SESSION_ID_HEADER: &str = "session-id";
/// `REQUEST_ID_HEADER` (`Request-Id`).
const REQUEST_ID_HEADER: &str = "request-id";

/// `SignalingException.INVALID_REQUEST`.
const INVALID_REQUEST: i32 = -32600;
/// `SignalingException.METHOD_NOT_FOUND`.
const METHOD_NOT_FOUND: i32 = -32601;
/// `SignalingException.INVALID_PARAMS`.
///
/// authlib also answers `INTERNAL_ERROR` (-32603) when a handler throws something else; the
/// decoders here report every failure as invalid params, so it never comes up.
const INVALID_PARAMS: i32 = -32602;

/// `sendNotification(PING, null)`: the client's `System_Ping_v1_0` notification.
const PING_NOTIFICATION: &str = r#"{"jsonrpc":"2.0","method":"System_Ping_v1_0"}"#;

type Socket = WebSocket<StreamOwned<ClientConnection, TcpStream>>;

/// A `Consumer<PresenceStatusDto>` for `addPresenceListener`.
pub type PresenceListener = Box<dyn Fn(PresenceStatusDto) + Send>;
/// A `Consumer<FriendUpdate>` for `addFriendsListener`.
pub type FriendsListener = Box<dyn Fn(FriendUpdate) + Send>;

/// The service's listeners, fixed at [`SignalingService::start`].
///
/// They run on the signaling thread, after the update was acknowledged; a panicking listener
/// is logged and the others still run (authlib catches a listener's `RuntimeException`).
#[derive(Default)]
pub struct SignalingListeners {
    presence: Vec<PresenceListener>,
    friends: Vec<FriendsListener>,
}

impl fmt::Debug for SignalingListeners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignalingListeners")
            .field("presence", &self.presence.len())
            .field("friends", &self.friends.len())
            .finish()
    }
}

impl SignalingListeners {
    /// No listeners.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `addPresenceListener`: called with each `Java_PresenceUpdated_v1_0` push.
    #[must_use]
    pub fn on_presence(mut self, listener: impl Fn(PresenceStatusDto) + Send + 'static) -> Self {
        self.presence.push(Box::new(listener));
        self
    }

    /// `addFriendsListener`: called with each `Java_FriendsUpdated_v1_0` push.
    #[must_use]
    pub fn on_friends(mut self, listener: impl Fn(FriendUpdate) + Send + 'static) -> Self {
        self.friends.push(Box::new(listener));
        self
    }

    /// `handleUpdate`'s listener loop.
    fn dispatch(&self, update: &Update) {
        match update {
            Update::Presence(presence) => {
                for listener in &self.presence {
                    notify("PresenceUpdated", || listener(presence.clone()));
                }
            }
            Update::Friends(friend) => {
                for listener in &self.friends {
                    notify("FriendsUpdated", || listener(friend.clone()));
                }
            }
        }
    }
}

/// One listener call; a panic is logged, as authlib logs a listener's exception.
fn notify(name: &str, call: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(call)).is_err() {
        melon_base::warn!("Signaling {name} listener failed");
    }
}

/// `MinecraftServicesSignalingService`: the push channel on its own thread.
///
/// Dropping it closes it. Neither waits for the thread: it exits on its own as soon as it
/// notices, within [`POLL_INTERVAL`] while connected and at once while waiting to reconnect;
/// a connection attempt in progress (at most a 15 s timeout) finishes first, then nothing
/// more reaches the listeners.
pub struct SignalingService {
    shared: Arc<Shared>,
}

impl fmt::Debug for SignalingService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignalingService")
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}

impl SignalingService {
    /// `MinecraftServicesDiscoveryService.createSignalingService`, the listeners, then `start`.
    ///
    /// The thread fetches `signaling/getConfiguration`, opens `signaling/connect` and keeps
    /// reconnecting (1 s doubling to 30 s, jittered) until closed or until the services answer
    /// 401, which ends it for good. `Session-Id` and `Request-Id` are fixed for its lifetime.
    ///
    /// # Errors
    ///
    /// When the thread can't be spawned.
    pub fn start(
        access_token: impl Into<String>,
        discovery: Arc<Discovery>,
        listeners: SignalingListeners,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = Worker {
            shared: Arc::clone(&shared),
            access_token: access_token.into(),
            session_id: Uuid::new_v4().to_string(),
            request_id: Uuid::new_v4().to_string(),
            discovery,
            listeners,
        };
        thread::Builder::new()
            .name("Signaling".to_owned())
            .spawn(move || worker.run())?;
        Ok(Self { shared })
    }

    /// `close`: stops pinging and reconnecting, drops the connection (`abort`, no close frame)
    /// and the listeners. Idempotent.
    pub fn close(&self) {
        self.shared.close();
    }

    /// Whether [`SignalingService::close`] was called.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }
}

impl Drop for SignalingService {
    fn drop(&mut self) {
        self.close();
    }
}

/// `closed`, and what wakes the thread when it changes.
#[derive(Default)]
struct Shared {
    closed: Mutex<bool>,
    wake: Condvar,
}

impl Shared {
    fn is_closed(&self) -> bool {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        *self.closed.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }

    /// Waits `duration` or until closed; whether it is closed.
    fn sleep(&self, duration: Duration) -> bool {
        let closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        let (closed, _) = self
            .wake
            .wait_timeout_while(closed, duration, |closed| !*closed)
            .unwrap_or_else(PoisonError::into_inner);
        *closed
    }
}

/// Why a connection attempt ended (`connectionFailed`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    /// HTTP 401 from the configuration or the WebSocket handshake (`authenticationRejected`).
    Unauthorized(String),
    /// Closed meanwhile.
    Closed,
    /// Anything else; worth another try.
    Failed(String),
}

/// `MinecraftServicesSignalingService.Configuration`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Configuration {
    connect_uri: Uri,
    ping_interval: Duration,
}

/// `ConfigurationResponse`.
#[derive(Deserialize)]
struct ConfigurationResponse {
    #[serde(default)]
    result: Option<ConfigurationResult>,
}

/// `ConfigurationResult`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigurationResult {
    #[serde(default)]
    signaling_uri: Option<String>,
    #[serde(default)]
    ping_frequency: Option<String>,
}

/// The `fetchConfiguration` body read: `{"result":{"signalingUri":..,"pingFrequency":"HH:MM:SS"}}`,
/// the connect URI built from the discovery `signaling/connect` template.
fn parse_configuration(body: &str, connect_template: &str) -> Result<Configuration, String> {
    let result = read_json::<ConfigurationResponse>(body)
        .map_err(|error| error.to_string())?
        .and_then(|response| response.result)
        .ok_or("Signaling configuration is missing result")?;
    let (Some(signaling_uri), Some(ping_frequency)) = (result.signaling_uri, result.ping_frequency)
    else {
        return Err("Signaling configuration is missing signalingUri or pingFrequency".to_owned());
    };
    let seconds = parse_local_time(&ping_frequency)
        .ok_or_else(|| format!("Malformed signaling pingFrequency {ping_frequency}"))?;
    if seconds == 0 {
        return Err("Signaling pingFrequency must be at least one second".to_owned());
    }
    Ok(Configuration {
        connect_uri: connect_uri(connect_template, &signaling_uri)?,
        ping_interval: Duration::from_secs(u64::from(seconds)),
    })
}

/// `LocalTime.parse(text).toSecondOfDay()`: `HH:mm[:ss[.fraction]]` (`ISO_LOCAL_TIME`), the
/// fraction dropped.
fn parse_local_time(text: &str) -> Option<u32> {
    fn field(part: &str, max: u32) -> Option<u32> {
        if part.len() != 2 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse().ok().filter(|&value| value <= max)
    }
    let (time, fraction) = match text.split_once('.') {
        Some((time, fraction)) => (time, Some(fraction)),
        None => (text, None),
    };
    if let Some(fraction) = fraction
        && (fraction.is_empty()
            || fraction.len() > 9
            || !fraction.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let mut parts = time.split(':');
    let hour = field(parts.next()?, 23)?;
    let minute = field(parts.next()?, 59)?;
    let second = match parts.next() {
        Some(part) => field(part, 59)?,
        // A fraction needs seconds.
        None if fraction.is_some() => return None,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(hour * 3600 + minute * 60 + second)
}

/// `{signalingUri}` in the `signaling/connect` template replaced; only `wss` is accepted.
fn connect_uri(template: &str, signaling_uri: &str) -> Result<Uri, String> {
    let text = template.replace("{signalingUri}", signaling_uri);
    let uri = text
        .parse::<Uri>()
        .map_err(|error| format!("Malformed signaling URI {text}: {error}"))?;
    if !uri
        .scheme_str()
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("wss"))
    {
        return Err("Signaling configuration must provide a secure WebSocket URI".to_owned());
    }
    if uri.host().is_none_or(str::is_empty) {
        return Err(format!("Signaling URI {text} has no host"));
    }
    Ok(uri)
}

/// `onDisconnected`'s reconnect delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Backoff {
    delay_ms: u64,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            delay_ms: INITIAL_RECONNECT_DELAY_MS,
        }
    }
}

impl Backoff {
    /// `onConnected`: back to 1 s.
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// A delay in `[delay / 2, delay]` picked by `roll` (uniformly random), then the delay
    /// doubles up to 30 s.
    fn next(&mut self, roll: u64) -> Duration {
        let low = self.delay_ms / 2;
        let delay = low + roll % (self.delay_ms - low + 1);
        self.delay_ms = (self.delay_ms * 2).min(MAX_RECONNECT_DELAY_MS);
        Duration::from_millis(delay)
    }
}

/// A random `u64` for [`Backoff::next`]: a v4 UUID's low half (62 random bits, plenty for a
/// delay of at most 30 001 values).
fn random_roll() -> u64 {
    Uuid::new_v4().as_u64_pair().1
}

/// The ping task and the pong timeout (`scheduleWithFixedDelay(ping, 0, pingInterval)`,
/// `pongTimeout`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Heartbeat {
    interval: Duration,
    next_ping: Instant,
    pong_deadline: Option<Instant>,
}

/// What [`Heartbeat::poll`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Beat {
    Idle,
    /// Send a ping now.
    Ping,
    /// `onPongTimeout`: close the connection.
    TimedOut,
}

impl Heartbeat {
    /// Connected at `now`: the first ping is due at once.
    fn new(now: Instant, interval: Duration) -> Self {
        Self {
            interval,
            next_ping: now,
            pong_deadline: None,
        }
    }

    /// `ping` (skipped while a pong is awaited) and `onPongTimeout`.
    fn poll(&mut self, now: Instant) -> Beat {
        if self.pong_deadline.is_some_and(|deadline| now >= deadline) {
            return Beat::TimedOut;
        }
        if now >= self.next_ping {
            self.next_ping = now + self.interval;
            if self.pong_deadline.is_none() {
                self.pong_deadline = Some(now + TIMEOUT);
                return Beat::Ping;
            }
        }
        Beat::Idle
    }

    /// `cancelPongTimeout`.
    fn pong(&mut self) {
        self.pong_deadline = None;
    }
}

/// A decoded push for the listeners.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Update {
    Presence(PresenceStatusDto),
    Friends(FriendUpdate),
}

/// What one inbound text message asks of the connection
/// (`SignalingJsonRpcClient.receiveText` through `handleMethod`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Handled {
    /// Responses to send, in order.
    replies: Vec<String>,
    /// A pong arrived (`cancelPongTimeout`).
    pong: bool,
    /// The update for the listeners, after the replies.
    update: Option<Update>,
}

/// `SignalingException`: a JSON-RPC error to answer with.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RpcError {
    code: i32,
    message: String,
    /// What went wrong, for the log only.
    cause: Option<String>,
}

impl RpcError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            cause: None,
        }
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON-RPC error {}: {}", self.code, self.message)?;
        match &self.cause {
            Some(cause) => write!(f, " ({cause})"),
            None => Ok(()),
        }
    }
}

/// `sendResponse(id, new JsonObject())`.
fn result_response(id: &Value) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{}}}}"#)
}

/// `sendError`.
fn error_response(id: &Value, error: &RpcError) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{},"message":{}}}}}"#,
        error.code,
        Value::from(error.message.as_str())
    )
}

/// `SignalingJsonRpcClient.requiredString`.
fn required_string<'a>(object: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    object
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Expected string {name}"))
}

/// One inbound text message (`receiveText` + `handleMessage` + `handleMethod`).
///
/// # Errors
///
/// When the message isn't a JSON-RPC 2.0 object (or its `method` isn't a string): authlib then
/// fails the connection.
fn handle_message(text: &str) -> Result<Handled, String> {
    let value = serde_json::from_str::<Value>(text).map_err(|error| error.to_string())?;
    let Value::Object(message) = value else {
        return Err("Expected a JSON-RPC object".to_owned());
    };
    if required_string(&message, "jsonrpc")? != "2.0" {
        return Err("Unsupported JSON-RPC version".to_owned());
    }
    let mut handled = Handled::default();
    let id = message.get("id");
    if !id.is_none_or(|id| matches!(id, Value::Null | Value::String(_) | Value::Number(_))) {
        melon_base::warn!("Invalid JSON-RPC request id");
        handled.replies.push(error_response(
            &Value::Null,
            &RpcError::new(INVALID_REQUEST, "Invalid Request"),
        ));
        return Ok(handled);
    }
    // The id to answer; a request without one (or with a null one) is a notification.
    let reply_id = id.filter(|id| !id.is_null());
    let method = if message.contains_key("method") {
        Some(required_string(&message, "method")?)
    } else {
        None
    };
    let has_result = message.contains_key("result");
    let has_error = message.contains_key("error");
    match method {
        Some(method) if !has_result && !has_error => {
            let params = message.get("params");
            if params.is_some_and(|params| !params.is_object() && !params.is_array()) {
                melon_base::warn!("Invalid JSON-RPC params for {method}");
                if let Some(id) = reply_id {
                    let error = RpcError::new(INVALID_PARAMS, "Invalid params");
                    handled.replies.push(error_response(id, &error));
                }
            } else {
                handle_method(&mut handled, reply_id, method, params);
            }
        }
        None if has_result != has_error => {
            let id = id.unwrap_or(&Value::Null);
            melon_base::warn!("Ignoring unsolicited JSON-RPC response id={id}");
        }
        _ => {
            melon_base::warn!("Invalid JSON-RPC envelope: {text}");
            if let (Some(_), Some(id)) = (method, id) {
                let error = RpcError::new(INVALID_REQUEST, "Invalid Request");
                handled.replies.push(error_response(id, &error));
            }
        }
    }
    Ok(handled)
}

/// `MinecraftServicesSignalingService.handleMethod` + `reply`.
fn handle_method(handled: &mut Handled, id: Option<&Value>, method: &str, params: Option<&Value>) {
    let result = match method {
        PONG => {
            handled.pong = true;
            Ok(None)
        }
        PRESENCE_UPDATED => decode_params(params, "PresenceUpdated", decode_presence)
            .map(|presence| Some(Update::Presence(presence))),
        FRIENDS_UPDATED => decode_params(params, "FriendsUpdated", decode_friend)
            .map(|friend| Some(Update::Friends(friend))),
        _ => Err(RpcError::new(METHOD_NOT_FOUND, "Method not found")),
    };
    match result {
        Ok(update) => {
            if let Some(id) = id {
                handled.replies.push(result_response(id));
            }
            handled.update = update;
        }
        Err(error) => {
            melon_base::warn!("Signaling method {method} failed: {error}");
            if let Some(id) = id {
                handled.replies.push(error_response(id, &error));
            }
        }
    }
}

/// `SignalingMethod.parse`: params are an object, or an array whose first element is one.
fn decode_params<T>(
    params: Option<&Value>,
    name: &str,
    decoder: fn(&Map<String, Value>) -> Result<T, String>,
) -> Result<T, RpcError> {
    let value = match params {
        Some(Value::Array(items)) if !items.is_empty() => items.first(),
        other => other,
    };
    let parsed = match value {
        Some(Value::Object(object)) => decoder(object),
        _ => Err(format!(
            "Expected {name} params to be an object or an array starting with an object"
        )),
    };
    parsed.map_err(|cause| RpcError {
        code: INVALID_PARAMS,
        message: format!("Invalid {name} params"),
        cause: Some(cause),
    })
}

/// `SignalingMethod.PRESENCE_UPDATED`'s decoder: every field is required.
fn decode_presence(object: &Map<String, Value>) -> Result<PresenceStatusDto, String> {
    let last_updated = required_string(object, "lastUpdated")?;
    Ok(PresenceStatusDto {
        profile_id: parse_uuid(object.get("profileId"))?,
        pmid: Some(parse_uuid(object.get("pmid"))?),
        status: Some(parse_enum(required_string(object, "status")?)?),
        last_updated: Some(
            parse_instant(last_updated)
                .ok_or_else(|| format!("Malformed ISO instant {last_updated}"))?,
        ),
    })
}

/// `SignalingMethod.FRIENDS_UPDATED`'s decoder.
fn decode_friend(object: &Map<String, Value>) -> Result<FriendUpdate, String> {
    Ok(FriendUpdate {
        friend: FriendDto {
            profile_id: parse_uuid(object.get("profileId"))?,
            name: required_string(object, "name")?.to_owned(),
        },
        update_type: parse_enum(required_string(object, "updateType")?)?,
    })
}

/// `Enum.valueOf`: the exact constant name.
fn parse_enum<T: DeserializeOwned>(name: &str) -> Result<T, String> {
    serde_json::from_value(Value::from(name)).map_err(|error| error.to_string())
}

/// `SignalingMethod.uuid`: a dashed or undashed string (`UndashedUuid.fromStringLenient`), or
/// four ints, most significant first.
fn parse_uuid(value: Option<&Value>) -> Result<Uuid, String> {
    match value {
        Some(Value::String(text)) => Uuid::parse_str(text).map_err(|error| error.to_string()),
        Some(Value::Array(parts)) if parts.len() == 4 => {
            let mut words = [0_u64; 4];
            for (word, part) in words.iter_mut().zip(parts) {
                *word = u64::from(uuid_part(part)?.cast_unsigned());
            }
            Ok(Uuid::from_u64_pair(
                words[0] << 32 | words[1],
                words[2] << 32 | words[3],
            ))
        }
        _ => Err("Expected UUID string or four integers".to_owned()),
    }
}

/// One of the four ints: `getAsBigDecimal().intValueExact()`, so `1.0` is 1 but `1.5` fails.
fn uuid_part(value: &Value) -> Result<i32, String> {
    let Value::Number(number) = value else {
        return Err("Expected integer UUID part".to_owned());
    };
    let whole = number
        .as_i64()
        .and_then(|whole| i32::try_from(whole).ok())
        .or_else(|| number.as_f64().and_then(whole_int));
    whole.ok_or_else(|| format!("UUID part {number} is not an int"))
}

/// `float` as an int when it is a whole number in the int range.
#[expect(
    clippy::cast_possible_truncation,
    reason = "whole and within the int range, checked first"
)]
fn whole_int(float: f64) -> Option<i32> {
    (float.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&float))
        .then_some(float as i32)
}

/// The thread's side.
struct Worker {
    shared: Arc<Shared>,
    access_token: String,
    session_id: String,
    request_id: String,
    discovery: Arc<Discovery>,
    listeners: SignalingListeners,
}

impl Worker {
    /// `connect` → `onConnected` → `onDisconnected` → reconnect, until closed or rejected.
    fn run(self) {
        let mut backoff = Backoff::default();
        while !self.shared.is_closed() {
            match self.connect() {
                Ok((socket, ping_interval)) => {
                    melon_base::info!("Signaling connected");
                    backoff.reset();
                    self.session(socket, ping_interval);
                }
                Err(Failure::Closed) => return,
                Err(Failure::Unauthorized(message)) => {
                    melon_base::warn!(
                        "Signaling authentication rejected; reconnect disabled for this service: {message}"
                    );
                    return;
                }
                Err(Failure::Failed(message)) => {
                    melon_base::warn!("Signaling connection failed: {message}");
                }
            }
            if self.shared.is_closed() {
                return;
            }
            let delay = backoff.next(random_roll());
            melon_base::info!("Signaling reconnecting in {} ms", delay.as_millis());
            if self.shared.sleep(delay) {
                return;
            }
        }
    }

    /// `fetchConfiguration` + `connectSocket`.
    fn connect(&self) -> Result<(Socket, Duration), Failure> {
        let configuration = self.fetch_configuration()?;
        if self.shared.is_closed() {
            return Err(Failure::Closed);
        }
        let socket = self.open_socket(&configuration.connect_uri)?;
        if self.shared.is_closed() {
            return Err(Failure::Closed);
        }
        Ok((socket, configuration.ping_interval))
    }

    /// `fetchConfiguration`: GET `signaling/getConfiguration`.
    fn fetch_configuration(&self) -> Result<Configuration, Failure> {
        let unavailable = |error: crate::error::ClientError| Failure::Failed(error.to_string());
        let url = self
            .discovery
            .url(Service::Signaling, "getConfiguration")
            .map_err(unavailable)?;
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .timeout_connect(Some(TIMEOUT))
            .timeout_global(Some(TIMEOUT))
            .user_agent(USER_AGENT)
            .build();
        let mut response = ureq::Agent::new_with_config(config)
            .get(url)
            .header(ACCESS_TOKEN_HEADER, &self.access_token)
            .header(SESSION_ID_HEADER, &self.session_id)
            .header(REQUEST_ID_HEADER, &self.request_id)
            .call()
            .map_err(|error| Failure::Failed(format!("Failed to GET {url} due to {error}")))?;
        let status = response.status().as_u16();
        if status == HttpError::UNAUTHORIZED {
            return Err(Failure::Unauthorized(
                "Signaling configuration returned HTTP 401".to_owned(),
            ));
        }
        if status != 200 {
            return Err(Failure::Failed(format!(
                "Signaling configuration returned HTTP {status}"
            )));
        }
        let body = response.body_mut().read_to_string().map_err(|error| {
            Failure::Failed(format!("Failed to read from {url} due to {error}"))
        })?;
        let template = self
            .discovery
            .url(Service::Signaling, "connect")
            .map_err(unavailable)?;
        parse_configuration(&body, template).map_err(Failure::Failed)
    }

    /// `connectSocket`: TLS over a direct TCP connection, then the WebSocket handshake.
    fn open_socket(&self, uri: &Uri) -> Result<Socket, Failure> {
        let failed = |what: &str, error: &dyn fmt::Display| {
            Failure::Failed(format!("Signaling {what} failed: {error}"))
        };
        let host = uri
            .host()
            .map(|host| host.trim_start_matches('[').trim_end_matches(']'))
            .ok_or_else(|| Failure::Failed(format!("Signaling URI {uri} has no host")))?;
        let port = uri.port_u16().unwrap_or(443);
        let tcp = connect_tcp(host, port)?;
        tcp.set_read_timeout(Some(TIMEOUT))
            .and_then(|()| tcp.set_write_timeout(Some(TIMEOUT)))
            .and_then(|()| tcp.set_nodelay(true))
            .map_err(|error| failed("socket setup", &error))?;
        let name =
            ServerName::try_from(host.to_owned()).map_err(|error| failed("server name", &error))?;
        let tls = ClientConnection::new(tls_config().map_err(|error| failed("TLS", &error))?, name)
            .map_err(|error| failed("TLS", &error))?;
        let mut request = uri
            .into_client_request()
            .map_err(|error| failed("WebSocket request", &error))?;
        let headers = request.headers_mut();
        for (name, value) in [
            (ACCESS_TOKEN_HEADER, self.access_token.as_str()),
            (SESSION_ID_HEADER, self.session_id.as_str()),
            (REQUEST_ID_HEADER, self.request_id.as_str()),
            ("user-agent", USER_AGENT),
        ] {
            let value =
                HeaderValue::from_str(value).map_err(|error| failed("WebSocket header", &error))?;
            headers.insert(name, value);
        }
        match tungstenite::client::client(request, StreamOwned::new(tls, tcp)) {
            Ok((socket, _)) => {
                socket
                    .get_ref()
                    .sock
                    .set_read_timeout(Some(POLL_INTERVAL))
                    .map_err(|error| failed("socket setup", &error))?;
                Ok(socket)
            }
            Err(HandshakeError::Failure(tungstenite::Error::Http(response)))
                if response.status().as_u16() == HttpError::UNAUTHORIZED =>
            {
                Err(Failure::Unauthorized(
                    "Signaling WebSocket handshake returned HTTP 401".to_owned(),
                ))
            }
            Err(HandshakeError::Failure(error)) => Err(failed("WebSocket handshake", &error)),
            // A read timed out (a blocking socket's timeout reads as "would block").
            Err(HandshakeError::Interrupted(_)) => Err(Failure::Failed(
                "Signaling WebSocket handshake timed out".to_owned(),
            )),
        }
    }

    /// The connected socket until it drops (`SignalingJsonRpcClient` with the ping task).
    fn session(&self, mut socket: Socket, ping_interval: Duration) {
        let mut heartbeat = Heartbeat::new(Instant::now(), ping_interval);
        loop {
            if self.shared.is_closed() {
                return;
            }
            match heartbeat.poll(Instant::now()) {
                Beat::Idle => {}
                Beat::Ping => {
                    if let Err(error) = socket.send(Message::text(PING_NOTIFICATION)) {
                        melon_base::warn!("JSON-RPC send failed: {error}");
                        return;
                    }
                }
                Beat::TimedOut => {
                    melon_base::warn!(
                        "Signaling pong timed out after {} seconds",
                        TIMEOUT.as_secs()
                    );
                    return;
                }
            }
            let text = match socket.read() {
                Ok(Message::Text(text)) => text,
                Ok(Message::Close(frame)) => {
                    match frame {
                        Some(frame) => melon_base::info!(
                            "JSON-RPC WebSocket disconnected ({}): {}",
                            u16::from(frame.code),
                            frame.reason.as_str()
                        ),
                        None => melon_base::info!("JSON-RPC WebSocket disconnected"),
                    }
                    return;
                }
                // Binary messages are ignored, as `Listener.onBinary`; tungstenite answers pings.
                Ok(_) => continue,
                Err(tungstenite::Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue;
                }
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                    melon_base::info!("JSON-RPC WebSocket disconnected");
                    return;
                }
                Err(error) => {
                    melon_base::warn!("JSON-RPC WebSocket failed: {error}");
                    return;
                }
            };
            let handled = match handle_message(text.as_str()) {
                Ok(handled) => handled,
                Err(error) => {
                    melon_base::warn!("Invalid JSON-RPC message: {error}");
                    return;
                }
            };
            if handled.pong {
                heartbeat.pong();
            }
            for reply in handled.replies {
                if let Err(error) = socket.send(Message::text(reply)) {
                    melon_base::warn!("JSON-RPC send failed: {error}");
                    return;
                }
            }
            if let Some(update) = handled.update
                && !self.shared.is_closed()
            {
                self.listeners.dispatch(&update);
            }
        }
    }
}

/// A direct TCP connection to the first address of `host` that answers within the timeout.
fn connect_tcp(host: &str, port: u16) -> Result<TcpStream, Failure> {
    let failed = |error: &io::Error| {
        Failure::Failed(format!("Failed to connect to {host}:{port} due to {error}"))
    };
    let mut last = io::Error::new(ErrorKind::NotFound, "no address");
    for address in (host, port)
        .to_socket_addrs()
        .map_err(|error| failed(&error))?
    {
        match TcpStream::connect_timeout(&address, TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(failed(&last))
}

/// ureq's TLS setup: aws-lc-rs and the webpki roots.
fn tls_config() -> Result<Arc<ClientConfig>, rustls::Error> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::{FriendUpdateType, PresenceStatus};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::UNIX_EPOCH;

    const TEMPLATE: &str = "{signalingUri}/ws/v1.0/messaging/connect/java";
    const NOTCH: &str = "069a79f444e94726a5befca90e38aaf5";
    const JEB: &str = "853c80ef-3c37-49fd-aa49-938b674adae6";

    fn handled(text: &str) -> Handled {
        handle_message(text).unwrap()
    }

    #[test]
    fn local_time() {
        assert_eq!(parse_local_time("00:00:30"), Some(30));
        assert_eq!(parse_local_time("00:01:00"), Some(60));
        assert_eq!(parse_local_time("01:02:03"), Some(3723));
        assert_eq!(parse_local_time("23:59:59"), Some(86_399));
        assert_eq!(parse_local_time("00:05"), Some(300));
        assert_eq!(parse_local_time("00:00:30.5"), Some(30));
        assert_eq!(parse_local_time("00:00:30.123456789"), Some(30));
        assert_eq!(parse_local_time("00:00:00"), Some(0));
        for bad in [
            "",
            "30",
            "0:00:30",
            "00:0:30",
            "24:00:00",
            "00:60:00",
            "00:00:60",
            "00:00:30.",
            "00:00:30.1234567890",
            "00:05.5",
            "00:00:30:00",
            "+0:00:30",
            "PT30S",
        ] {
            assert_eq!(parse_local_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn configuration() {
        let configuration = parse_configuration(
            r#"{"result":{"signalingUri":"wss://signal.example","pingFrequency":"00:00:30"}}"#,
            TEMPLATE,
        )
        .unwrap();
        assert_eq!(
            configuration.connect_uri.to_string(),
            "wss://signal.example/ws/v1.0/messaging/connect/java"
        );
        assert_eq!(configuration.ping_interval, Duration::from_secs(30));

        for (body, error) in [
            ("", "Signaling configuration is missing result"),
            ("null", "Signaling configuration is missing result"),
            ("{}", "Signaling configuration is missing result"),
            (
                r#"{"result":{"signalingUri":"wss://signal.example"}}"#,
                "Signaling configuration is missing signalingUri or pingFrequency",
            ),
            (
                r#"{"result":{"signalingUri":null,"pingFrequency":"00:00:30"}}"#,
                "Signaling configuration is missing signalingUri or pingFrequency",
            ),
            (
                r#"{"result":{"signalingUri":"wss://signal.example","pingFrequency":"00:00:00"}}"#,
                "Signaling pingFrequency must be at least one second",
            ),
            (
                r#"{"result":{"signalingUri":"wss://signal.example","pingFrequency":"30"}}"#,
                "Malformed signaling pingFrequency 30",
            ),
            (
                r#"{"result":{"signalingUri":"https://signal.example","pingFrequency":"00:00:30"}}"#,
                "Signaling configuration must provide a secure WebSocket URI",
            ),
        ] {
            assert_eq!(
                parse_configuration(body, TEMPLATE).unwrap_err(),
                error,
                "{body}"
            );
        }
        assert!(parse_configuration("{", TEMPLATE).is_err());
    }

    #[test]
    fn connect_uris() {
        let uri = connect_uri(TEMPLATE, "WSS://signal.example:8443").unwrap();
        assert_eq!(uri.host(), Some("signal.example"));
        assert_eq!(uri.port_u16(), Some(8443));
        assert_eq!(uri.path(), "/ws/v1.0/messaging/connect/java");
        assert!(connect_uri(TEMPLATE, "ws://signal.example").is_err());
        assert!(connect_uri(TEMPLATE, "signal.example").is_err());
        assert!(connect_uri(TEMPLATE, "wss://bad host").is_err());
        // Without the placeholder the template is the URI.
        assert_eq!(
            connect_uri("wss://fixed.example/ws", "ignored")
                .unwrap()
                .to_string(),
            "wss://fixed.example/ws"
        );
    }

    #[test]
    fn uuids() {
        let notch = Uuid::parse_str(NOTCH).unwrap();
        let jeb = Uuid::parse_str(JEB).unwrap();
        assert_eq!(parse_uuid(Some(&Value::from(NOTCH))), Ok(notch));
        assert_eq!(parse_uuid(Some(&Value::from(JEB))), Ok(jeb));
        // 853c80ef-3c37-49fd-aa49-938b674adae6 as Java's int-array form (signed ints).
        let ints =
            serde_json::json!([-2_059_632_401, 1_010_256_381, -1_438_018_677, 1_732_958_950]);
        assert_eq!(parse_uuid(Some(&ints)), Ok(jeb));
        let floats = serde_json::json!([0.0, 0, 1.0, 2]);
        assert_eq!(
            parse_uuid(Some(&floats)),
            Ok(Uuid::from_u64_pair(0, 1 << 32 | 2))
        );
        for bad in [
            serde_json::json!(null),
            serde_json::json!(42),
            serde_json::json!("not-a-uuid"),
            serde_json::json!([1, 2, 3]),
            serde_json::json!([1, 2, 3, 4, 5]),
            serde_json::json!([1, 2, 3, 1.5]),
            serde_json::json!([1, 2, 3, 2_147_483_648_i64]),
            serde_json::json!([1, 2, 3, "4"]),
        ] {
            assert!(parse_uuid(Some(&bad)).is_err(), "{bad}");
        }
        assert!(parse_uuid(None).is_err());
    }

    #[test]
    fn backoff() {
        let mut backoff = Backoff::default();
        // The lowest rolls: half of 1, 2, 4, 8, 16 s, then of 30 s.
        let lowest: Vec<u64> = (0..7)
            .map(|_| u64::try_from(backoff.next(0).as_millis()).unwrap())
            .collect();
        assert_eq!(lowest, [500, 1000, 2000, 4000, 8000, 15_000, 15_000]);
        backoff.reset();
        assert_eq!(backoff, Backoff::default());
        // The highest: the full delay.
        assert_eq!(backoff.next(500), Duration::from_millis(1000));
        assert_eq!(backoff.next(1000), Duration::from_millis(2000));
        assert_eq!(backoff.next(2001), Duration::from_millis(2000));
        for _ in 0..100 {
            let mut backoff = Backoff {
                delay_ms: MAX_RECONNECT_DELAY_MS,
            };
            let delay = backoff.next(random_roll());
            assert!((15_000..=30_000).contains(&delay.as_millis()), "{delay:?}");
        }
    }

    #[test]
    fn heartbeat() {
        let start = Instant::now();
        let interval = Duration::from_secs(30);
        let mut heartbeat = Heartbeat::new(start, interval);
        assert_eq!(heartbeat.poll(start), Beat::Ping);
        assert_eq!(heartbeat.poll(start + Duration::from_secs(1)), Beat::Idle);
        heartbeat.pong();
        assert_eq!(heartbeat.poll(start + Duration::from_secs(29)), Beat::Idle);
        assert_eq!(heartbeat.poll(start + interval), Beat::Ping);
        // No pong: the timeout fires 15 s after that ping.
        assert_eq!(heartbeat.poll(start + Duration::from_secs(44)), Beat::Idle);
        assert_eq!(
            heartbeat.poll(start + Duration::from_secs(45)),
            Beat::TimedOut
        );

        // A ping interval shorter than the timeout skips pings while one is unanswered.
        let mut heartbeat = Heartbeat::new(start, Duration::from_secs(5));
        assert_eq!(heartbeat.poll(start), Beat::Ping);
        assert_eq!(heartbeat.poll(start + Duration::from_secs(5)), Beat::Idle);
        heartbeat.pong();
        assert_eq!(heartbeat.poll(start + Duration::from_secs(6)), Beat::Idle);
        assert_eq!(heartbeat.poll(start + Duration::from_secs(10)), Beat::Ping);
    }

    #[test]
    fn pong() {
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","method":"System_Pong_v1_0"}"#),
            Handled {
                pong: true,
                ..Handled::default()
            }
        );
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","id":7,"method":"System_Pong_v1_0","params":{}}"#),
            Handled {
                replies: vec![r#"{"jsonrpc":"2.0","id":7,"result":{}}"#.to_owned()],
                pong: true,
                update: None,
            }
        );
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","id":null,"method":"System_Pong_v1_0"}"#),
            Handled {
                pong: true,
                ..Handled::default()
            }
        );
    }

    #[test]
    fn presence_updated() {
        let expected = Update::Presence(PresenceStatusDto {
            profile_id: Uuid::parse_str(NOTCH).unwrap(),
            pmid: Some(Uuid::parse_str(JEB).unwrap()),
            status: Some(PresenceStatus::PlayingServer),
            last_updated: Some(UNIX_EPOCH + Duration::new(1_796_637_600, 0)),
        });
        let object = format!(
            r#"{{"profileId":"{NOTCH}","pmid":"{JEB}","status":"PLAYING_SERVER","lastUpdated":"2026-12-07T10:00:00Z"}}"#
        );
        let by_object = handled(&format!(
            r#"{{"jsonrpc":"2.0","id":"a\"b","method":"Java_PresenceUpdated_v1_0","params":{object}}}"#
        ));
        assert_eq!(
            by_object,
            Handled {
                replies: vec![r#"{"jsonrpc":"2.0","id":"a\"b","result":{}}"#.to_owned()],
                pong: false,
                update: Some(expected.clone()),
            }
        );
        let by_array = handled(&format!(
            r#"{{"jsonrpc":"2.0","method":"Java_PresenceUpdated_v1_0","params":[{object},1]}}"#
        ));
        assert_eq!(
            by_array,
            Handled {
                update: Some(expected),
                ..Handled::default()
            }
        );
    }

    #[test]
    fn friends_updated() {
        let message = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"Java_FriendsUpdated_v1_0","params":{{"profileId":"{JEB}","name":"jeb_","updateType":"ACCEPT"}}}}"#
        );
        assert_eq!(
            handled(&message),
            Handled {
                replies: vec![r#"{"jsonrpc":"2.0","id":1,"result":{}}"#.to_owned()],
                pong: false,
                update: Some(Update::Friends(FriendUpdate {
                    friend: FriendDto {
                        profile_id: Uuid::parse_str(JEB).unwrap(),
                        name: "jeb_".to_owned(),
                    },
                    update_type: FriendUpdateType::Accept,
                })),
            }
        );
    }

    #[test]
    fn invalid_update_params() {
        let invalid = |id: &str, name: &str| {
            format!(
                r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32602,"message":"Invalid {name} params"}}}}"#
            )
        };
        for (params, name) in [
            // No pmid: authlib requires every field.
            (
                format!(
                    r#"{{"profileId":"{NOTCH}","status":"ONLINE","lastUpdated":"2026-12-07T10:00:00Z"}}"#
                ),
                "PresenceUpdated",
            ),
            (
                format!(
                    r#"{{"profileId":"{NOTCH}","pmid":"{JEB}","status":"DANCING","lastUpdated":"2026-12-07T10:00:00Z"}}"#
                ),
                "PresenceUpdated",
            ),
            (
                format!(
                    r#"{{"profileId":"{NOTCH}","pmid":"{JEB}","status":"ONLINE","lastUpdated":"yesterday"}}"#
                ),
                "PresenceUpdated",
            ),
            ("[]".to_owned(), "PresenceUpdated"),
            ("[1]".to_owned(), "PresenceUpdated"),
            (
                format!(r#"{{"profileId":"{JEB}","name":"jeb_","updateType":"add"}}"#),
                "FriendsUpdated",
            ),
            (
                format!(r#"{{"profileId":"{JEB}","updateType":"ADD"}}"#),
                "FriendsUpdated",
            ),
        ] {
            let method = format!("Java_{name}_v1_0");
            let result = handled(&format!(
                r#"{{"jsonrpc":"2.0","id":3,"method":"{method}","params":{params}}}"#
            ));
            assert_eq!(
                result,
                Handled {
                    replies: vec![invalid("3", name)],
                    ..Handled::default()
                },
                "{params}"
            );
            // As a notification nothing is answered.
            let result = handled(&format!(
                r#"{{"jsonrpc":"2.0","method":"{method}","params":{params}}}"#
            ));
            assert_eq!(result, Handled::default(), "{params}");
        }
        // Missing params are not an object either.
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","id":4,"method":"Java_FriendsUpdated_v1_0"}"#).replies,
            [invalid("4", "FriendsUpdated")]
        );
    }

    #[test]
    fn request_errors() {
        let error = |id: &str, code: i32, message: &str| {
            format!(
                r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{code},"message":"{message}"}}}}"#
            )
        };
        let replies = |text: &str| handled(text).replies;
        assert_eq!(
            replies(r#"{"jsonrpc":"2.0","id":9,"method":"Nope_v1_0"}"#),
            [error("9", -32601, "Method not found")]
        );
        assert!(replies(r#"{"jsonrpc":"2.0","method":"Nope_v1_0"}"#).is_empty());
        assert_eq!(
            replies(r#"{"jsonrpc":"2.0","id":9,"method":"System_Pong_v1_0","params":"x"}"#),
            [error("9", -32602, "Invalid params")]
        );
        assert_eq!(
            replies(r#"{"jsonrpc":"2.0","id":9,"method":"System_Pong_v1_0","params":null}"#),
            [error("9", -32602, "Invalid params")]
        );
        assert!(replies(r#"{"jsonrpc":"2.0","method":"System_Pong_v1_0","params":5}"#).is_empty());
        for id in ["true", "{}", "[1]"] {
            assert_eq!(
                replies(&format!(
                    r#"{{"jsonrpc":"2.0","id":{id},"method":"System_Pong_v1_0"}}"#
                )),
                [error("null", -32600, "Invalid Request")],
                "{id}"
            );
        }
        // A request that also carries a result.
        assert_eq!(
            replies(r#"{"jsonrpc":"2.0","id":2,"method":"System_Pong_v1_0","result":{}}"#),
            [error("2", -32600, "Invalid Request")]
        );
        assert_eq!(
            replies(r#"{"jsonrpc":"2.0","id":null,"method":"System_Pong_v1_0","error":{}}"#),
            [error("null", -32600, "Invalid Request")]
        );
        // Responses to requests the client never sends are ignored; so is an envelope
        // without a method that can't be answered.
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#),
            Handled::default()
        );
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","id":2,"error":{"code":1}}"#),
            Handled::default()
        );
        assert_eq!(
            handled(r#"{"jsonrpc":"2.0","id":2,"result":{},"error":{}}"#),
            Handled::default()
        );
        assert_eq!(handled(r#"{"jsonrpc":"2.0"}"#), Handled::default());
    }

    #[test]
    fn invalid_messages_fail_the_connection() {
        for text in [
            "",
            "{",
            "[]",
            "\"text\"",
            r#"{"method":"System_Pong_v1_0"}"#,
            r#"{"jsonrpc":"1.0","method":"System_Pong_v1_0"}"#,
            r#"{"jsonrpc":2,"method":"System_Pong_v1_0"}"#,
            r#"{"jsonrpc":"2.0","method":5}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":null}"#,
            r#"{"jsonrpc":"2.0"} trailing"#,
        ] {
            assert!(handle_message(text).is_err(), "{text}");
        }
    }

    #[test]
    fn listeners_survive_a_panicking_one() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let listeners = SignalingListeners::new()
            .on_friends(|_| panic!("listener failure under test"))
            .on_friends(move |update| {
                assert_eq!(update.update_type, FriendUpdateType::Remove);
                counted.fetch_add(1, Ordering::SeqCst);
            });
        listeners.dispatch(&Update::Friends(FriendUpdate {
            friend: FriendDto {
                profile_id: Uuid::nil(),
                name: String::new(),
            },
            update_type: FriendUpdateType::Remove,
        }));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            format!("{listeners:?}"),
            "SignalingListeners { presence: 0, friends: 2 }"
        );
    }

    #[test]
    fn tls_config_builds() {
        tls_config().unwrap();
    }

    #[test]
    fn closes_promptly_without_network() {
        // Offline discovery fails before any request; the thread then waits to reconnect.
        let service = SignalingService::start(
            "token",
            Arc::new(Discovery::offline()),
            SignalingListeners::new(),
        )
        .unwrap();
        assert!(!service.is_closed());
        thread::sleep(Duration::from_millis(50));
        service.close();
        assert!(service.is_closed());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&service.shared) > 1 {
            assert!(
                Instant::now() < deadline,
                "the signaling thread didn't exit"
            );
            thread::sleep(Duration::from_millis(10));
        }
        service.close();
        assert!(format!("{service:?}").contains("closed: true"));
    }
}
