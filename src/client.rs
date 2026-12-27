use crate::error::{ApiError, Error, Result};
use crate::types::*;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::io::Read;
use std::time::{Duration, Instant, SystemTime};

/// The production API.
pub const DEFAULT_BASE_URL: &str = "https://api.best-tempmail.com/v1";
/// How long the wait helpers wait when [`WaitOptions`] does not say.
pub const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
/// The most inboxes one [`Client::create_inboxes`] call may ask for.
pub const MAX_BULK_INBOXES: u32 = 50;
/// Limits on the message listing, enforced by the server.
pub const MAX_LIST_LIMIT: u32 = 200;
pub const MAX_LIST_OFFSET: u32 = 5000;

// The server caps one long poll at 55 seconds; asking for 50 leaves room.
const MAX_SERVER_WAIT: u64 = 50;
// Gap between polls when a filter is set and the long poll cannot be used.
const FILTERED_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// A 429 inside a wait with no Retry-After pauses this long.
const DEFAULT_BACKOFF: Duration = Duration::from_secs(5);
/// A longer Retry-After is a real limit (the free daily cap, say) and is returned.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Which end of the inbox a listing starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Newest,
    Oldest,
}

/// Filters and paging for [`Client::list_messages`]. Every field is optional
/// and they combine with AND, on the server.
///
/// ```
/// use best_tempmail::ListOptions;
/// let opts = ListOptions::new().from("github").has_code(true).limit(10);
/// ```
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ListOptions {
    pub limit: Option<u32>,
    pub offset: Option<u32>,
    pub order: Option<Order>,
    /// Sender contains this, case-insensitive.
    pub from: Option<String>,
    /// Subject contains this.
    pub subject: Option<String>,
    /// Full text across sender, subject and decoded body.
    pub q: Option<String>,
    /// To or Cc contains this. With plus-addressing, `+signup` finds mail
    /// sent to you+signup@...
    pub to: Option<String>,
    /// Decoded body only.
    pub body: Option<String>,
    pub exclude_from: Option<String>,
    pub exclude_subject: Option<String>,
    /// Any attachment's file name contains this.
    pub attachment_name: Option<String>,
    /// Any attachment's MIME type contains this, such as `pdf` or `image/`.
    pub attachment_type: Option<String>,
    pub has_attachments: Option<bool>,
    /// Only messages that hold a verification code. Skips welcome emails.
    pub has_code: Option<bool>,
    /// Only messages with a link to click (confirm, verify, reset).
    pub has_link: Option<bool>,
    /// Bounds on the message Date header.
    pub since: Option<SystemTime>,
    pub until: Option<SystemTime>,
}

macro_rules! setters {
    ($($name:ident: $t:ty),* $(,)?) => {
        $(
            #[doc = concat!("Sets `", stringify!($name), "`.")]
            pub fn $name(mut self, value: $t) -> Self {
                self.$name = Some(value.into());
                self
            }
        )*
    };
}

impl ListOptions {
    pub fn new() -> Self {
        Self::default()
    }

    setters!(limit: u32, offset: u32, order: Order, has_attachments: bool, has_code: bool,
             has_link: bool, since: SystemTime, until: SystemTime);

    setters!(from: impl Into<String>, subject: impl Into<String>, q: impl Into<String>,
             to: impl Into<String>, body: impl Into<String>, exclude_from: impl Into<String>,
             exclude_subject: impl Into<String>, attachment_name: impl Into<String>,
             attachment_type: impl Into<String>);

    /// True when the options narrow the result, as opposed to only paging it.
    pub fn is_filtering(&self) -> bool {
        self.filter_pairs().next().is_some()
    }

