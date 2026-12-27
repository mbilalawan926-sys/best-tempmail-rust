mod mock;

use best_tempmail::*;
use mock::{json, Mock, Req};
use serde_json::json as j;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

const ADDR: &str = "nepu+signup@linsal.site";
const KEY: &str = "test-key-0000";

fn summary() -> serde_json::Value {
    j!({"id": "m1", "from": "Shop <no@shop.com>", "subject": "Your code",
        "date": "2026-12-27T10:00:00.000Z", "has_attachments": false, "to": ADDR})
}

fn listing(msgs: Vec<serde_json::Value>) -> mock::Reply {
    let n = msgs.len();
    json(
        200,
        j!({"success": true, "address": ADDR, "messages": msgs, "limit": 1, "offset": 0,
                  "returned": n, "has_more": false, "scanned": n, "scan_limit_reached": false}),
    )
}

fn client(m: &Mock) -> Client {
    Client::builder().api_key(KEY).base_url(&m.url).build()
}

fn wait_opts(secs: f64) -> WaitOptions {
    WaitOptions::new().timeout(Duration::from_secs_f64(secs))
}

// ------------------------------------------------------------------ inboxes

#[test]
fn create_inbox_sends_no_body_when_nothing_is_requested() {
    let m = Mock::start(|_| {
        json(
            201,
            j!({"address": "a@b.site", "created_at": "2026-12-27 10:00:00"}),
        )
    });
    let inbox = client(&m).create_inbox(&CreateInbox::new()).unwrap();
    assert_eq!(inbox.address, "a@b.site");
    assert_eq!(m.reqs()[0].body, "");
}

#[test]
fn create_inbox_sends_only_the_fields_that_were_set() {
    let m = Mock::start(|_| json(201, j!({"address": "a@b.site"})));
    client(&m)
        .create_inbox(
            &CreateInbox::new()
                .domain("linsal.site")
                .lifetime_minutes(60),
        )
        .unwrap();
    assert_eq!(
        m.reqs()[0].json(),
        j!({"domain": "linsal.site", "lifetime_minutes": 60})
    );
}

#[test]
fn create_inbox_errors_when_no_address_comes_back() {
    let m = Mock::start(|_| json(201, j!({"address": ""})));
    assert!(client(&m).create_inbox(&CreateInbox::new()).is_err());
}

#[test]
fn create_inboxes_validates_without_calling_the_api() {
    let m = Mock::start(|_| json(200, j!({})));
    let c = client(&m);
    assert!(matches!(
        c.create_inboxes(0, None, None),
        Err(Error::InvalidArgument(_))
    ));
    assert!(matches!(
        c.create_inboxes(51, None, None),
        Err(Error::InvalidArgument(_))
    ));
    assert!(m.reqs().is_empty());
}

#[test]
fn create_inboxes() {
    let m = Mock::start(|_| {
        json(
            200,
            j!({"count": 2, "quota_charged": 2, "inboxes": [{"address": "a@x"}, {"address": "b@x"}]}),
        )
    });
    let r = client(&m).create_inboxes(2, None, None).unwrap();
    assert_eq!(r.addresses(), vec!["a@x", "b@x"]);
    assert_eq!(m.reqs()[0].path, "/v1/inboxes/bulk");
    assert_eq!(m.reqs()[0].json(), j!({"count": 2}));
}

#[test]
fn delete_inbox_treats_missing_as_success_and_accepts_the_live_shape() {
    let m = Mock::start(|_| json(404, j!({"error": "Inbox not found or expired."})));
    client(&m).delete_inbox(ADDR).unwrap();
    let m = Mock::start(|_| json(200, j!({"success": true})));
    client(&m).delete_inbox(ADDR).unwrap();
    let m = Mock::start(|_| json(500, j!({"error": "Server error."})));
    assert!(client(&m).delete_inbox(ADDR).is_err());
}

#[test]
fn test_inbox_guard_deletes_on_drop_even_after_a_panic() {
    let m = Mock::start(|r| {
        if r.method == "POST" {
            json(201, j!({"address": ADDR}))
        } else {
            json(200, j!({"success": true}))
        }
    });
    let c = client(&m);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let inbox = c.test_inbox().unwrap();
        assert_eq!(inbox.address, ADDR);
        panic!("test failed");
    }));
    assert!(result.is_err());
    assert_eq!(m.reqs().last().unwrap().method, "DELETE");
}

