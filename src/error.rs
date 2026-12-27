use std::fmt;
use std::time::Duration;

/// Everything this crate can fail with.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The server answered outside the 2xx range.
    Api(ApiError),
    /// A wait expired with nothing matching.
    ///
    /// An error rather than `Ok(None)` on purpose: in a test, no email arriving
    /// is a failure, and an `Option` invites the caller to unwrap it later,
    /// far from the cause.
    NoMessage { address: String, waited: Duration },
    /// The mail arrived but held no verification code, or no clear link to
    /// click. Returned only by [`crate::Client::wait_for_code`] and
    /// [`crate::Client::wait_for_action_url`], which have nowhere else to put
    /// that answer; the structured helpers return it as data.
    Extraction {
        message_id: String,
        confidence: String,
        what: &'static str,
    },
    /// A webhook delivery failed verification. Treat as hostile input.
    InvalidSignature(String),
    /// An argument was rejected before any request was made.
    InvalidArgument(String),
    /// The request never got an HTTP answer: DNS, TLS, connection, timeout.
    Transport(String),
    /// The server answered 2xx but the body was not what was expected.
    Decode(String),
}

impl Error {
    /// The API error, if this is one.
    pub fn api(&self) -> Option<&ApiError> {
        match self {
            Error::Api(e) => Some(e),
            _ => None,
        }
    }

    /// The inbox or message does not exist, has expired, or belongs to another
    /// key. The server answers 404 for that last case on purpose: a 403 would
    /// confirm the address exists.
    pub fn is_not_found(&self) -> bool {
        self.status() == Some(404)
    }
    /// Hourly quota, burst limit or concurrent-wait limit. See `retry_after`.
    pub fn is_rate_limited(&self) -> bool {
        self.status() == Some(429)
    }
    /// The plan does not include this. Retrying will not help.
    pub fn is_payment_required(&self) -> bool {
        self.status() == Some(402)
    }
    /// The API key was rejected as invalid or inactive.
    pub fn is_unauthorized(&self) -> bool {
        self.status() == Some(401)
    }
    /// A wait expired with nothing matching.
    pub fn is_no_message(&self) -> bool {
        matches!(self, Error::NoMessage { .. })
    }

    fn status(&self) -> Option<u16> {
        self.api().map(|e| e.status)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api(e) => write!(f, "{e}"),
            Error::NoMessage { address, waited } => write!(
                f,
                "best-tempmail: no matching message arrived at {address} within {:.1}s",
                waited.as_secs_f64()
            ),
            Error::Extraction { message_id, confidence, what } => write!(
                f,
                "best-tempmail: message {message_id} arrived but no {what} could be extracted from it (confidence {confidence:?})"
            ),
            Error::InvalidSignature(m) => write!(f, "best-tempmail: webhook rejected: {m}"),
            Error::InvalidArgument(m) => write!(f, "best-tempmail: {m}"),
            Error::Transport(m) => write!(f, "best-tempmail: {m}"),
            Error::Decode(m) => write!(f, "best-tempmail: {m}"),
        }
    }
}

impl std::error::Error for Error {}

/// A non-2xx answer from the API.
#[derive(Debug, Clone)]
pub struct ApiError {
    /// The HTTP status.
    pub status: u16,
    /// The server's explanation, or the start of the raw body when it was not JSON.
    pub message: String,
    /// Identifies this call in the server's logs. Quote it in a support request.
    pub request_id: Option<String>,
    /// A link to pricing, when the plan is the reason for the refusal.
    pub upgrade: Option<String>,
    /// The server's advice on when to try again.
    pub retry_after: Option<Duration>,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "best-tempmail: {}", self.status)?;
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        if let Some(r) = self.retry_after {
            write!(f, " (retry after {}s)", r.as_secs())?;
        }
        if let Some(u) = &self.upgrade {
            write!(f, " (see {u})")?;
        }
        if let Some(id) = &self.request_id {
            write!(f, " [request {id}]")?;
        }
        Ok(())
    }
}

/// Shorthand for this crate's results.
pub type Result<T> = std::result::Result<T, Error>;