    fn filter_pairs(&self) -> impl Iterator<Item = (&'static str, String)> + '_ {
        let text = [
            ("from", &self.from),
            ("subject", &self.subject),
            ("q", &self.q),
            ("to", &self.to),
            ("body", &self.body),
            ("exclude_from", &self.exclude_from),
            ("exclude_subject", &self.exclude_subject),
            ("attachment_name", &self.attachment_name),
            ("attachment_type", &self.attachment_type),
        ];
        let flags = [
            ("has_attachments", self.has_attachments),
            ("has_code", self.has_code),
            ("has_link", self.has_link),
        ];
        let times = [("since", self.since), ("until", self.until)];
        text.into_iter()
            .filter_map(|(k, v)| v.as_ref().filter(|s| !s.is_empty()).map(|s| (k, s.clone())))
            .chain(
                flags
                    .into_iter()
                    .filter_map(|(k, v)| v.map(|b| (k, b.to_string()))),
            )
            .chain(
                times
                    .into_iter()
                    .filter_map(|(k, v)| v.map(|t| (k, format_rfc3339(t)))),
            )
    }

    fn query(&self) -> Result<Vec<(&'static str, String)>> {
        let mut q = Vec::new();
        if let Some(l) = self.limit {
            if !(1..=MAX_LIST_LIMIT).contains(&l) {
                return Err(Error::InvalidArgument(format!(
                    "limit must be between 1 and {MAX_LIST_LIMIT}, got {l}"
                )));
            }
            q.push(("limit", l.to_string()));
        }
        if let Some(o) = self.offset {
            if o > MAX_LIST_OFFSET {
                return Err(Error::InvalidArgument(format!(
                    "offset must be between 0 and {MAX_LIST_OFFSET}, got {o}"
                )));
            }
            q.push(("offset", o.to_string()));
        }
        if let Some(o) = self.order {
            q.push((
                "order",
                if o == Order::Oldest {
                    "oldest"
                } else {
                    "newest"
                }
                .to_string(),
            ));
        }
        for (name, v) in [
            ("from", &self.from),
            ("subject", &self.subject),
            ("q", &self.q),
        ] {
            if v.as_ref().is_some_and(|s| s.chars().count() > 200) {
                return Err(Error::InvalidArgument(format!(
                    "{name} is longer than 200 characters"
                )));
            }
        }
        q.extend(self.filter_pairs());
        Ok(q)
    }
}

/// Options for the wait helpers: a total timeout plus the filters that decide
/// which message counts.
///
/// Setting a filter matters more than it looks. Without one the first message
/// to arrive wins, and in a real signup a welcome email often beats the
/// verification email by a second.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct WaitOptions {
    /// Total time to wait, across however many requests that takes.
    pub timeout: Duration,
    /// Filters only; paging and order are rejected.
    pub filter: ListOptions,
}

impl Default for WaitOptions {
    fn default() -> Self {
        WaitOptions {
            timeout: DEFAULT_WAIT_TIMEOUT,
            filter: ListOptions::default(),
        }
    }
}

impl WaitOptions {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }
    pub fn filter(mut self, f: ListOptions) -> Self {
        self.filter = f;
        self
    }
}

/// Customises a new inbox. Every field is optional.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct CreateInbox {
    /// The local part. A guessable one on a keyless inbox is readable by
    /// anyone who guesses it; with a key the inbox is private to that key.
    pub username: Option<String>,
    /// One domain from [`Client::domains`]. Fetch rather than hardcode.
    pub domain: Option<String>,
    /// Capped by the plan: 2 hours Free, 7 days Developer, 30 days Pro.
    /// Asking for more does not fail; see [`Inbox::note`].
    pub lifetime_minutes: Option<u32>,
}

impl CreateInbox {
    pub fn new() -> Self {
        Self::default()
    }
    setters!(username: impl Into<String>, domain: impl Into<String>, lifetime_minutes: u32);
}

/// Builds a [`Client`].
pub struct ClientBuilder {
    api_key: Option<String>,
    base_url: String,
    timeout: Duration,
    proxy: Option<String>,
}

