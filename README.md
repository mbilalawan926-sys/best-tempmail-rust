# best-tempmail for Rust

Disposable email inboxes for automated tests. Create a throwaway address, wait for the
email, and get the verification code or the link to click.

```toml
[dev-dependencies]
best-tempmail = "1"
```

```rust
use best_tempmail::{Client, ListOptions, WaitOptions};

#[test]
fn signup_sends_a_code() -> best_tempmail::Result<()> {
    let client = Client::new(std::env::var("BTM_API_KEY").unwrap_or_default());
    let inbox = client.test_inbox()?; // deleted when it goes out of scope, even on panic

    sign_up(&inbox.address);

    let code = client.wait_for_code(
        &inbox.address,
        &WaitOptions::new().filter(ListOptions::new().subject("verify")),
    )?;
    submit_code(&code);
    Ok(())
}
```

Get a key at [best-tempmail.com/api](https://best-tempmail.com/api). Without one the free tier
applies: 3 inboxes per day per IP, and code and link extraction answer 402.

The client is blocking and needs no async runtime. In an async test, call it from
`tokio::task::spawn_blocking`.

## These are real addresses on real domains

Most email-testing services are SMTP sandboxes: you point your own application's outgoing mail
at a fake server and read it back. That cannot test a signup on a site you do not control.
best-tempmail receives genuine internet mail at genuine public addresses, so a test can sign up
to a third-party service and get through its email verification.

## Waiting for mail

```rust
use std::time::Duration;

let opts = WaitOptions::new()
    .timeout(Duration::from_secs(90))
    .filter(ListOptions::new().from("github").has_code(true)); // skips the welcome email

let msg  = client.wait_for_message(&address, &opts)?;
let code = client.wait_for_code(&address, &opts)?;
let url  = client.wait_for_action_url(&address, &opts)?;
```

Three things these helpers do that a hand-written loop usually gets wrong:

1. **They look at mail that already arrived before waiting.** The long-poll endpoint signals mail
   *arriving* and cannot see a message that landed before the call. In a test the email often
   wins the race against your next line of code. The tests here use a mock that refuses to
   answer the long poll at all, and they fail if this check is removed.
2. **With a filter they poll the listing instead of long-polling**, because the long poll cannot
   filter and a welcome email often arrives a second before the verification email.
3. **The timeout is yours, not the server's.** One long poll is capped at 55 seconds; a 120-second
   timeout makes as many requests as it takes and really waits 120 seconds.

`wait_for_code` returns `Error::Extraction` if the mail arrived but held no code, rather than an
empty string your test would type into the form. `wait_for_otp` returns the full result (code,
confidence, candidates) as data instead.

## Searching an inbox

Filters run on the server and combine with AND:

```rust
let page = client.list_messages(&address, &ListOptions::new()
    .from("github").subject("verify").q("confirm your email")
    .to("+signup")                         // plus-addressing: you+signup@...
    .body("click below")
    .exclude_from("newsletter").exclude_subject("welcome")
    .attachment_name("invoice").attachment_type("pdf")
    .has_attachments(true).has_code(true).has_link(true)
    .since(std::time::SystemTime::now() - Duration::from_secs(3600))
    .order(best_tempmail::Order::Oldest).limit(50))?;

if page.messages.is_empty() && page.scan_limit_reached {
    // the search stopped looking; narrow it rather than concluding "nothing"
}
```

## Everything else

```rust
use best_tempmail::CreateInbox;

let inbox = client.create_inbox(&CreateInbox::new().domain("linsal.site").lifetime_minutes(120))?;
let batch = client.create_inboxes(20, None, None)?;      // paid plans, one per parallel test
client.inbox(&address)?;                                  // metadata
client.delete_inbox(&address)?;                           // safe to call twice
client.domains()?;

let msg = client.message(&address, &id)?;                 // text, html, attachments
for att in &msg.attachments {
    let file = client.download_attachment(&address, &msg.id, att)?; // checks the plan first
    std::fs::write(file.filename.as_deref().unwrap_or("attachment"), &file.data)?;
}

client.otp(&address, &id)?;                               // code, confidence, candidates
client.links(&address, &id)?.action_links();
client.usage()?;                                          // plan, hourly quota
```

## Webhooks

```rust
let reg = client.register_webhook("https://example.com/hooks/tempmail")?; // reg.secret, shown once

// in your handler, with the RAW body bytes:
let event = best_tempmail::webhook::parse(&secret, timestamp_header, signature_header, &body)?;
println!("{} got {}", event.address, event.message.subject);
```

The headers are `X-BTM-Timestamp` and `X-BTM-Signature`. `parse` rejects a bad signature or a
delivery older than five minutes. Without this check anyone who learns the URL could post fake
codes to your app.

## Errors

`best_tempmail::Error` covers API answers (`Error::Api` with status, request id, upgrade link
and retry-after), timeouts (`is_no_message()`), extraction misses, bad arguments and transport
failures. Helpers: `is_not_found()`, `is_rate_limited()`, `is_payment_required()`,
`is_unauthorized()`.

## Your key stays out of logs

`Client`'s `Debug` output never shows the key, and neither does a webhook registration's
secret, because test harnesses print values when something fails and CI logs are not private.

## Proxies

Set one explicitly with `Client::builder().proxy("http://proxy.corp:8080")`. It is not read
from the environment, because the HTTP library cannot honour `NO_PROXY`.

## Development

```bash
cargo test                                         # mocked tests
BTM_API_KEY=... cargo run --example live_check     # against the real API
```

MIT licensed.
