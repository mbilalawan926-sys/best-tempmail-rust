//! Disposable email inboxes for automated tests: create a real address, wait
//! for the email, and get the verification code or the link to click.
//!
//! ```no_run
//! use best_tempmail::{Client, ListOptions, WaitOptions};
//!
//! let client = Client::new(std::env::var("BTM_API_KEY").unwrap_or_default());
//! let inbox = client.test_inbox()?; // deleted when it goes out of scope
//!
//! // sign_up(&inbox.address);
//!
//! let code = client.wait_for_code(
//!     &inbox.address,
//!     &WaitOptions::new().filter(ListOptions::new().has_code(true)),
//! )?;
//! # Ok::<(), best_tempmail::Error>(())
//! ```
//!
//! Blocking, built on `ureq`, so it needs no async runtime. In an async test,
//! call it from `tokio::task::spawn_blocking`.

mod client;
mod error;
mod types;
pub mod webhook;

pub use client::{
    Client, ClientBuilder, CreateInbox, InboxGuard, ListOptions, Order, WaitOptions,
    DEFAULT_BASE_URL, DEFAULT_WAIT_TIMEOUT, MAX_BULK_INBOXES, MAX_LIST_LIMIT, MAX_LIST_OFFSET,
};
pub use error::{ApiError, Error, Result};
pub use types::*;
