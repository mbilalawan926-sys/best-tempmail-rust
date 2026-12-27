//! Checks this crate against the real API. One line per check; keeps going
//! after a failure so one break cannot hide the rest. Exits 1 if anything
//! failed.
//!
//!     BTM_API_KEY=... cargo run --example live_check
//!
//! What it cannot cover: nothing here sends an email to the inbox, so code and
//! link extraction on real mail are covered by the mocked tests only.

use best_tempmail::{Client, CreateInbox, ListOptions, Order, WaitOptions};
use std::time::{Duration, Instant, SystemTime};

fn main() {
    let key = std::env::var("BTM_API_KEY").unwrap_or_default();
    if key.is_empty() {
        eprintln!("BTM_API_KEY is not set; refusing to run a live check that would test nothing.");
        std::process::exit(1);
    }
    let client = Client::new(key.clone());
    let mut failures = 0;
    let mut check = |name: &str, r: Result<String, String>| match r {
        Ok(d) if d.is_empty() => println!("PASS  {name}"),
        Ok(d) => println!("PASS  {name}  ({d})"),
        Err(e) => {
            failures += 1;
            println!("FAIL  {name}: {e}")
        }
    };
    let s = |e: best_tempmail::Error| e.to_string();

    check("health", client.health().map(|_| String::new()).map_err(s));
    check(
        "usage with a key",
        client
            .usage()
            .map(|u| format!("plan {}", u.plan))
            .map_err(s),
    );
    check(
        "the key is not in debug output",
        if format!("{client:?}").contains(&key) {
            Err("key leaked".into())
        } else {
            Ok(String::new())
        },
    );

    let inbox = match client.create_inbox(&CreateInbox::new()) {
        Ok(i) => i,
        Err(e) => {
            println!("FAIL  create inbox: {e}");
            std::process::exit(1);
        }
    };
    let expiry_ok = inbox
        .expires_at
        .as_ref()
        .is_none_or(|t| t.system_time() > SystemTime::now());
    check(
        "create inbox",
        if expiry_ok {
            Ok(inbox.address.clone())
        } else {
            Err("expiry is in the past: UTC parsing is wrong".into())
        },
    );
    let a = inbox.address.as_str();

    check(
        "domains",
        client.domains().map_err(s).and_then(|d| {
            if d.is_empty() {
                Err("empty".into())
            } else {
                Ok(String::new())
            }
        }),
    );
    check(
        "inbox info",
        client.inbox(a).map_err(s).and_then(|i| {
            if i.address == a {
                Ok(String::new())
            } else {
                Err("mismatch".into())
            }
        }),
    );
    check(
        "empty listing",
        client
            .list_messages(a, &ListOptions::new())
            .map_err(s)
            .and_then(|l| {
                if l.messages.is_empty() {
                    Ok(String::new())
                } else {
                    Err("not empty".into())
                }
            }),
    );

    let every = ListOptions::new()
        .from("a")
        .subject("b")
        .q("c")
        .to("+x")
        .body("d")
        .exclude_from("e")
        .exclude_subject("f")
        .attachment_name("g")
        .attachment_type("pdf")
        .has_attachments(false)
        .has_code(true)
        .has_link(false)
        .since(SystemTime::now() - Duration::from_secs(3600))
        .order(Order::Oldest)
        .limit(5);
    check(
        "every search filter is accepted",
        client
            .list_messages(a, &every)
            .map(|_| String::new())
            .map_err(s),
    );

    let filtered = WaitOptions::new()
        .timeout(Duration::from_secs(3))
        .filter(ListOptions::new().subject("never"));
    check(
        "filtered wait times out cleanly",
        match client.wait_for_message(a, &filtered) {
            Err(e) if e.is_no_message() => Ok(String::new()),
            other => Err(format!("{other:?}")),
        },
    );

    let started = Instant::now();
    check(
        "unfiltered wait honours a timeout above 55s",
        match client.wait_for_message(a, &WaitOptions::new().timeout(Duration::from_secs(70))) {
            Err(e) if e.is_no_message() => {
                let w = started.elapsed().as_secs_f64();
                if w >= 69.0 {
                    Ok(format!(
                        "waited {w:.1}s across multiple long polls, then reported nothing"
                    ))
                } else {
                    Err(format!("gave up after {w:.1}s"))
                }
            }
            other => Err(format!("{other:?}")),
        },
    );

    check(
        "unknown message is a 404",
        match client.message(a, "nope") {
            Err(e) if e.is_not_found() => Ok(String::new()),
            other => Err(format!("{other:?}")),
        },
    );
    check(
        "delete inbox",
        client.delete_inbox(a).map(|_| String::new()).map_err(s),
    );
    check(
        "delete again is not an error",
        client.delete_inbox(a).map(|_| String::new()).map_err(s),
    );

    if failures == 0 {
        println!("\nALL PASSED");
    } else {
        println!("\n{failures} FAILED");
        std::process::exit(1);
    }
}