#[test]
fn keep_stops_the_guard_from_deleting() {
    let m = Mock::start(|_| json(201, j!({"address": ADDR})));
    let c = client(&m);
    let kept = c.test_inbox().unwrap().keep();
    assert_eq!(kept.address, ADDR);
    assert!(m.reqs().iter().all(|r| r.method != "DELETE"));
}

#[test]
fn plus_addressed_address_survives_the_path() {
    let m = Mock::start(|_| json(200, j!({"address": ADDR, "message_count": 0})));
    client(&m).inbox(ADDR).unwrap();
    assert_eq!(m.reqs()[0].path, "/v1/inboxes/nepu%2Bsignup%40linsal.site");
}

// ----------------------------------------------------------------- messages

#[test]
fn list_messages_sends_every_filter() {
    let m = Mock::start(|_| listing(vec![]));
    let since = UNIX_EPOCH + Duration::from_secs(1_798_365_600); // 2026-12-27T10:00:00Z
    let opts = ListOptions::new()
        .limit(20)
        .offset(40)
        .order(Order::Oldest)
        .from("github")
        .subject("verify")
        .q("confirm")
        .to("+signup")
        .body("click")
        .exclude_from("news")
        .exclude_subject("welcome")
        .attachment_name("invoice")
        .attachment_type("pdf")
        .has_attachments(false)
        .has_code(true)
        .has_link(false)
        .since(since);
    client(&m).list_messages(ADDR, &opts).unwrap();
    let q = &m.reqs()[0].query;
    let expect = [
        ("limit", "20"),
        ("offset", "40"),
        ("order", "oldest"),
        ("from", "github"),
        ("subject", "verify"),
        ("q", "confirm"),
        ("to", "+signup"),
        ("body", "click"),
        ("exclude_from", "news"),
        ("exclude_subject", "welcome"),
        ("attachment_name", "invoice"),
        ("attachment_type", "pdf"),
        ("has_attachments", "false"),
        ("has_code", "true"),
        ("has_link", "false"),
        ("since", "2026-12-27T10:00:00Z"),
    ];
    for (k, v) in expect {
        assert_eq!(q.get(k).map(String::as_str), Some(v), "{k}");
    }
    assert_eq!(q.len(), expect.len());
}

#[test]
fn list_messages_omits_unset_and_empty_filters() {
    let m = Mock::start(|_| listing(vec![]));
    client(&m)
        .list_messages(ADDR, &ListOptions::new().subject(""))
        .unwrap();
    assert!(m.reqs()[0].query.is_empty());
}

#[test]
fn list_options_are_validated_before_any_request() {
    let m = Mock::start(|_| listing(vec![]));
    let c = client(&m);
    for bad in [
        ListOptions::new().limit(0),
        ListOptions::new().limit(201),
        ListOptions::new().offset(5001),
    ] {
        assert!(matches!(
            c.list_messages(ADDR, &bad),
            Err(Error::InvalidArgument(_))
        ));
    }
    assert!(m.reqs().is_empty());
}

#[test]
fn list_messages_parses_paging_and_scan_fields() {
    let m = Mock::start(|_| {
        json(
            200,
            j!({"messages": [summary()], "has_more": true, "scanned": 250, "scan_limit_reached": true}),
        )
    });
    let list = client(&m).list_messages(ADDR, &ListOptions::new()).unwrap();
    assert!(list.has_more && list.scan_limit_reached);
    assert_eq!(list.scanned, 250);
    assert_eq!(list.messages[0].to, ADDR);
    assert_eq!(
        list.messages[0].date.as_ref().unwrap().unix(),
        1_798_365_600
    );
}

#[test]
fn message_reads_the_nested_object_and_the_live_attachment_shape() {
    let m = Mock::start(|_| {
        let mut msg = summary();
        msg["text"] = j!("hi");
        msg["html"] = j!(null);
        msg["attachments"] = j!([{"index": 0, "filename": "a.pdf", "mime": "application/pdf", "size": 1234,
                                  "downloadable": false, "requires_plan": "pro"}]);
        json(200, j!({"success": true, "message": msg}))
    });
    let msg = client(&m).message(ADDR, "m1").unwrap();
    assert_eq!(
        m.reqs()[0].path,
        "/v1/inboxes/nepu%2Bsignup%40linsal.site/messages/m1"
    );
    assert_eq!(msg.text, "hi");
    assert_eq!(msg.html, "");
    let a = &msg.attachments[0];
    assert_eq!(
        (a.index, a.filename.as_str(), a.mime.as_str(), a.size),
        (0, "a.pdf", "application/pdf", 1234)
    );
    assert!(!a.downloadable);
    assert_eq!(a.requires_plan.as_deref(), Some("pro"));
}