impl ClientBuilder {
    /// Sent as `x-api-key`. Without one the free tier applies: 3 inboxes per
    /// day per IP, and code and link extraction answer 402.
    pub fn api_key(mut self, key: impl Into<String>) -> Self {
        let k = key.into();
        self.api_key = if k.is_empty() { None } else { Some(k) };
        self
    }
    /// Points at another host, for testing against a mock.
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into().trim_end_matches('/').to_string();
        self
    }
    /// Time allowed for one HTTP request. Keep it above 55 seconds, the longest
    /// a single long poll holds the connection, or a wait is cut off mid-poll
    /// and looks like a network fault.
    pub fn timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }
    /// Sends every request through this proxy, such as
    /// `http://proxy.corp:8080`. Not read from the environment automatically,
    /// because the HTTP library cannot honour `NO_PROXY` and would route a
    /// local mock server through the proxy too.
    pub fn proxy(mut self, url: impl Into<String>) -> Self {
        self.proxy = Some(url.into());
        self
    }
    /// Builds the client. Fails only if a proxy was set and cannot be parsed.
    pub fn build(self) -> Client {
        self.try_build().expect("best-tempmail: invalid proxy URL")
    }
    /// As [`ClientBuilder::build`], returning an error for a bad proxy URL.
    pub fn try_build(self) -> Result<Client> {
        let mut b = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(self.timeout)
            .timeout_write(Duration::from_secs(30))
            .user_agent(concat!("best-tempmail-rust/", env!("CARGO_PKG_VERSION")));
        if let Some(p) = &self.proxy {
            let proxy = ureq::Proxy::new(p)
                .map_err(|e| Error::InvalidArgument(format!("proxy {p:?}: {e}")))?;
            b = b.proxy(proxy);
        }
        Ok(Client {
            api_key: self.api_key,
            base_url: self.base_url,
            agent: b.build(),
        })
    }
}

/// Talks to the best-tempmail API. Cheap to clone; clones share connections.
///
/// ```no_run
/// use best_tempmail::{Client, WaitOptions, ListOptions};
/// let client = Client::builder().api_key(std::env::var("BTM_API_KEY").unwrap()).build();
/// let inbox = client.test_inbox()?;           // deleted when dropped
/// // sign_up(&inbox.address);
/// let code = client.wait_for_code(&inbox.address,
///     &WaitOptions::new().filter(ListOptions::new().subject("verify")))?;
/// # Ok::<(), best_tempmail::Error>(())
/// ```
#[derive(Clone)]
pub struct Client {
    api_key: Option<String>,
    base_url: String,
    agent: ureq::Agent,
}

impl std::fmt::Debug for Client {
    // The key never appears here: test harnesses print values when something
    // fails, and CI logs are not private.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("base_url", &self.base_url)
            .field(
                "api_key",
                &if self.api_key.is_some() {
                    "<set>"
                } else {
                    "<none>"
                },
            )
            .finish()
    }
}

impl Default for Client {
    fn default() -> Self {
        Client::builder().build()
    }
}

impl Client {
    pub fn builder() -> ClientBuilder {
        ClientBuilder {
            api_key: None,
            base_url: DEFAULT_BASE_URL.to_string(),
            timeout: Duration::from_secs(90),
            proxy: None,
        }
    }

    /// A client with the given key and the production API.
    pub fn new(api_key: impl Into<String>) -> Client {
        Client::builder().api_key(api_key).build()
    }

    // ------------------------------------------------------------- inboxes

    pub fn create_inbox(&self, opts: &CreateInbox) -> Result<Inbox> {
        let mut body = serde_json::Map::new();
        if let Some(u) = opts.username.as_ref().filter(|s| !s.is_empty()) {
            body.insert("username".into(), json!(u));
        }
        if let Some(d) = opts.domain.as_ref().filter(|s| !s.is_empty()) {
            body.insert("domain".into(), json!(d));
        }
        if let Some(l) = opts.lifetime_minutes {
            body.insert("lifetime_minutes".into(), json!(l));
        }
        let body = if body.is_empty() {
            None
        } else {
            Some(Value::Object(body))
        };
        let inbox: Inbox = self.call("POST", "/inboxes", &[], body)?;
        if inbox.address.is_empty() {
            return Err(Error::Decode(
                "inbox created but the response carried no address".into(),
            ));
        }
        Ok(inbox)
    }

