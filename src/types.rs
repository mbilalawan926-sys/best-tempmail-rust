use serde::{Deserialize, Deserializer};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A time from the API.
///
/// Message dates arrive as RFC 3339 (`2026-07-04T20:01:00.000Z`). Inbox
/// `created_at` and `expires_at` arrive as `2026-11-17 14:03:38`, with a space
/// and no zone. That second form is UTC, verified rather than assumed: an inbox
/// created at 19:03:38 Pakistan time (UTC+5) reported 14:03:38. Reading it as
/// local time would put every expiry five hours out.
///
/// The crate has no date-library dependency, so this converts to
/// [`SystemTime`]; the original text is kept in [`Timestamp::raw`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timestamp {
    raw: String,
    unix_millis: i64,
}

impl Timestamp {
    /// Parses either format. Returns `None` for anything else.
    pub fn parse(text: &str) -> Option<Timestamp> {
        let t = text.trim();
        let b = t.as_bytes();
        if b.len() < 19 {
            return None;
        }
        let num = |r: std::ops::Range<usize>| -> Option<i64> {
            let s = t.get(r)?;
            if s.bytes().all(|c| c.is_ascii_digit()) {
                s.parse().ok()
            } else {
                None
            }
        };
        if b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
            return None;
        }
        if b[10] != b'T' && b[10] != b't' && b[10] != b' ' {
            return None;
        }
        let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
        let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
        if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
            return None;
        }
        let mut rest = &t[19..];
        let mut millis = 0i64;
        if let Some(frac) = rest.strip_prefix('.') {
            let digits: String = frac.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                return None;
            }
            let padded = format!("{digits:0<3}");
            millis = padded[..3].parse().ok()?;
            rest = &frac[digits.len()..];
        }
        let offset_secs: i64 = match rest {
            "" if b[10] == b' ' => 0, // the space form is UTC
            "Z" | "z" => 0,
            o if o.len() == 6 && (o.starts_with('+') || o.starts_with('-')) && &o[3..4] == ":" => {
                let oh: i64 = o[1..3].parse().ok()?;
                let om: i64 = o[4..6].parse().ok()?;
                let v = oh * 3600 + om * 60;
                if o.starts_with('-') {
                    -v
                } else {
                    v
                }
            }
            _ => return None,
        };
        let days = days_from_civil(y, mo, d);
        let secs = days * 86_400 + h * 3600 + mi * 60 + s - offset_secs;
        Some(Timestamp {
            raw: t.to_string(),
            unix_millis: secs * 1000 + millis,
        })
    }

    /// The text as the server sent it.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Seconds since the Unix epoch, UTC.
    pub fn unix(&self) -> i64 {
        self.unix_millis.div_euclid(1000)
    }

    /// As a [`SystemTime`].
    pub fn system_time(&self) -> SystemTime {
        if self.unix_millis >= 0 {
            UNIX_EPOCH + Duration::from_millis(self.unix_millis as u64)
        } else {
            UNIX_EPOCH - Duration::from_millis(self.unix_millis.unsigned_abs())
        }
    }
}

// Howard Hinnant's days-from-civil, so no date crate is needed.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Formats a [`SystemTime`] as RFC 3339 UTC, for `since` and `until`.
pub(crate) fn format_rfc3339(t: SystemTime) -> String {
    let secs = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    };
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // civil-from-days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

fn opt_time<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Timestamp>, D::Error> {
    let v: Option<String> = Option::deserialize(d)?;
    match v {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => Timestamp::parse(&s)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom(format!("cannot parse time {s:?}"))),
    }
}

fn null_str<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// A newly created inbox.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Inbox {
    pub address: String,
    #[serde(default, deserialize_with = "opt_time")]
    pub created_at: Option<Timestamp>,
    #[serde(default, deserialize_with = "opt_time")]
    pub expires_at: Option<Timestamp>,
    #[serde(default)]
    pub lifetime_minutes: Option<u64>,
    /// Set when the server could not honour the request exactly, most often a
    /// lifetime above the plan's maximum. The inbox is created at the maximum
    /// rather than failing, so this is the only warning it expires sooner.
    #[serde(default)]
    pub note: Option<String>,
}

/// An existing inbox's metadata.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct InboxInfo {
    pub address: String,
    #[serde(default, deserialize_with = "opt_time")]
    pub created_at: Option<Timestamp>,
    #[serde(default, deserialize_with = "opt_time")]
    pub expires_at: Option<Timestamp>,
    #[serde(default)]
    pub message_count: u64,
}

/// The outcome of creating several inboxes in one call.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct BulkResult {
    #[serde(default)]
    pub count: u64,
    /// How many requests the batch cost: one per inbox.
    #[serde(default)]
    pub quota_charged: u64,
    #[serde(default)]
    pub lifetime_minutes: Option<u64>,
    #[serde(default)]
    pub inboxes: Vec<Inbox>,
}

impl BulkResult {
    /// Just the addresses, which is usually what a test fixture wants.
    pub fn addresses(&self) -> Vec<String> {
        self.inboxes.iter().map(|i| i.address.clone()).collect()
    }
}

/// A message as it appears in a listing: headers only, no body.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct MessageSummary {
    pub id: String,
    #[serde(default, deserialize_with = "null_str")]
    pub from: String,
    #[serde(default, deserialize_with = "null_str")]
    pub subject: String,
    /// The To header as received.
    #[serde(default, deserialize_with = "null_str")]
    pub to: String,
    /// The message's own Date header, not the time it was received.
    #[serde(default, deserialize_with = "opt_time")]
    pub date: Option<Timestamp>,
    #[serde(default)]
    pub has_attachments: bool,
}