#[test]
fn download_attachment_refuses_without_a_request_when_the_plan_forbids_it() {
    let m = Mock::start(|_| (200, vec![], b"x".to_vec()));
    let att: Attachment = serde_json::from_value(
        j!({"index": 0, "filename": "a.pdf", "downloadable": false, "requires_plan": "pro"}),
    )
    .unwrap();
    let err = client(&m)
        .download_attachment(ADDR, "m1", &att)
        .unwrap_err();
    assert!(err.to_string().contains("a.pdf") && err.to_string().contains("pro"));
    assert!(m.reqs().is_empty());
}

#[test]
fn download_attachment_uses_the_servers_index_and_reads_the_filename() {
    let m = Mock::start(|_| {
        (
            200,
            vec![
                ("Content-Type", "application/pdf".into()),
                (
                    "Content-Disposition",
                    "attachment; filename=\"inv 1+2.pdf\"".into(),
                ),
            ],
            b"%PDF-1".to_vec(),
        )
    });
    let att: Attachment =
        serde_json::from_value(j!({"index": 3, "filename": "x", "downloadable": true})).unwrap();
    let f = client(&m).download_attachment(ADDR, "m1", &att).unwrap();
    assert!(m.reqs()[0].path.ends_with("/attachments/3"));
    assert_eq!(f.filename.as_deref(), Some("inv 1+2.pdf"));
    assert_eq!(f.data, b"%PDF-1");
}

#[test]
fn otp_and_links() {
    let m = Mock::start(|r| {
        if r.path.ends_with("/otp") {
            json(
                200,
                j!({"message_id": "m1", "code": "482913", "confidence": "high", "candidates": [{"code": "482913", "score": 9}]}),
            )
        } else {
            json(
                200,
                j!({"message_id": "m1", "action_url": "https://x.com/v?t=1", "confidence": "high", "links": [
                {"url": "https://trk.com/c", "unwrapped_url": "https://x.com/v?t=1", "type": "action"},
                {"url": "https://x.com/unsub", "type": "unsubscribe", "unwrapped_url": null}]}),
            )
        }
    });
    let c = client(&m);
    assert_eq!(c.otp(ADDR, "m1").unwrap().code.as_deref(), Some("482913"));
    let l = c.links(ADDR, "m1").unwrap();
    assert_eq!(
        l.action_links()
            .iter()
            .map(|x| x.destination())
            .collect::<Vec<_>>(),
        vec!["https://x.com/v?t=1"]
    );
    assert_eq!(l.links[1].destination(), "https://x.com/unsub");
}

// -------------------------------------------------------------------- waits
//
// The mock below REFUSES to answer the long poll. A wait that only long-polls
// cannot pass these tests, which is the bug the GitHub Action shipped with.

fn refusing_wait(msgs: Vec<serde_json::Value>) -> Mock {
    Mock::start(move |r: &Req| {
        if r.path.ends_with("/wait") {
            (500, vec![], b"this mock refuses the long poll".to_vec())
        } else if r.path.ends_with("/otp") {
            json(
                200,
                j!({"message_id": "m1", "code": "482913", "confidence": "high", "candidates": []}),
            )
        } else {
            listing(msgs.clone())
        }
    })
}

#[test]
fn guard_the_mock_really_refuses_the_long_poll() {
    let m = refusing_wait(vec![summary()]);
    assert!(client(&m).wait(ADDR, Duration::from_secs(1)).is_err());
}

#[test]
fn wait_for_message_finds_mail_that_had_already_arrived() {
    let m = refusing_wait(vec![summary()]);
    assert_eq!(
        client(&m)
            .wait_for_message(ADDR, &wait_opts(5.0))
            .unwrap()
            .id,
        "m1"
    );
    assert_eq!(m.waited(), 0);
}

