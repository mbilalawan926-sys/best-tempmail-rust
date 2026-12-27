//! Verifying webhook deliveries.
//!
//! Without this check anyone who learns your webhook URL could feed your
//! application verification codes of their choosing.

use crate::error::{Error, Result};
use crate::types::WebhookEvent;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SIGNATURE_HEADER: &str = "X-BTM-Signature";
pub const TIMESTAMP_HEADER: &str = "X-BTM-Timestamp";
/// How far a delivery's timestamp may be from now before it is a replay.
pub const DEFAULT_TOLERANCE: Duration = Duration::from_secs(300);

/// Verifies a delivery and decodes it, with [`DEFAULT_TOLERANCE`].
///
/// `body` MUST be the raw bytes as received. Re-serialising parsed JSON
/// changes the bytes and the signature will never match.
///
/// ```
/// # use best_tempmail::webhook;
/// # fn handler(secret: &str, ts: &str, sig: &str, body: &[u8]) -> best_tempmail::Result<()> {
/// let event = webhook::parse(secret, ts, sig, body)?;
/// println!("{} got {}", event.address, event.message.subject);
/// # Ok(()) }
/// ```
pub fn parse(secret: &str, timestamp: &str, signature: &str, body: &[u8]) -> Result<WebhookEvent> {
    parse_with_tolerance(secret, timestamp, signature, body, DEFAULT_TOLERANCE)
}

/// As [`parse`], with a custom replay window. `Duration::ZERO` skips the
/// timestamp check, which belongs in a replay test, never in production.
pub fn parse_with_tolerance(
    secret: &str,
    timestamp: &str,
    signature: &str,
    body: &[u8],
    tolerance: Duration,
) -> Result<WebhookEvent> {
    if secret.is_empty() {
        return Err(Error::InvalidArgument(
            "a signing secret is required to verify a webhook".into(),
        ));
    }
    if timestamp.is_empty() || signature.is_empty() {
        return Err(Error::InvalidSignature(format!(
            "missing {TIMESTAMP_HEADER} or {SIGNATURE_HEADER}"
        )));
    }
    // "v1,<base64>"; a bare value is accepted too.
    let provided = signature
        .split_once(',')
        .map_or(signature, |(_, s)| s)
        .trim();

    let mut signed = Vec::with_capacity(timestamp.len() + 1 + body.len());
    signed.extend_from_slice(timestamp.as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(body);
    let expected = base64(&hmac_sha256(secret.as_bytes(), &signed));

    if !constant_time_eq(expected.as_bytes(), provided.as_bytes()) {
        return Err(Error::InvalidSignature("signature does not match".into()));
    }

    if !tolerance.is_zero() {
        let secs: i64 = timestamp.parse().map_err(|_| {
            Error::InvalidSignature(format!("timestamp {timestamp:?} is not a unix time"))
        })?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let age = (now - secs).unsigned_abs();
        if age > tolerance.as_secs() {
            return Err(Error::InvalidSignature(format!(
                "timestamp is {age}s away from now, outside the {}s tolerance",
                tolerance.as_secs()
            )));
        }
    }

    serde_json::from_slice(body).map_err(|e| {
        Error::Decode(format!(
            "webhook signature verified but the payload would not decode: {e}"
        ))
    })
}

/// HMAC-SHA256 (RFC 2104), written out so the crate needs only `sha2`.
pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(data);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

// Constant time, so the time taken to reject cannot reveal how much of a
// guessed signature was right.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn base64_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
