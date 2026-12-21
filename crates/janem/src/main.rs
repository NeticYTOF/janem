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
use std::time::Duration;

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

    /// put this text in the composer before drawing, for checking the suggestions
    #[arg(long, global = true)]
    composer: Option<String>,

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
    /// list the microphones and speakers this machine has, for naming one in a call
    #[cfg(feature = "audio")]
    Devices,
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

/// a nonce for one command, unique within the session
fn nonce() -> String {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_micros())
        .unwrap_or(0);
    format!("local-{micros}")
}

fn main() -> anyhow::Result<()> {
    // the window process: the binary re-runs itself as the sign-in window, so the
    // webview's memory goes when the window closes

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
        if let Some(text) = &cli.composer {
            app.composer = text.clone();
            app.editing = true;
            janem_tui::suggest(&mut app);
        }
        if let Some(kind) = &cli.overlay {
            // the typed overlays open the way the app opens them, so the frame is
            // the one a person actually sees
            if kind == "prompt" {
                app.edit_activity();
            } else {
                app.open_overlay(overlay_kind(kind));
            }
        }
        let text = if cli.ansi {
            janem_tui::dump_frame_ansi(&app, width, height)
        } else {
            janem_tui::dump_frame(&app, width, height)
        };
        print!("{text}");
        return Ok(());
    }

    // the path is kept as well as the contents, because the settings screen writes
    // back to the same file the next start will read
    let config_path = cli.config.clone().or_else(Config::default_path);
    let config = match &config_path {
        Some(path) => Config::load(path)?,
        None => Config::default(),
    };

    match cli.command.unwrap_or(Cmd::Tui { mock: false }) {
        Cmd::Tui { mock } => run_tui(theme, config, config_path, mock),
        #[cfg(feature = "audio")]
        Cmd::Devices => list_devices(),
        Cmd::Probe { token, seconds } => {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            runtime.block_on(probe(token, config, seconds))
        }
    }
}


/// print the microphones and speakers, and say which one a call will use when nobody
/// names one. a person who cannot hear anybody should be able to find out why with one
/// command instead of guessing at their machine.
#[cfg(feature = "audio")]
fn list_devices() -> anyhow::Result<()> {
    let (inputs, outputs) = janem_discord::voice::audio::devices()?;
    println!("microphones");
    if inputs.is_empty() {
        println!("  none. a call cannot send sound without one");
    }
    for (index, name) in inputs.iter().enumerate() {
        let mark = if index == 0 { "  (default)" } else { "" };
        println!("  {}. {name}{mark}", index + 1);
    }
    println!("speakers");
    if outputs.is_empty() {
        println!("  none. a call cannot play sound without one");
    }
    for (index, name) in outputs.iter().enumerate() {
        let mark = if index == 0 { "  (default)" } else { "" };
        println!("  {}. {name}{mark}", index + 1);
    }
    println!();
    println!("a call uses the default of each. to name another, put it in the config:");
    println!("  [voice]");
    println!("  input = \"the microphone name\"");
    println!("  output = \"the speaker name\"");
    Ok(())
}