#[test]
fn wait_for_code_finds_mail_that_had_already_arrived() {
    let m = refusing_wait(vec![summary()]);
    assert_eq!(
        client(&m).wait_for_code(ADDR, &wait_opts(5.0)).unwrap(),
        "482913"
    );
    assert_eq!(m.waited(), 0);
}

#[test]
fn wait_for_message_long_polls_when_the_inbox_is_empty() {
    let m = Mock::start(|r| {
        if r.path.ends_with("/wait") {
            json(200, j!({"message": summary()}))
        } else {
            listing(vec![])
        }
    });
    assert_eq!(
        client(&m)
            .wait_for_message(ADDR, &wait_opts(5.0))
            .unwrap()
            .id,
        "m1"
    );
    let w = m
        .reqs()
        .into_iter()
        .find(|r| r.path.ends_with("/wait"))
        .unwrap();
    assert_eq!(w.query["timeout"], "5");
}

#[test]
fn wait_for_message_never_long_polls_when_a_filter_is_set() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = calls.clone();
    let m = Mock::start(move |r| {
        if r.path.ends_with("/wait") {
            return (500, vec![], b"no long poll with a filter".to_vec());
        }
        let n = c2.fetch_add(1, Ordering::SeqCst) + 1;
        listing(if n >= 2 { vec![summary()] } else { vec![] })
    });
    let opts = wait_opts(10.0).filter(ListOptions::new().subject("code").has_code(true));
    assert_eq!(client(&m).wait_for_message(ADDR, &opts).unwrap().id, "m1");
    let last = m.reqs().pop().unwrap();
    assert_eq!(last.query["subject"], "code");
    assert_eq!(last.query["has_code"], "true");
    assert_eq!(last.query["limit"], "1");
    assert_eq!(m.waited(), 0);
}

#[test]
fn wait_rejects_paging_options() {
    let m = Mock::start(|_| listing(vec![]));
    let opts = wait_opts(1.0).filter(ListOptions::new().limit(5));
    assert!(matches!(
        client(&m).wait_for_message(ADDR, &opts),
        Err(Error::InvalidArgument(_))
    ));
}

#[test]
fn timeout_is_honoured_across_several_long_polls() {
    let m = Mock::start(|r| {
        if r.path.ends_with("/wait") {
            json(200, j!({"message": null, "timed_out": true}))
        } else {
            listing(vec![])
        }
    });
    let started = Instant::now();
    let err = client(&m)
        .wait_for_message(ADDR, &wait_opts(2.5))
        .unwrap_err();
    assert!(err.is_no_message(), "{err}");
    assert!(started.elapsed() >= Duration::from_millis(2400));
    assert!(m.waited() > 1);
}

#[test]
fn a_short_429_during_a_wait_pauses_and_keeps_waiting() {
    let waits = Arc::new(AtomicUsize::new(0));
    let w = waits.clone();
    let m = Mock::start(move |r| {
        if !r.path.ends_with("/wait") {
            return listing(vec![]);
        }
        if w.fetch_add(1, Ordering::SeqCst) == 0 {
            let mut reply = json(429, j!({"error": "Too many concurrent wait requests."}));
            reply.1.push(("Retry-After", "1".into()));
            return reply;
        }
        json(200, j!({"message": summary()}))
    });
    let started = Instant::now();
    let msg = client(&m).wait_for_message(ADDR, &wait_opts(10.0)).unwrap();
    assert_eq!(msg.id, "m1");
    assert!(started.elapsed() >= Duration::from_millis(900));
    assert_eq!(waits.load(Ordering::SeqCst), 2);
}

