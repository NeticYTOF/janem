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
mod ask;
mod chore;
mod playing;
mod translate;
pub mod barred;
pub mod client;
pub mod config;
mod diary;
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
pub mod secret;
pub mod sign_in;
pub mod state;
pub mod store;
pub mod update;
pub mod voice;

pub use auth::TokenStore;
pub use login_driver::LoginDriver;
pub use barred::Barred;
pub use client::{Client, ClientEvent, Command, ConnectionState, Handle, kept_name};
pub use ask::{Ask, Row, SEARCH_HAS};
pub use chore::Chore;
pub use config::Config;
pub use error::{Error, ErrorClass};
pub use gateway::GatewaySignal;
pub use gifs::Gif;
pub use rest::Rest;
pub use search::{Query, search};
pub use sign_in::{LoginEvent, LoginRequest, Secret, SignIn};
pub use state::{Cache, CacheView, GuildSummary, Standing, Prompt, PromptOption, permission};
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

/// the most one file may weigh, in bytes, from anybody and anywhere
pub const MAX_UPLOAD_BYTES: u64 = 10 * MIB;

const MIB: u64 = 1024 * 1024;

/// how long a message from anybody can be, in characters
pub const MESSAGE_LIMIT: usize = 2000;

/// how much discord takes in one message, which depends on what the account has paid for and
/// how much the server has been boosted
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// how many characters a message can have
    pub message: usize,
    /// how many bytes each file on it can be
    pub file: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { message: MESSAGE_LIMIT, file: MAX_UPLOAD_BYTES }
    }
}

impl Limits {
    /// what the account brings along, by the kind of nitro it has
    pub(crate) fn of_account(premium_type: u64) -> Self {
        match premium_type {
            2 => Self { message: 4000, file: 500 * MIB },
            1 | 3 => Self { file: 50 * MIB, ..Self::default() },
            _ => Self::default(),
        }
    }

    /// how big a file a server takes from everybody in it
    pub(crate) fn of_server(premium_tier: u64, features: &[String]) -> u64 {
        let boosted = match premium_tier {
            2 => 50 * MIB,
            3 => 100 * MIB,
            _ => MAX_UPLOAD_BYTES,
        };
        let given = features.iter().filter_map(|feature| {
            let size = feature.strip_prefix("MAX_FILE_SIZE_")?.strip_suffix("_MB")?;
            Some(size.parse::<u64>().ok()?.saturating_mul(MIB))
        });
        given.fold(boosted, u64::max)
    }
}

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
