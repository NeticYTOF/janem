//! What a busy account weighs: how much memory it takes, and what an update costs.
//!
//! `cargo run --release --example weigh -p janem-tui [-- huge]`. Everything is made up: sixty
//! servers of forty channels, a big one with three thousand people in it, and a day's talk.
//! `huge` is two hundred servers, one of them with five hundred channels, a thousand threads
//! and twenty five thousand people, and a channel read back as far as it goes.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use janem_discord::{Cache, CacheView, Channel, ChannelId, ConnectionState, GuildId};
use janem_tui::app::App;
use janem_tui::{Look, Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;

struct Counted;
static HELD: AtomicUsize = AtomicUsize::new(0);
static ASKED: AtomicUsize = AtomicUsize::new(0);

// counting is all this adds: every call goes straight through to the system's own
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(layout.size(), Relaxed);
        ASKED.fetch_add(layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTED: Counted = Counted;

const MB: f64 = 1048576.0;

fn user(id: usize) -> serde_json::Value {
    json!({ "id": (id + 1).to_string(), "username": format!("person{id}"), "global_name": format!("Person {id}"),
        "avatar": "0123456789abcdef0123456789abcdef", "discriminator": "0" })
}

fn main() {
    let start = HELD.load(Relaxed);
    let huge = std::env::args().any(|arg| arg == "huge");
    let (servers, crowd) = if huge { (200, 25_000) } else { (60, 3000) };
    let mut cache = Cache::new();
    cache.open(ChannelId(1000));
    cache.apply("READY", &json!({ "user": user(0), "guilds": [] })).expect("ready");
    for guild in 1..=servers {
        let channels: Vec<_> = (0..if huge && guild == 1 { 500 } else { 40usize })
            .map(|n| json!({ "id": (guild * 1000 + n).to_string(), "guild_id": guild.to_string(), "type": if n % 25 == 24 { 4 } else { 0 },
                "name": format!("channel-{n}"), "position": n, "last_message_id": "99999999" }))
            .collect();
        let roles: Vec<_> = (0..30)
            .map(|n| json!({ "id": (guild * 100 + n).to_string(), "name": format!("role {n}"), "position": n, "color": n * 999, "permissions": "0" }))
            .collect();
        cache
            .apply("GUILD_CREATE", &json!({ "id": guild.to_string(), "name": format!("server {guild}"), "channels": channels, "roles": roles }))
            .expect("a server");
    }
    let members: Vec<_> = (0..crowd)
        .map(|n| json!({ "user": user(n), "roles": [(100 + n % 30).to_string(), (100 + n % 7).to_string()], "joined_at": "2026-01-01T00:00:00+00:00" }))
        .collect();
    cache.apply("GUILD_MEMBERS_CHUNK", &json!({ "guild_id": "1", "members": members })).expect("members");
    drop(members);
    let people = HELD.load(Relaxed) - start;

    // four hundred channels with something said in them, the first of them being read
    let mut id = 1_000_000usize;
    for round in 0..200 {
        for at in 0..400usize {
            id += 1;
            let channel = (at / 40 + 1) * 1000 + at % 40;
            cache
                .apply("MESSAGE_CREATE", &json!({ "id": id.to_string(), "channel_id": channel.to_string(), "author": user(id % crowd),
                    "content": format!("message {round} about how the backup went last night, and what is left to do"),
                    "timestamp": "2026-12-20T17:00:00+00:00", "type": 0, "mentions": [] }))
                .expect("a message");
        }
    }
    if huge {
        for _ in 0..1200 {
            id += 1;
            cache
                .apply("MESSAGE_CREATE", &json!({ "id": id.to_string(), "channel_id": "1000", "author": user(id % crowd),
                    "content": "a **long** talk with `code` in it and https://example.com/a/link, over and over again until it wraps onto a second line and then some more of it",
                    "timestamp": "2026-12-20T17:00:00+00:00", "type": 0, "mentions": [] }))
                .expect("a message");
        }
    }
    let all = HELD.load(Relaxed) - start;
    println!("people and channels {:>7.1} MB", people as f64 / MB);
    println!("messages            {:>7.1} MB", (all - people) as f64 / MB);

    let threads: Vec<Channel> = (0..if huge { 1000 } else { 20 })
        .map(|n| {
            let thread = json!({ "id": (5_000_000 + n).to_string(), "guild_id": "1", "type": 11, "name": format!("thread {n}"),
                "parent_id": (1000 + n % 40).to_string(), "last_message_id": "99999999" });
            serde_json::from_value(thread).expect("a thread")
        })
        .collect();
    let view = CacheView::new(cache);
    let build = |people| janem_tui::adapter::snapshot(&view, &[], &threads, Some(GuildId(1)), Some(ChannelId(1000)), &ConnectionState::Ready, None, people);
    let mut people = build(None).members;
    for (name, keep) in [("a new message", true), ("somebody came online", false)] {
        let asked = ASKED.load(Relaxed);
        let clock = Instant::now();
        for _ in 0..10 {
            people = build(keep.then(|| std::mem::take(&mut people))).members;
        }
        println!(
            "{name:<20}{:>7.1} ms, passing through {:.1} MB",
            clock.elapsed().as_secs_f64() * 100.0,
            (ASKED.load(Relaxed) - asked) as f64 / MB / 10.0
        );
    }

    let mut app = App::new(Theme::of(Look::Marble));
    app.snapshot = build(Some(people));
    app.enter_main();
    app.scenery = true;
    app.message_index = app.snapshot.messages.len().saturating_sub(1);
    frame("one frame", &app);
    let people = std::mem::take(&mut app.snapshot.members);
    frame("  without people", &app);
    app.snapshot.members = people;
    app.snapshot.messages.drain(..app.snapshot.messages.len().saturating_sub(12));
    app.message_index = 11;
    frame("  with 12 messages", &app);
    println!("everything          {:>7.1} MB", (HELD.load(Relaxed) - start) as f64 / MB);
}

fn frame(name: &str, app: &App) {
    let mut terminal = Terminal::new(TestBackend::new(130, 36)).expect("a terminal");
    let mut draw = |times: usize| {
        for _ in 0..times {
            app.motion.advance(1000.0 / 60.0);
            terminal.draw(|frame| janem_tui::ui::draw(frame, app)).expect("a frame");
        }
    };
    draw(20);
    let asked = ASKED.load(Relaxed);
    let clock = Instant::now();
    draw(60);
    println!(
        "{name:<19} {:>7.1} ms, passing through {:.2} MB",
        clock.elapsed().as_secs_f64() * 1000.0 / 60.0,
        (ASKED.load(Relaxed) - asked) as f64 / MB / 60.0
    );
}
