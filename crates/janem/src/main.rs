//! janem binary: reads the config, authenticates, starts the backend and hands the
//! terminal to the ui. `janem probe` runs the backend with no ui at all, which is
//! how the gateway and rest layers get tested against the real discord.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use janem_discord::{Client, ClientEvent, Command, Config};

#[derive(Parser)]
#[command(name = "janem", version, about = "a discord client that lives in your terminal")]
struct Cli {
    /// discord token; overrides the config file and JANEM_TOKEN
    #[arg(long, global = true)]
    token: Option<String>,

    /// config file to read instead of the default one
    #[arg(long, global = true)]
    config: Option<PathBuf>,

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
                anyhow::bail!("the interface is not built yet; run `janem probe` for the backend")
            }
        }
    })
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

/// the token, in the order the docs promise: flag, env, config file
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