    /// Creates up to 50 inboxes in one call, one per parallel test. Paid
    /// plans; each inbox costs one request of quota.
    pub fn create_inboxes(
        &self,
        count: u32,
        domain: Option<&str>,
        lifetime_minutes: Option<u32>,
    ) -> Result<BulkResult> {
        if !(1..=MAX_BULK_INBOXES).contains(&count) {
            return Err(Error::InvalidArgument(format!(
                "count must be between 1 and {MAX_BULK_INBOXES}, got {count}"
            )));
        }
        let mut body = json!({ "count": count });
        if let Some(d) = domain {
            body["domain"] = json!(d);
        }
        if let Some(l) = lifetime_minutes {
            body["lifetime_minutes"] = json!(l);
        }
        self.call("POST", "/inboxes/bulk", &[], Some(body))
    }

    pub fn inbox(&self, address: &str) -> Result<InboxInfo> {
        self.call("GET", &format!("/inboxes/{}", esc(address)), &[], None)
    }

    /// Deletes an inbox and its messages. Deleting one that has already
    /// expired or been deleted is not an error, so this is safe in cleanup.
    pub fn delete_inbox(&self, address: &str) -> Result<()> {
        match self.call::<Value>("DELETE", &format!("/inboxes/{}", esc(address)), &[], None) {
            Ok(_) => Ok(()),
            Err(e) if e.is_not_found() => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Creates an inbox that deletes itself when dropped, including when a
    /// test panics. A failure to tidy up is ignored, so it can never hide the
    /// test's own result.
    pub fn test_inbox(&self) -> Result<InboxGuard> {
        self.test_inbox_with(&CreateInbox::default())
    }

    pub fn test_inbox_with(&self, opts: &CreateInbox) -> Result<InboxGuard> {
        let inbox = self.create_inbox(opts)?;
        Ok(InboxGuard {
            client: self.clone(),
            inbox,
            keep: false,
        })
    }

    /// Domains inboxes can be created on.
    pub fn domains(&self) -> Result<Vec<String>> {
        let v: Value = self.call("GET", "/domains", &[], None)?;
        Ok(v["domains"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|d| d.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default())
    }

    // ------------------------------------------------------------ messages

    /// Lists messages as summaries, without bodies.
    pub fn list_messages(&self, address: &str, opts: &ListOptions) -> Result<MessageList> {
        let q = opts.query()?;
        self.call(
            "GET",
            &format!("/inboxes/{}/messages", esc(address)),
            &q,
            None,
        )
    }

    /// One full message, body and attachment metadata included.
    pub fn message(&self, address: &str, id: &str) -> Result<Message> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            message: Message,
        }
        let w: Wrap = self.call(
            "GET",
            &format!("/inboxes/{}/messages/{}", esc(address), esc(id)),
            &[],
            None,
        )?;
        Ok(w.message)
    }

    /// The verification code in a message. Paid plans. When nothing scores
    /// highly enough, `code` is `None`: data, not an error.
    pub fn otp(&self, address: &str, id: &str) -> Result<Otp> {
        self.call(
            "GET",
            &format!("/inboxes/{}/messages/{}/otp", esc(address), esc(id)),
            &[],
            None,
        )
    }

    /// Every link in a message, and the one it wants clicked. Paid plans.
    pub fn links(&self, address: &str, id: &str) -> Result<Links> {
        self.call(
            "GET",
            &format!("/inboxes/{}/messages/{}/links", esc(address), esc(id)),
            &[],
            None,
        )
    }

    /// Downloads an attachment's bytes by index.
    pub fn attachment(&self, address: &str, id: &str, index: u32) -> Result<AttachmentFile> {
        let path = format!(
            "/inboxes/{}/messages/{}/attachments/{index}",
            esc(address),
            esc(id)
        );
        let res = self.send("GET", &path, &[], None)?;
        let filename = res.header("content-disposition").and_then(filename_from);
        let content_type = res.header("content-type").map(String::from);
        let mut data = Vec::new();
        res.into_reader()
            .take(64 << 20)
            .read_to_end(&mut data)
            .map_err(|e| Error::Transport(format!("reading attachment: {e}")))?;
        Ok(AttachmentFile {
            filename,
            content_type,
            data,
        })
    }

    /// Downloads an attachment you already have the metadata for. Checks the
    /// plan first, so a refusal names the file and the plan instead of
    /// arriving as a bare 402 after a round trip.
    pub fn download_attachment(
        &self,
        address: &str,
        message_id: &str,
        att: &Attachment,
    ) -> Result<AttachmentFile> {
        if !att.downloadable {
            let plan = att
                .requires_plan
                .clone()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "a higher".into());
            return Err(Error::InvalidArgument(format!(
                "{:?} is not downloadable on this plan (needs {plan})",
                att.filename
            )));
        }
        self.attachment(address, message_id, att.index)
    }