/// the interface, against mock state or against discord
fn run_tui(
    theme: Theme,
    config: Config,
    config_path: Option<std::path::PathBuf>,
    mock: bool,
) -> anyhow::Result<()> {
    let mut app = App::new(theme);
    // the keys are a file, so they are read before the first frame is drawn
    app.load_keymap();
    // and the settings screen edits the same config the backend was started from
    app.config_path = config_path;
    app.settings = janem_tui::app::Settings {
        status: config.presence.status.clone(),
        activity: config.presence.activity.clone(),
        messages_per_channel: config.messages_per_channel,
        // which channel was last read in each server, straight out of the ui table
        last_channels: config
            .ui
            .get("last_channels")
            .and_then(|value| value.as_table())
            .map(|table| {
                table
                    .iter()
                    .filter_map(|(guild, channel)| {
                        Some((guild.clone(), channel.as_str()?.to_owned()))
                    })
                    .collect()
            })
            .unwrap_or_default(),
    };

    if mock {
        app.snapshot = janem_tui::app::mock_snapshot();
        app.enter_main();
        janem_tui::run(&mut app, None, |_app, _action| None)?;
        return Ok(());
    }

    // the settings screen shows the real paths, so they are set once here
    app.paths = (
        Config::default_path().map(|path| path.to_string_lossy().into_owned()),
        config.cache_path().ok().map(|path| path.to_string_lossy().into_owned()),
    );

    let mut runtime: Option<tokio::runtime::Runtime> = None;
    let mut handle: Option<janem_discord::Handle> = None;
    let mut live: Option<janem_tui::Live> = None;

    match load_token()? {
        Some(token) => {
            let started = start_backend(&config, token)?;
            runtime = Some(started.0);
            handle = Some(started.1);
            live = Some(started.2);
            app.enter_main();
        }
        None => app.screen = Screen::Login(LoginState::Idle),
    }

    loop {
        let sender = handle.clone();
        let runtime_handle = runtime.as_ref().map(|runtime| runtime.handle().clone());
        let outcome = janem_tui::run(&mut app, live.as_mut(), move |app, action| match action {
            Action::Send(text) => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let channel = app
                    .selected_channel()
                    .and_then(|row| row.id.parse::<u64>().ok())
                    .map(janem_discord::ChannelId);
                match channel {
                    Some(channel_id) => {
                        let nonce = format!("local-{}", app.snapshot.messages.len());
                        let reply_to = app
                            .reply_to
                            .take()
                            .and_then(|(id, _)| id.parse::<u64>().ok())
                            .map(janem_discord::MessageId);
                        let command = Command::SendMessage {
                            nonce,
                            channel_id,
                            content: text,
                            reply_to,
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not send: {}", err.message())),
                        }
                    }
                    None => Some("pick a channel first".to_owned()),
                }
            }
            Action::SelectChannel(id) => {
                // the channel being read is remembered per server, so opening a server
                // later goes back to it
                app.remember_channel(&id);
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match id.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::FetchHistory {
                            channel_id: janem_discord::ChannelId(raw),
                            before: None,
                            limit: 50,
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not load history: {}", err.message())),
                        }
                    }
                    Err(_) => None,
                }
            }
            Action::Edit { channel, message, body } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be edited".to_owned());
                };
                let command = Command::EditMessage {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    content: body,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not save the edit: {}", err.message())),
                }
            }
            Action::Delete { channel, message } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be deleted".to_owned());
                };
                let command = Command::DeleteMessage {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not delete: {}", err.message())),
                }
            }
            Action::React { channel, message, emoji } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot be reacted to".to_owned());
                };
                let command = Command::AddReaction {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    emoji,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not react: {}", err.message())),
                }
            }
            Action::FetchAttachment { message_id, url, filename } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(message_id) = message_id.parse::<u64>() else {
                    return Some("that message has no id to hang a file on".to_owned());
                };
                let command = Command::FetchAttachment {
                    nonce: nonce(),
                    message_id: janem_discord::MessageId(message_id),
                    url,
                    filename,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not fetch that file: {}", err.message())),
                }
            }
            Action::OpenThread { id, .. } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match id.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::FetchHistory {
                            channel_id: janem_discord::ChannelId(raw),
                            before: None,
                            limit: 50,
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not open that thread: {}", err.message())),
                        }
                    }
                    Err(_) => Some("that thread has no id".to_owned()),
                }
            }
            Action::FetchPins { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match channel.parse::<u64>() {
                    Ok(raw) => {
                        let command = Command::FetchPins {
                            nonce: nonce(),
                            channel_id: janem_discord::ChannelId(raw),
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not load pins: {}", err.message())),
                        }
                    }
                    Err(_) => Some("pick a channel first".to_owned()),
                }
            }
            Action::FetchDirectMessages => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    // not connected yet: let the next frame ask again
                    app.dm_requested = false;
                    return None;
                };
                let command = Command::FetchDirectMessages { nonce: nonce() };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => {
                        app.dm_requested = false;
                        Some(format!("could not load direct messages: {}", err.message()))
                    }
                }
            }
            Action::Ack { channel, message } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::AckMessage {
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                };
                // a failed ack is not worth a notice: the badge simply stays
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::OpenUrl { url } => {
                // the same shell call a terminal would make; a failure is worth
                // saying out loud because the person pressed a key and nothing happened
                let opened = if cfg!(windows) {
                    std::process::Command::new("cmd")
                        .args(["/C", "start", "", &url])
                        .spawn()
                } else if cfg!(target_os = "macos") {
                    std::process::Command::new("open").arg(&url).spawn()
                } else {
                    std::process::Command::new("xdg-open").arg(&url).spawn()
                };
                match opened {
                    Ok(_) => None,
                    Err(err) => Some(format!("could not open that: {err}")),
                }
            }
            Action::SendAttachment { path, content } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let channel = app
                    .selected_channel()
                    .and_then(|row| row.id.parse::<u64>().ok())
                    .map(janem_discord::ChannelId);
                let Some(channel_id) = channel else {
                    return Some("pick a channel first".to_owned());
                };
                let reply_to = app
                    .reply_to
                    .take()
                    .and_then(|(id, _)| id.parse::<u64>().ok())
                    .map(janem_discord::MessageId);
                let command = Command::SendAttachment {
                    nonce: nonce(),
                    channel_id,
                    path,
                    content,
                    reply_to,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not send that file: {}", err.message())),
                }
            }
            Action::LoadOlder { channel, before } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(before_id)) = (channel.parse::<u64>(), before.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::FetchHistory {
                    channel_id: janem_discord::ChannelId(channel_id),
                    before: Some(janem_discord::MessageId(before_id)),
                    limit: 50,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load older messages: {}", err.message())),
                }
            }
            Action::OpenDirectMessage { user } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match user.parse::<u64>() {
                    Ok(id) => {
                        let command = Command::OpenDirectMessage {
                            nonce: nonce(),
                            user_id: janem_discord::ids::UserId(id),
                        };
                        match runtime_handle.block_on(sender.send(command)) {
                            Ok(()) => None,
                            Err(err) => Some(format!("could not open that dm: {}", err.message())),
                        }
                    }
                    Err(_) => Some("that member has no id".to_owned()),
                }
            }
            Action::Search { channel, query } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return None;
                };
                let command = Command::Search {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    query,
                    limit: 50,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::MutePerson { user_id, muted } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let _ = runtime_handle.block_on(sender.send(Command::MutePerson { user_id, muted }));
                None
            }
            Action::PersonVolume { user_id, louder } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let _ = runtime_handle
                    .block_on(sender.send(Command::PersonVolume { user_id, louder }));
                None
            }
            Action::ShareScreen { on } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so there is nothing to share to".to_owned());
                };
                if app.voice.is_none() {
                    return Some("screen share needs a call: join a voice channel first".to_owned());
                }
                let _ = runtime_handle.block_on(sender.send(Command::ShareScreen { on }));
                None
            }
            Action::VotePoll { message, answer } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the vote was not sent".to_owned());
                };
                let Some(channel) = app.selected_channel().map(|row| row.id.clone()) else {
                    return Some("the vote needs a channel".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return None;
                };
                let command = Command::VotePoll {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    answer,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::SignOut => {
                // the session lives in the platform's own store, and this is the only
                // thing that ever removes it. the running connection stays up until
                // janem is restarted, and the notice says so rather than pretending
                match janem_discord::auth::TokenStore::default().clear() {
                    Ok(()) => {
                        app.notice = Some(
                            "signed out: the session was forgotten, restart janem and the login window opens"
                                .to_owned(),
                        );
                    }
                    Err(error) => {
                        return Some(format!("could not sign out: {}", error.message()));
                    }
                }
                None
            }
            Action::JoinVoice { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so voice cannot join".to_owned());
                };
                let Some(guild) = app
                    .selected_guild()
                    .map(|row| row.id.clone())
                    .filter(|id| id != "dm")
                    .and_then(|id| id.parse::<u64>().ok())
                else {
                    return Some("voice needs a server channel".to_owned());
                };
                let channel_id = match &channel {
                    Some(id) => match id.parse::<u64>() {
                        Ok(id) => Some(janem_discord::ChannelId(id)),
                        Err(_) => return Some("that channel cannot be joined".to_owned()),
                    },
                    None => None,
                };
                let command = Command::JoinVoice {
                    guild_id: janem_discord::GuildId(guild),
                    channel_id,
                    self_mute: false,
                    self_deaf: false,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::CreateForumPost { forum, title, body, tags } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the post was not sent".to_owned());
                };
                let Ok(forum_id) = forum.parse::<u64>() else {
                    return None;
                };
                let command = Command::CreateForumPost {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(forum_id),
                    title,
                    body,
                    tags,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::FetchForumPosts { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the posts are not here".to_owned());
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchForumPosts {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::FetchCommands { channel } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return None;
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchCommands {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::RunCommand { name, args } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the command did not run".to_owned());
                };
                let Some(channel) = app.selected_channel().map(|row| row.id.clone()) else {
                    return Some("no channel is selected".to_owned());
                };
                let Ok(channel_id) = channel.parse::<u64>() else {
                    return Some("this channel cannot run commands".to_owned());
                };
                let guild = app
                    .selected_guild()
                    .map(|row| row.id.clone())
                    .filter(|id| id != "dm")
                    .and_then(|id| id.parse::<u64>().ok())
                    .map(janem_discord::GuildId);
                let command = Command::RunCommand {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    guild_id: guild,
                    name,
                    args,
                };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::SearchGifs { query } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so there are no gifs".to_owned());
                };
                let command = Command::SearchGifs { nonce: nonce(), query };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::SetPresence { status, activity } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet, so the new status waits".to_owned());
                };
                let command = Command::SetPresence { status, activity };
                let _ = runtime_handle.block_on(sender.send(command));
                None
            }
            Action::AckGuild { guild } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                match guild.parse::<u64>() {
                    Ok(id) => {
                        let command = Command::AckGuild {
                            nonce: nonce(),
                            guild_id: janem_discord::GuildId(id),
                        };
                        let _ = runtime_handle.block_on(sender.send(command));
                        None
                    }
                    Err(_) => None,
                }
            }
            Action::CreateThread { channel, message, name } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let (Ok(channel_id), Ok(message_id)) = (channel.parse::<u64>(), message.parse::<u64>())
                else {
                    return Some("that message cannot start a thread".to_owned());
                };
                let command = Command::CreateThread {
                    nonce: nonce(),
                    channel_id: janem_discord::ChannelId(channel_id),
                    message_id: janem_discord::MessageId(message_id),
                    name,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not start that thread: {}", err.message())),
                }
            }
            Action::FetchMembers { guild, after } => {
                let (Some(sender), Some(runtime_handle)) = (sender.as_ref(), runtime_handle.as_ref())
                else {
                    return Some("not connected yet".to_owned());
                };
                let Ok(guild_id) = guild.parse::<u64>() else {
                    return None;
                };
                let command = Command::FetchMembers {
                    guild_id: janem_discord::GuildId(guild_id),
                    query: None,
                    after: after.and_then(|id| id.parse::<u64>().ok()).map(janem_discord::ids::UserId),
                    limit: 100,
                };
                match runtime_handle.block_on(sender.send(command)) {
                    Ok(()) => None,
                    Err(err) => Some(format!("could not load members: {}", err.message())),
                }
            }
            _ => None,
        })?;

        match outcome {
            janem_tui::Outcome::Quit => break,
            janem_tui::Outcome::Login => {
                app.screen = Screen::Login(LoginState::Opening);
                match sign_in() {
                    Ok(token) => {
                        app.screen = Screen::Login(LoginState::Capturing);
                        let started = start_backend(&config, token)?;
                        runtime = Some(started.0);
                        handle = Some(started.1);
                        live = Some(started.2);
                        app.enter_main();
                    }
                    Err(step) => app.screen = Screen::Login(step),
                }
            }
        }
    }

    if let Some(handle) = &handle {
        handle.shutdown();
    }
    Ok(())
}