#[test]
fn a_long_429_during_a_wait_is_returned_at_once() {
    let m = Mock::start(|r| {
        if !r.path.ends_with("/wait") {
            return listing(vec![]);
        }
        let mut reply = json(429, j!({"error": "Daily limit reached."}));
        reply.1.push(("Retry-After", "3600".into()));
        reply
    });
    let started = Instant::now();
    let err = client(&m)
        .wait_for_message(ADDR, &wait_opts(10.0))
        .unwrap_err();
    assert!(err.is_rate_limited(), "{err}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn filtered_wait_reports_no_message_on_timeout() {
    let m = Mock::start(|_| listing(vec![]));
    let opts = wait_opts(1.0).filter(ListOptions::new().from("nobody"));
    assert!(client(&m)
        .wait_for_message(ADDR, &opts)
        .unwrap_err()
        .is_no_message());
}

#[test]
fn wait_for_code_errors_when_no_code_could_be_extracted() {
    let m = Mock::start(|r| {
        if r.path.ends_with("/otp") {
            json(
                200,
                j!({"message_id": "m1", "code": null, "confidence": "none", "candidates": []}),
            )
        } else {
            listing(vec![summary()])
        }
    });
    let c = client(&m);
    match c.wait_for_code(ADDR, &wait_opts(2.0)) {
        Err(Error::Extraction { message_id, .. }) => assert_eq!(message_id, "m1"),
        other => panic!("expected Extraction, got {other:?}"),
    }
    assert_eq!(c.wait_for_otp(ADDR, &wait_opts(2.0)).unwrap().code, None);
}

#[test]
fn wait_for_action_url_errors_when_no_link_is_clear() {
    let m = Mock::start(|r| {
        if r.path.ends_with("/links") {
            json(
                200,
                j!({"message_id": "m1", "action_url": null, "confidence": "none", "links": []}),
            )
        } else {
            listing(vec![summary()])
        }
    });
    assert!(matches!(
        client(&m).wait_for_action_url(ADDR, &wait_opts(2.0)),
        Err(Error::Extraction { .. })
    ));
}

#[test]
fn raw_wait_clamps_to_the_server_maximum() {
    let m = Mock::start(|_| json(200, j!({"message": summary()})));
    client(&m).wait(ADDR, Duration::from_secs(500)).unwrap();
    assert_eq!(m.reqs()[0].query["timeout"], "55");
}

// ------------------------------------------------------------------- errors

#[test]
fn error_classification_and_details() {
    let m = Mock::start(|_| {
        let (s, mut h, b) = json(
            429,
            j!({"error": "Slow down.", "request_id": "req_1", "upgrade": "https://x/pricing"}),
        );
        h.push(("Retry-After", "30".into()));
        (s, h, b)
    });
    let err = client(&m).usage().unwrap_err();
    assert!(err.is_rate_limited());
    let api = err.api().unwrap();
    assert_eq!(api.retry_after, Some(Duration::from_secs(30)));
    assert_eq!(api.request_id.as_deref(), Some("req_1"));
    assert_eq!(api.upgrade.as_deref(), Some("https://x/pricing"));
    assert!(err.to_string().contains("429: Slow down."));
}

#[test]
fn each_status_helper() {
    for (code, check) in [
        (401, Error::is_unauthorized as fn(&Error) -> bool),
        (402, Error::is_payment_required),
        (404, Error::is_not_found),
        (429, Error::is_rate_limited),
    ] {
        let e = Error::Api(ApiError {
            status: code,
            message: String::new(),
            request_id: None,
            upgrade: None,
            retry_after: None,
        });
        assert!(check(&e), "{code}");
    }
}

#[test]
fn non_json_error_body_still_produces_a_useful_message() {
    let m = Mock::start(|_| {
        (
            502,
            vec![("X-Request-ID", "edge-9".into())],
            b"<html>Bad Gateway</html>".to_vec(),
        )
    });
    let err = client(&m).health().unwrap_err();
    assert!(err.to_string().contains("Bad Gateway"));
    assert_eq!(err.api().unwrap().request_id.as_deref(), Some("edge-9"));
}

// ---------------------------------------------------------------- the key

#[test]
fn key_is_sent_and_a_keyless_client_sends_none() {
    let m = Mock::start(|_| json(200, j!({"plan": "free", "paid": false})));
    client(&m).usage().unwrap();
    Client::builder().base_url(&m.url).build().usage().unwrap();
    let r = m.reqs();
    assert_eq!(r[0].headers["x-api-key"], KEY);
    assert!(!r[1].headers.contains_key("x-api-key"));
    assert!(r[0].headers["user-agent"].starts_with("best-tempmail-rust/"));
}

#[test]
fn the_key_never_reaches_debug_output() {
    let m = Mock::start(|_| json(200, j!({})));
    let c = client(&m);
    assert!(!format!("{c:?}").contains(KEY));
    assert!(!format!("{c:#?}").contains(KEY));
}

// ------------------------------------------------------------- timestamps

#[test]
fn space_timestamps_are_utc() {
    let t = Timestamp::parse("2026-11-17 14:03:38").unwrap();
    assert_eq!(t.unix(), 1_794_924_218);
    assert_eq!(
        Timestamp::parse("2026-11-17T19:03:38+05:00")
            .unwrap()
            .unix(),
        1_794_924_218
    );
    assert_eq!(
        Timestamp::parse("2026-11-17T14:03:38.250Z").unwrap().unix(),
        1_794_924_218
    );
    assert!(Timestamp::parse("yesterday").is_none());
    let inbox: Inbox = serde_json::from_value(
        j!({"address": "a@b", "created_at": "2026-11-17 14:03:38", "expires_at": null}),
    )
    .unwrap();
    assert_eq!(inbox.created_at.unwrap().unix(), 1_794_924_218);
    assert!(inbox.expires_at.is_none());
}

// --------------------------------------------------------------- webhooks

mod webhooks {
    use super::*;
    use best_tempmail::webhook;

    const SECRET: &str = "whsec_test";
    const BODY: &str = r#"{"event":"message.received","timestamp":1766829600,"address":"a@b.site","message":{"id":"m1","subject":"Hi"}}"#;

    // Signs with a small reference HMAC below, independent of the crate.
    fn sign(ts: &str, body: &str, secret: &str) -> String {
        let mut v = ts.as_bytes().to_vec();
        v.push(b'.');
        v.extend_from_slice(body.as_bytes());
        format!("v1,{}", b64(&hmac(secret.as_bytes(), &v)))
    }

    fn now() -> String {
        std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .to_string()
    }

    #[test]
    fn accepts_a_genuine_delivery() {
        let ts = now();
        let e = webhook::parse(SECRET, &ts, &sign(&ts, BODY, SECRET), BODY.as_bytes()).unwrap();
        assert_eq!(e.address, "a@b.site");
        assert_eq!(e.message.subject, "Hi");
    }

    #[test]
    fn rejects_tampering_wrong_secret_and_missing_headers() {
        let ts = now();
        let sig = sign(&ts, BODY, SECRET);
        assert!(webhook::parse(SECRET, &ts, &sig, BODY.replace("Hi", "Ho").as_bytes()).is_err());
        assert!(webhook::parse("other", &ts, &sig, BODY.as_bytes()).is_err());
        assert!(webhook::parse(SECRET, "", &sig, BODY.as_bytes()).is_err());
        assert!(webhook::parse("", &ts, &sig, BODY.as_bytes()).is_err());
    }

    #[test]
    fn rejects_a_replay_unless_the_check_is_off() {
        let old = (std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 3600)
            .to_string();
        let sig = sign(&old, BODY, SECRET);
        assert!(matches!(
            webhook::parse(SECRET, &old, &sig, BODY.as_bytes()),
            Err(Error::InvalidSignature(_))
        ));
        webhook::parse_with_tolerance(SECRET, &old, &sig, BODY.as_bytes(), Duration::ZERO).unwrap();
    }

    #[test]
    fn accepts_a_bare_signature() {
        let ts = now();
        let sig = sign(&ts, BODY, SECRET).replace("v1,", "");
        webhook::parse(SECRET, &ts, &sig, BODY.as_bytes()).unwrap();
    }

    #[test]
    fn known_signature_computed_by_node_crypto() {
        // crypto.createHmac("sha256", "whsec_test").update("1766829600." + BODY)
        // .digest("base64"), the library the server signs with.
        let sig = "v1,EQb7/NtzC0YwoxYyuSJqowVb4/YJYDvErWCVykNThJM=";
        let e = webhook::parse_with_tolerance(
            SECRET,
            "1766829600",
            sig,
            BODY.as_bytes(),
            Duration::ZERO,
        )
        .unwrap();
        assert_eq!(e.timestamp, 1_766_829_600);
    }

    // Small reference HMAC for the test, independent of the crate internals.
    fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut k = [0u8; 64];
        k[..key.len()].copy_from_slice(key);
        let mut i = Sha256::new();
        i.update(k.map(|b| b ^ 0x36));
        i.update(data);
        let mut o = Sha256::new();
        o.update(k.map(|b| b ^ 0x5c));
        o.update(i.finalize());
        o.finalize().into()
    }

    fn b64(d: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in d.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                s.push(if i <= c.len() {
                    T[(n >> (18 - 6 * i)) as usize & 63] as char
                } else {
                    '='
                });
            }
        }
        s
    }
}