    // --------------------------------------------------------------- waits

    /// Waits for a message and returns its summary, or [`Error::NoMessage`].
    ///
    /// It looks at what is ALREADY in the inbox before waiting. The long-poll
    /// endpoint signals mail arriving and cannot see a message that landed
    /// before the call; in a test the email often beats the next line of code.
    ///
    /// With a filter it polls the listing instead of long-polling, because the
    /// long poll cannot filter. The timeout is the caller's, honoured across
    /// as many 55-second polls as it takes.
    pub fn wait_for_message(&self, address: &str, opts: &WaitOptions) -> Result<MessageSummary> {
        let f = &opts.filter;
        if f.limit.is_some() || f.offset.is_some() || f.order.is_some() {
            return Err(Error::InvalidArgument(
                "wait options take filters only, not limit, offset or order".into(),
            ));
        }
        let started = Instant::now();
        let deadline = started + opts.timeout;
        let mut list = f.clone();
        list.limit = Some(1);
        let path = format!("/inboxes/{}/messages", esc(address));
        let q = list.query()?;

        // A short 429 (too many waits open on one key, normal when tests run in
        // parallel) means "try again in a moment", not "give up". Longer limits
        // are returned. Gives Ok(None) after pausing.
        let attempt = |r: Result<MessageList>| -> Result<Option<MessageList>> {
            match r {
                Ok(v) => Ok(Some(v)),
                Err(Error::Api(e)) if e.status == 429 => {
                    let pause = e.retry_after.unwrap_or(DEFAULT_BACKOFF);
                    if pause > MAX_BACKOFF {
                        return Err(Error::Api(e));
                    }
                    let left = deadline.saturating_duration_since(Instant::now());
                    std::thread::sleep(left.min(pause));
                    Ok(None)
                }
                Err(e) => Err(e),
            }
        };

        if let Some(first) = attempt(self.call("GET", &path, &q, None))? {
            if let Some(m) = first.messages.into_iter().next() {
                return Ok(m);
            }
        }

        let filtered = f.is_filtering();
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let left = deadline - now;
            if filtered {
                std::thread::sleep(left.min(FILTERED_POLL_INTERVAL));
                if let Some(page) = attempt(self.call("GET", &path, &q, None))? {
                    if let Some(m) = page.messages.into_iter().next() {
                        return Ok(m);
                    }
                }
            } else {
                let secs = (left.as_secs_f64().ceil() as u64).clamp(1, MAX_SERVER_WAIT);
                match self.wait_once(address, secs) {
                    Ok(Some(m)) => return Ok(m),
                    Ok(None) => {}
                    Err(Error::Api(e)) if e.status == 429 => {
                        let pause = e.retry_after.unwrap_or(DEFAULT_BACKOFF);
                        if pause > MAX_BACKOFF {
                            return Err(Error::Api(e));
                        }
                        let left = deadline.saturating_duration_since(Instant::now());
                        std::thread::sleep(left.min(pause));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Err(Error::NoMessage {
            address: address.to_string(),
            waited: started.elapsed(),
        })
    }

    /// The long-poll endpoint on its own: one request, at most 55 seconds. It
    /// does NOT see mail that arrived before the call and cannot filter.
    /// Prefer [`Client::wait_for_message`].
    pub fn wait(&self, address: &str, timeout: Duration) -> Result<MessageSummary> {
        let secs = timeout.as_secs().clamp(1, 55);
        self.wait_once(address, secs)?
            .ok_or_else(|| Error::NoMessage {
                address: address.into(),
                waited: Duration::from_secs(secs),
            })
    }

    pub fn wait_for_otp(&self, address: &str, opts: &WaitOptions) -> Result<Otp> {
        let m = self.wait_for_message(address, opts)?;
        self.otp(address, &m.id)
    }

    /// Waits for a message and returns its code as a `String`. Returns
    /// [`Error::Extraction`] if the mail came but held no code, rather than an
    /// empty string your test would type into the form.
    pub fn wait_for_code(&self, address: &str, opts: &WaitOptions) -> Result<String> {
        let otp = self.wait_for_otp(address, opts)?;
        match otp.code {
            Some(c) if !c.is_empty() => Ok(c),
            _ => Err(Error::Extraction {
                message_id: otp.message_id,
                confidence: otp.confidence,
                what: "verification code",
            }),
        }
    }

    pub fn wait_for_links(&self, address: &str, opts: &WaitOptions) -> Result<Links> {
        let m = self.wait_for_message(address, opts)?;
        self.links(address, &m.id)
    }

    /// Waits for a message and returns the one link it wants clicked, or
    /// [`Error::Extraction`]: following the wrong link fails a test in a way
    /// that is very hard to trace.
    pub fn wait_for_action_url(&self, address: &str, opts: &WaitOptions) -> Result<String> {
        let l = self.wait_for_links(address, opts)?;
        match l.action_url {
            Some(u) if !u.is_empty() => Ok(u),
            _ => Err(Error::Extraction {
                message_id: l.message_id,
                confidence: l.confidence,
                what: "call-to-action link",
            }),
        }
    }

    // ------------------------------------------------------------- account

    /// Plan, quota and subscription. Works without a key too.
    pub fn usage(&self) -> Result<Usage> {
        self.call("GET", "/usage", &[], None)
    }
    pub fn stats(&self) -> Result<Value> {
        self.call("GET", "/stats", &[], None)
    }
    pub fn health(&self) -> Result<Value> {
        self.call("GET", "/health", &[], None)
    }

    // ------------------------------------------------------------ webhooks

    /// Registers a URL to receive mail as it arrives. Paid plans. The secret
    /// in the result is shown exactly once.
    pub fn register_webhook(&self, url: &str) -> Result<WebhookRegistration> {
        self.call("POST", "/webhooks", &[], Some(json!({ "url": url })))
    }
    /// The current registration and recent delivery attempts.
    pub fn webhook(&self) -> Result<Value> {
        self.call("GET", "/webhooks", &[], None)
    }
    /// Stops deliveries. Not an error when none is registered.
    pub fn delete_webhook(&self) -> Result<()> {
        match self.call::<Value>("DELETE", "/webhooks", &[], None) {
            Ok(_) => Ok(()),
            Err(e) if e.is_not_found() => Ok(()),
            Err(e) => Err(e),
        }
    }

    // ------------------------------------------------------------ plumbing

    fn wait_once(&self, address: &str, secs: u64) -> Result<Option<MessageSummary>> {
        #[derive(serde::Deserialize)]
        struct W {
            #[serde(default)]
            message: Option<MessageSummary>,
            #[serde(default)]
            timed_out: bool,
        }
        let w: W = self.call(
            "GET",
            &format!("/inboxes/{}/wait", esc(address)),
            &[("timeout", secs.to_string())],
            None,
        )?;
        Ok(if w.timed_out { None } else { w.message })
    }

    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<T> {
        let res = self.send(method, path, query, body)?;
        let text = res
            .into_string()
            .map_err(|e| Error::Transport(format!("{method} {path}: reading body: {e}")))?;
        let text = if text.trim().is_empty() {
            "{}"
        } else {
            text.as_str()
        };
        serde_json::from_str(text).map_err(|e| Error::Decode(format!("{method} {path}: {e}")))
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<ureq::Response> {
        let mut req = self
            .agent
            .request(method, &format!("{}{}", self.base_url, path))
            .set("Accept", "application/json");
        if let Some(k) = &self.api_key {
            req = req.set("x-api-key", k);
        }
        for (k, v) in query {
            req = req.query(k, v);
        }
        let result = match body {
            Some(b) => req.send_json(b),
            None => req.call(),
        };
        match result {
            Ok(r) => Ok(r),
            Err(ureq::Error::Status(code, res)) => Err(Error::Api(api_error(code, res))),
            Err(ureq::Error::Transport(t)) => {
                Err(Error::Transport(format!("{method} {path}: {t}")))
            }
        }
    }
}

/// An inbox that deletes itself when dropped. Derefs to [`Inbox`].
pub struct InboxGuard {
    client: Client,
    inbox: Inbox,
    keep: bool,
}

impl InboxGuard {
    /// Keeps the inbox after the guard is dropped, to inspect what arrived.
    pub fn keep(mut self) -> Inbox {
        self.keep = true;
        self.inbox.clone()
    }
}

impl std::ops::Deref for InboxGuard {
    type Target = Inbox;
    fn deref(&self) -> &Inbox {
        &self.inbox
    }
}

impl std::fmt::Debug for InboxGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "InboxGuard({})", self.inbox.address)
    }
}

impl Drop for InboxGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = self.client.delete_inbox(&self.inbox.address);
        }
    }
}

