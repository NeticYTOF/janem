//! janem binary: reads the config, finds a session, starts the backend and hands
//! the terminal to the ui.
//!
//! `janem tui --mock` runs the interface against mock state with no account and no
//! network, `janem probe` runs the backend with no interface, and
//! `janem --dump-frame 140x40` draws one frame and prints it.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use janem_discord::{Client, ClientEvent, Command, Config, TokenStore};
use janem_tui::{Action, App, LoginState, Screen, Theme};

#[derive(Parser)]
#[command(name = "janem", version, about = "a discord client that lives in your terminal")]
struct Cli {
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
    Tui {
        /// draw mock state instead of connecting to discord
        #[arg(long)]
        mock: bool,
    },
    /// run the backend headless and print the event stream
    Probe {
        /// discord session token; normally read from the secure store
        #[arg(long)]
        token: Option<String>,
        /// stop after this many seconds instead of running until interrupted
        #[arg(long, default_value_t = 0)]
        seconds: u64,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let theme = load_theme(&cli.theme);

    if let Some(size) = &cli.dump_frame {
        let (width, height) = parse_size(size)?;
        let mut app = App::new(theme);
        app.snapshot = janem_tui::app::mock_snapshot();
        if cli.screen == "login" {
            app.screen = Screen::Login(match cli.login_state.as_str() {
                "opening" => LoginState::Opening,
                "waiting" => LoginState::Waiting,
                "capturing" => LoginState::Capturing,
                "failed" => LoginState::Failed("discord said the password was wrong".to_owned()),
                "blocked" => LoginState::Blocked("discord wants a code from a new device".to_owned()),
                _ => LoginState::Idle,
            });
        } else {
            app.enter_main();
        }
        if let Some(kind) = &cli.overlay {
            app.open_overlay(overlay_kind(kind));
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

    match cli.command.unwrap_or(Cmd::Tui { mock: false }) {
        Cmd::Tui { mock } => run_tui(theme, config, mock),
        Cmd::Probe { token, seconds } => {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            runtime.block_on(probe(token, config, seconds))
        }
    }
}

/// the interface, against mock state or against discord
fn run_tui(theme: Theme, config: Config, mock: bool) -> anyhow::Result<()> {
    let mut app = App::new(theme);

    if mock {
        app.snapshot = janem_tui::app::mock_snapshot();
        app.enter_main();
        janem_tui::run(&mut app, None, |_app, _action| None)?;
        return Ok(());
    }

    let token = TokenStore::Secure
        .load()
        .or_else(|_| TokenStore::File.load())?;

    let Some(token) = token else {
        app.screen = Screen::Login(LoginState::Idle);
        janem_tui::run(&mut app, None, |app, action| {
            if action == Action::Login {
                app.screen = Screen::Login(LoginState::Failed(
                    "the sign-in window is the next thing being built".to_owned(),
                ));
            }
            None
        })?;
        return Ok(());
    };

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let janem_discord::Client { handle, events } = Client::spawn(config, token)?;
    let mut live = janem_tui::Live::new(handle.cache().clone(), events);
    let send_handle = handle.clone();
    let runtime_handle = runtime.handle().clone();

    app.enter_main();
    janem_tui::run(&mut app, Some(&mut live), move |app, action| match action {
        Action::Send(text) => {
            let channel = app
                .selected_channel()
                .and_then(|row| row.id.parse::<u64>().ok())
                .map(janem_discord::ChannelId);
            match channel {
                Some(channel_id) => {
                    let nonce = format!("local-{}", app.snapshot.messages.len());
                    let command = Command::SendMessage {
                        nonce,
                        channel_id,
                        content: text,
                        reply_to: None,
                    };
                    match runtime_handle.block_on(send_handle.send(command)) {
                        Ok(()) => None,
                        Err(err) => Some(format!("could not send: {}", err.message())),
                    }
                }
                None => Some("pick a channel first".to_owned()),
            }
        }
        _ => None,
    })?;

    handle.shutdown();
    Ok(())
}

fn overlay_kind(kind: &str) -> janem_tui::OverlayKind {
    match kind {
        "switcher" => janem_tui::OverlayKind::Switcher,
        "actions" => janem_tui::OverlayKind::Actions,
        "reactions" => janem_tui::OverlayKind::Reactions,
        "profile" => janem_tui::OverlayKind::Profile,
        "settings" => janem_tui::OverlayKind::Settings,
        "keymap" => janem_tui::OverlayKind::Keymap,
        "confirm" => janem_tui::OverlayKind::Confirm,
        _ => janem_tui::OverlayKind::Palette,
    }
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
    let token = match token {
        Some(token) => token,
        None => TokenStore::Secure
            .load()
            .or_else(|_| TokenStore::File.load())?
            .ok_or_else(|| anyhow::anyhow!("no session saved yet, run `janem tui` to sign in"))?,
    };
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
