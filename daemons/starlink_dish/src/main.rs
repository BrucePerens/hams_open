// SPDX-License-Identifier: AGPL-3.0-or-later
//! `starlink-dish status|config|set-snow-melt <auto|on|off>`: JSON on stdout.

use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use starlink_dish::{Dish, SnowMelt};

// [@ANCHOR: starlink_dish_struct_args]
/// Talk to the Starlink dish's local gRPC API.
#[derive(Parser)]
struct Args {
    /// Dish gRPC address.
    #[arg(long, default_value = "192.168.100.1:9200")]
    host: String,
    #[command(subcommand)]
    cmd: Cmd,
}

// [@ANCHOR: starlink_dish_struct_cmd]
#[derive(Subcommand)]
enum Cmd {
    /// Print status (connection, alerts, obstruction, snow-melt mode, uptime, power).
    Status,
    /// Print the dish configuration.
    Config,
    /// Change the snow-melt heater mode (the only write this tool can do).
    SetSnowMelt {
        /// New mode.
        mode: Mode,
        /// Required: really send the change.
        #[arg(long)]
        yes_really: bool,
    },
}

// [@ANCHOR: starlink_dish_struct_mode]
#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Auto,
    On,
    Off,
}

fn fail(msg: &str) -> std::process::ExitCode {
    eprintln!("{}", json!({ "error": msg }));
    std::process::ExitCode::from(1)
}

// [@ANCHOR: starlink_dish_main]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let dish = Dish::new(&args.host);
    let out = match args.cmd {
        Cmd::Status => dish.status().await.map(|s| s.to_json()),
        Cmd::Config => dish.config().await.map(|c| c.to_json()),
        Cmd::SetSnowMelt { mode, yes_really } => {
            if !yes_really {
                return fail("set-snow-melt changes the dish; add --yes-really");
            }
            let mode = match mode {
                Mode::Auto => SnowMelt::Auto,
                Mode::On => SnowMelt::On,
                Mode::Off => SnowMelt::Off,
            };
            dish.set_snow_melt(mode).await.map(|c| c.to_json())
        }
    };
    match out {
        Ok(v) => {
            println!("{v}");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => fail(&e.to_string()),
    }
}