fn api_error(status: u16, res: ureq::Response) -> ApiError {
    let header_id = res.header("x-request-id").map(String::from);
    let retry_after = res
        .header("retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let mut raw = String::new();
    let _ = res.into_reader().take(64 << 10).read_to_string(&mut raw);
    let parsed: Option<Value> = serde_json::from_str(&raw)
        .ok()
        .filter(|v: &Value| v.is_object());
    let get = |k: &str| {
        parsed
            .as_ref()
            .and_then(|v| v[k].as_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let mut message = get("error").or_else(|| get("message")).unwrap_or_default();
    if message.is_empty() {
        message = raw.trim().chars().take(200).collect();
        if raw.trim().chars().count() > 200 {
            message.push_str("...");
        }
    }
    ApiError {
        status,
        message,
        request_id: get("request_id").or(header_id),
        upgrade: get("upgrade"),
        retry_after,
    }
}

/// Percent-encodes everything but unreserved characters, so `@` and the `+`
/// of a plus-addressed inbox survive the path.
fn esc(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn filename_from(disposition: &str) -> Option<String> {
    let lower = disposition.to_ascii_lowercase();
    if let Some(i) = lower.find("filename*=utf-8''") {
        let v = disposition[i + 17..].split(';').next()?.trim();
        return Some(percent_decode(v));
    }
    let i = lower.find("filename=")?;
    let v = disposition[i + 9..]
        .split(';')
        .next()?
        .trim()
        .trim_matches('"');
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_and_filenames() {
        assert_eq!(esc("a+b@c.site"), "a%2Bb%40c.site");
        assert_eq!(
            filename_from("attachment; filename=\"inv 1+2.pdf\"").as_deref(),
            Some("inv 1+2.pdf")
        );
        assert_eq!(
            filename_from("attachment; filename*=UTF-8''r%C3%A9sum%C3%A9.pdf").as_deref(),
            Some("résumé.pdf")
        );
        assert_eq!(filename_from("inline"), None);
    }
}
