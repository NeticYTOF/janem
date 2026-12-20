//! janem backend.
//!
//! Everything that talks to Discord lives here: the gateway connection, the rest
//! client with its rate limit buckets, the cache and the local store. Nothing in
//! this crate knows a terminal exists. The public surface is a command enum going
//! in and an event enum coming out, which is the whole contract the ui is allowed
//! to depend on. See `docs/architecture.md` and `docs/backend.md`.

#![forbid(unsafe_code)]

/// crate version, reported by `janem --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