/// Attachment metadata. Visible on every plan; `downloadable` says whether
/// the current key may fetch the bytes.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Attachment {
    /// What [`crate::Client::attachment`] takes. The server's number, not the
    /// position in the list.
    pub index: u32,
    #[serde(default, deserialize_with = "null_str")]
    pub filename: String,
    /// The content type, such as `application/pdf`.
    #[serde(default, deserialize_with = "null_str")]
    pub mime: String,
    /// Size in bytes.
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub downloadable: bool,
    /// The plan needed when `downloadable` is false, such as `pro`.
    #[serde(default)]
    pub requires_plan: Option<String>,
}

/// A full message.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Message {
    pub id: String,
    #[serde(default, deserialize_with = "null_str")]
    pub from: String,
    #[serde(default, deserialize_with = "null_str")]
    pub to: String,
    #[serde(default, deserialize_with = "null_str")]
    pub subject: String,
    #[serde(default, deserialize_with = "opt_time")]
    pub date: Option<Timestamp>,
    #[serde(default)]
    pub has_attachments: bool,
    #[serde(default, deserialize_with = "null_str")]
    pub text: String,
    #[serde(default, deserialize_with = "null_str")]
    pub html: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

/// A page of messages plus what is needed to interpret it.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct MessageList {
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub messages: Vec<MessageSummary>,
    #[serde(default)]
    pub limit: u32,
    #[serde(default)]
    pub offset: u32,
    #[serde(default)]
    pub returned: u32,
    #[serde(default)]
    pub has_more: bool,
    /// Messages examined to build this page.
    #[serde(default)]
    pub scanned: u32,
    /// True when the search stopped at its ceiling with the page unfilled.
    /// Empty with this false means nothing matches, definitively. Empty with
    /// it true means a match may exist further back: narrow the filter or set
    /// `since`.
    #[serde(default)]
    pub scan_limit_reached: bool,
}

/// An extracted verification code.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Otp {
    #[serde(default)]
    pub message_id: String,
    /// `None` when nothing scored highly enough. Check `confidence` and
    /// `candidates` rather than trusting a low-confidence code.
    #[serde(default)]
    pub code: Option<String>,
    /// `high`, `medium`, `low` or `none`.
    #[serde(default, deserialize_with = "null_str")]
    pub confidence: String,
    #[serde(default)]
    pub candidates: Vec<OtpCandidate>,
}

/// One scored candidate code.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct OtpCandidate {
    pub code: String,
    #[serde(default)]
    pub score: i64,
}

/// Every link in a message, and the one it wants clicked.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Links {
    #[serde(default)]
    pub message_id: String,
    /// The call to action, or `None` when none scored highly enough. It is
    /// rarely the first link in the body, which is usually the logo.
    #[serde(default)]
    pub action_url: Option<String>,
    #[serde(default, deserialize_with = "null_str")]
    pub confidence: String,
    #[serde(default)]
    pub links: Vec<Link>,
}

impl Links {
    /// Only the links typed as the call to action, highest score first.
    pub fn action_links(&self) -> Vec<&Link> {
        self.links.iter().filter(|l| l.kind == "action").collect()
    }
}

/// One link found in a message.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Link {
    pub url: String,
    /// The real destination when `url` is a click tracker.
    #[serde(default)]
    pub unwrapped_url: Option<String>,
    #[serde(default, deserialize_with = "null_str")]
    pub text: String,
    /// `action`, `unsubscribe`, `social`, `legal`, `tracking`,
    /// `view_in_browser` or `other`.
    #[serde(rename = "type", default, deserialize_with = "null_str")]
    pub kind: String,
    #[serde(default)]
    pub score: i64,
}

impl Link {
    /// The real target: the unwrapped URL when the link goes through a click
    /// tracker, otherwise the URL itself.
    pub fn destination(&self) -> &str {
        match &self.unwrapped_url {
            Some(u) if !u.is_empty() => u,
            _ => &self.url,
        }
    }
}

/// The caller's plan, quota and subscription.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Usage {
    #[serde(default, deserialize_with = "null_str")]
    pub plan: String,
    #[serde(default)]
    pub paid: bool,
    #[serde(default)]
    pub hourly: Option<Hourly>,
    /// Keyless callers only: inboxes created today against the free tier's 3.
    #[serde(default)]
    pub inboxes_created_today: Option<u64>,
    /// Everything else the server sent (key, subscription, upgrade link).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// The request quota for the current hour.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct Hourly {
    #[serde(default)]
    pub limit: u64,
    #[serde(default)]
    pub used: u64,
    #[serde(default)]
    pub remaining: u64,
    #[serde(default)]
    pub resets_in_seconds: u64,
}

/// The result of registering a webhook.
#[derive(Deserialize)]
#[non_exhaustive]
pub struct WebhookRegistration {
    pub url: String,
    /// Signs every delivery and is shown exactly once. Store it now.
    pub secret: String,
    #[serde(default)]
    pub note: Option<String>,
}

impl std::fmt::Debug for WebhookRegistration {
    // The secret stays out of debug output, for the same reason as the API key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookRegistration")
            .field("url", &self.url)
            .field("secret", &"<hidden>")
            .finish()
    }
}

/// A webhook delivery's payload.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct WebhookEvent {
    #[serde(default, deserialize_with = "null_str")]
    pub event: String,
    #[serde(default)]
    pub timestamp: i64,
    #[serde(default, deserialize_with = "null_str")]
    pub address: String,
    pub message: MessageSummary,
}

/// A downloaded attachment.
#[derive(Clone)]
pub struct AttachmentFile {
    /// From the Content-Disposition header, when the server sent one.
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for AttachmentFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "AttachmentFile({:?}, {} bytes)",
            self.filename,
            self.data.len()
        )
    }
}