/// the session, from the secure store or the per-user file
/// the session, from the platform's store and nowhere else
///
/// no file, no environment variable, no argument: one place a session lives, so
/// there is one place to look when it should be gone
fn load_token() -> anyhow::Result<Option<String>> {
    Ok(TokenStore::Secure.load()?)
}

/// open the sign-in window and store what it captures
fn sign_in() -> Result<String, LoginState> {
    let ending = sign_in_window(Duration::from_secs(900))
        .map_err(|err| LoginState::Failed(err.message()))?;
    match ending {
        janem_discord::LoginEnding::SignedIn(token) => {
            // straight into the platform's store, then the value goes out of scope
            // with the window: nothing prints it, nothing logs it, nothing returns it
            TokenStore::Secure.save(&token).map_err(|err| {
                LoginState::Failed(format!(
                    "the session could not be stored securely, so it was not kept: {}",
                    err.message()
                ))
            })?;
            Ok(token)
        }
        janem_discord::LoginEnding::ClosedEarly => Err(LoginState::Failed(
            "the window was closed before sign in finished".to_owned(),
        )),
        janem_discord::LoginEnding::TimedOut => Err(LoginState::Failed(
            "the sign-in window was open too long, try again".to_owned(),
        )),
    }
}

#[cfg(feature = "login")]
fn sign_in_window(timeout: Duration) -> Result<janem_discord::LoginEnding, janem_discord::Error> {
    janem_discord::login_window::capture(timeout)
}

