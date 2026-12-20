//! janem binary: reads the config, authenticates, starts the backend and hands the
//! terminal to the ui. `janem probe` runs the backend with no ui at all, which is
//! how the gateway and rest layers get tested against the real discord, and
//! `janem --dump-frame 140x40` draws one frame of mock state and prints it, which
//! is how the interface is checked without a terminal.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use janem_discord::{Client, ClientEvent, Command, Config};
use janem_tui::{App, Theme};

#[derive(Parser)]
#[command(name = "janem", version, about = "a discord client that lives in your terminal")]
struct Cli {
    /// discord token; overrides the config file and JANEM_TOKEN
    #[arg(long, global = true)]
    token: Option<String>,

    /// config file to read instead of the default one
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// theme file to read instead of the default one
    #[arg(long, global = true)]
    theme: Option<PathBuf>,

    /// draw one frame of mock state at this size and print it, then exit
    #[arg(long, global = true, value_name = "WxH")]
    dump_frame: Option<String>,

    /// print the dumped frame with ansi colours
    #[arg(long, global = true)]
    ansi: bool,

    /// which screen to dump: main or login
    #[arg(long, global = true, default_value = "main")]
    screen: String,

    /// which login state to dump, when --screen login is used
    #[arg(long, global = true, default_value = "idle")]
    login_state: String,

    /// which overlay to dump above the screen
    #[arg(long, global = true)]
    overlay: Option<String>,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// run the interface
    Tui,
    /// run the backend headless and print the event stream
    Probe {
        /// stop after this many seconds instead of running until interrupted
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    if let Some(size) = &cli.dump_frame {
        let (width, height) = parse_size(size)?;
        let theme = load_theme(&cli.theme);
        let mut app = App::new(theme);
        app.snapshot = janem_tui::app::mock_snapshot();
        if cli.screen == "login" {
            app.screen = janem_tui::Screen::Login(match cli.login_state.as_str() {
                "opening" => janem_tui::app::LoginState::Opening,
                "waiting" => janem_tui::app::LoginState::Waiting,
                "capturing" => janem_tui::app::LoginState::Capturing,
                "failed" => janem_tui::app::LoginState::Failed(
                    "discord said the password was wrong".to_owned(),
                ),
                "blocked" => janem_tui::app::LoginState::Blocked(
                    "discord wants a code from a new device".to_owned(),
                ),
                _ => janem_tui::app::LoginState::Idle,
            });
        } else {
            app.enter_main();
        }
        if let Some(kind) = &cli.overlay {
            let kind = match kind.as_str() {
                "switcher" => janem_tui::app::OverlayKind::Switcher,
                "actions" => janem_tui::app::OverlayKind::Actions,
                "reactions" => janem_tui::app::OverlayKind::Reactions,
                "profile" => janem_tui::app::OverlayKind::Profile,
                "settings" => janem_tui::app::OverlayKind::Settings,
                "keymap" => janem_tui::app::OverlayKind::Keymap,
                "confirm" => janem_tui::app::OverlayKind::Confirm,
                _ => janem_tui::app::OverlayKind::Palette,
            };
            app.open_overlay(kind);
        }
        let text = if cli.ansi {
            janem_tui::dump_frame_ansi(&app, width, height)
        } else {
            janem_tui::dump_frame(&app, width, height)
        };
        print!("{text}");
        return Ok(());
    }

    let config = match &cli.config {
        Some(path) => Config::load(path)?,
        None => match Config::default_path() {
            Some(path) => Config::load(&path)?,
            None => Config::default(),
        },
    };

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    runtime.block_on(async move {
        match cli.command.unwrap_or(Cmd::Tui) {
            Cmd::Probe { seconds } => probe(cli.token, config, seconds).await,
            Cmd::Tui => {
                anyhow::bail!("the interface is not wired to the backend yet; run `janem --dump-frame 140x40` or `janem probe`")
            }
        }
    })
}

fn load_theme(path: &Option<PathBuf>) -> Theme {
    match path {
        Some(path) => {
            let (theme, warnings) = Theme::load(path);
            for warning in warnings {
                eprintln!("{warning}");
            }
            theme
        }
        None => Theme::default(),
    }
}

/// parse `140x40` into a size
fn parse_size(value: &str) -> anyhow::Result<(u16, u16)> {
    let (width, height) = value
        .split_once('x')
        .ok_or_else(|| anyhow::anyhow!("size must look like 140x40"))?;
    Ok((width.trim().parse()?, height.trim().parse()?))
}

/// run the backend with no interface and print what it does
async fn probe(token: Option<String>, config: Config, seconds: u64) -> anyhow::Result<()> {
    let token = resolve_token(token)?;
    let mut client = Client::spawn(config, token)?;
    println!("probe: connecting");

    let deadline = (seconds > 0)
        .then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(seconds));

    loop {
        let received = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, client.events.recv())
                .await
                .unwrap_or(None),
            None => client.events.recv().await,
        };

        let Some(event) = received else { break };

        match event {
            ClientEvent::Connection(state) => println!("connection: {state:?}"),
            ClientEvent::Ready { user, guilds } => {
                println!("ready as {} in {} guilds", user.username, guilds.len());
                let cache = client.handle.cache();
                if let Some(guild) = guilds.first() {
                    let channels = cache.read(|c| c.channels(guild.id).len());
                    println!("first guild: {} with {} channels", guild.name, channels);
                    let _ = client
                        .handle
                        .send(Command::FetchMembers { guild_id: guild.id, query: None })
                        .await;
                }
            }
            ClientEvent::MessageCreated { channel_id, message } => println!(
                "message in {channel_id} from {}: {}",
                message.author.username, message.content
            ),
            ClientEvent::Latency(duration) => println!("latency: {} ms", duration.as_millis()),
            ClientEvent::CommandFailed { nonce, error } => {
                println!("command failed ({nonce}): {} [{}]", error.message(), error.class())
            }
            ClientEvent::Error(error) => println!("error: {} [{}]", error.message(), error.class()),
            other => println!("{other:?}"),
        }
    }

    client.handle.shutdown();
    Ok(())
}

/// the token, in the order the docs promise: flag, then env
fn resolve_token(flag: Option<String>) -> anyhow::Result<String> {
    if let Some(token) = flag.filter(|t| !t.trim().is_empty()) {
        return Ok(token);
    }
    if let Ok(token) = std::env::var("JANEM_TOKEN")
        && !token.trim().is_empty()
    {
        return Ok(token);
    }
    anyhow::bail!("no token: pass --token, or set JANEM_TOKEN")
}
