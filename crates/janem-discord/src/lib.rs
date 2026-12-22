//! janem backend.
//!
//! Everything that talks to Discord lives here: the gateway connection, the rest
//! client with its rate limit buckets, the cache and the local store. Nothing in
//! this crate knows a terminal exists. The public surface is a command enum going
//! in and an event enum coming out, which is the whole contract the ui is allowed
//! to depend on. See `docs/architecture.md` and `docs/backend.md`.

#![forbid(unsafe_code)]

pub mod auth;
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
pub mod ratelimit;
pub mod rest;
pub mod search;
pub mod state;
pub mod store;
pub mod voice;

pub use auth::{LoginStep, TokenStore};
pub use login_flow::{LoginEnding, LoginWindow, capture_session};
pub use client::{Client, ClientEvent, Command, ConnectionState, Handle};
pub use config::Config;
pub use error::{Error, ErrorClass};
pub use gateway::GatewaySignal;
pub use gifs::Gif;
pub use rest::Rest;
pub use search::{Query, search};
pub use state::{Cache, CacheView, GuildSummary};
pub use store::Store;
pub use voice::{VoiceState, VoiceTicket};
pub use ratelimit::{RateLimiter, Reservation};
pub use model::{
    AppCommand, Attachment, Channel, CommandOption, CurrentUser, Embed, Emoji, Guild, Member,
    Message, Presence, Reaction, ReadState, Role, User,
};
pub use ids::{
    ApplicationId, AttachmentId, ChannelId, EmojiId, GuildId, MessageId, RoleId, UserId, WebhookId,
};

/// crate version, reported by `janem --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