#[cfg(not(feature = "login"))]
fn sign_in_window(_timeout: Duration) -> Result<janem_discord::LoginEnding, janem_discord::Error> {
    Err(janem_discord::Error::Internal(
        "this build has no sign-in window".to_owned(),
    ))
}

/// start the backend and the pieces the interface reads from it
fn start_backend(
    config: &Config,
    token: String,
) -> anyhow::Result<(
    tokio::runtime::Runtime,
    janem_discord::Handle,
    janem_tui::Live,
)> {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let janem_discord::Client { handle, events } = Client::spawn(config.clone(), token)?;
    let live = janem_tui::Live::new(handle.cache().clone(), events);
    Ok((runtime, handle, live))
}

fn overlay_kind(kind: &str) -> janem_tui::OverlayKind {
    match kind {
        "switcher" => janem_tui::OverlayKind::Switcher,
        "actions" => janem_tui::OverlayKind::Actions,
        "pins" => janem_tui::OverlayKind::Pins,
        "inbox" => janem_tui::OverlayKind::Inbox,
        "search" => janem_tui::OverlayKind::Search,
        "reactions" => janem_tui::OverlayKind::Reactions,
        "profile" => janem_tui::OverlayKind::Profile,
        "settings" => janem_tui::OverlayKind::Settings,
        "keymap" => janem_tui::OverlayKind::Keymap,
    "choice" => janem_tui::OverlayKind::Choice,
    "prompt" => janem_tui::OverlayKind::Prompt,
    "gifs" => janem_tui::OverlayKind::Gifs,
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
            .load()?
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
                        .send(Command::FetchMembers {
                            guild_id: guild.id,
                            query: None,
                            after: None,
                            limit: 100,
                        })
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
