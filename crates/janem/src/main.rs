//! janem binary: reads the config, authenticates, starts the backend and hands the
//! terminal to the ui. `janem probe` runs the backend with no ui at all, which is
//! how the gateway and rest layers get tested.

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "janem", version, about = "a discord client that lives in your terminal")]
struct Cli {
    /// discord token; overrides the config file and JANEM_TOKEN
    #[arg(long, global = true)]
    token: Option<String>,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// run the interface
    Tui,
    /// run the backend headless and print the event stream
    Probe,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let _ = cli.token;
    match cli.command.unwrap_or(Cmd::Tui) {
        Cmd::Tui | Cmd::Probe => {
            anyhow::bail!("janem {} is still being built", janem_discord::VERSION)
        }
    }
}
