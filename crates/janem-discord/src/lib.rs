//! janem backend.
//!
//! Everything that talks to Discord lives here: the gateway connection, the rest
//! client with its rate limit buckets, the cache and the local store. Nothing in
//! this crate knows a terminal exists. The public surface is a command enum going
//! in and an event enum coming out, which is the whole contract the ui is allowed
//! to depend on. See `docs/architecture.md` and `docs/backend.md`.

#![forbid(unsafe_code)]

pub mod auth;
pub mod login_driver;
pub mod login_flow;
#[cfg(feature = "login")]
pub mod login_window;
pub mod client;
pub mod config;
pub mod error;
pub mod gateway;
pub mod gifs;
pub mod ids;
pub mod model;
mod password_login;
mod qr_login;
pub mod ratelimit;
pub mod rest;
pub mod search;
pub mod sign_in;
pub mod state;
pub mod store;
pub mod voice;

pub use auth::{LoginStep, TokenStore};
pub use login_driver::LoginDriver;
pub use login_flow::{LoginEnding, LoginWindow, capture_session};
pub use client::{Client, ClientEvent, Command, ConnectionState, Handle};
pub use config::Config;
pub use error::{Error, ErrorClass};
pub use gateway::GatewaySignal;
pub use gifs::Gif;
pub use rest::Rest;
pub use search::{Query, search};
pub use sign_in::{LoginEvent, LoginRequest, Secret, SignIn};
pub use state::{Cache, CacheView, GuildSummary};
pub use store::Store;
pub use voice::{VoiceState, VoiceTicket};
pub use ratelimit::{RateLimiter, Reservation};
pub use model::{
    AppCommand, Attachment, Channel, CommandOption, CurrentUser, Embed, Emoji, Guild, GuildFolder,
    Member, Message, Presence, Reaction, ReadState, Role, User, UserSettings,
};
pub use ids::{
    ApplicationId, AttachmentId, ChannelId, EmojiId, GuildId, MessageId, RoleId, UserId, WebhookId,
};

/// crate version, reported by `janem --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// the most one message's files may weigh, in bytes
///
/// discord takes more on a boosted server, and the server says how much when it
/// refuses, so this is the floor every server takes rather than a guess at the ceiling
pub const MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;

/// a size in the words a person reads
///
/// bytes under a megabyte are said in kilobytes, because "0 mb" is not a size, and a
/// megabyte is said with one decimal so a file that is just over a limit does not read
/// as if it were a whole megabyte over it
pub fn size_words(bytes: u64) -> String {
    let kib = bytes as f64 / 1024.0;
    if kib < 1024.0 {
        return format!("{kib:.0} kb");
    }
    format!("{:.1} mb", kib / 1024.0)
}
