// SPDX-License-Identifier: AGPL-3.0-or-later
//! `site_snapshot <reason>`: snapshots of the Macdoel cameras (see `seplos_rs::snapshot`).

use clap::Parser;
use seplos_rs::snapshot::{self, Config};
use std::time::Duration;

// [@ANCHOR: seplos_rs_site_snapshot_args]
/// Take JPEG snapshots of the roof camera presets (Starlink antenna, solar panels) and one frame
/// from each other camera, within a time budget, and keep them under a size-capped rotation.
/// Exits 0 if at least one picture was saved. The roof camera's lights and position are restored.
#[derive(Parser, Debug)]
#[command(version)]
struct Args {
    /// Why: `emergency_start`, `emergency_end`, `probe`, `manual`, ...
    #[arg(default_value = "manual")]
    reason: String,
    /// Camera login and settings (`key=value` lines; keep it root-owned, mode 0600).
    #[arg(long, default_value = "/etc/seplos_rs/cameras.env")]
    config: String,
    /// Where pictures and `index.jsonl` go.
    #[arg(long, default_value = "/var/lib/seplos_rs/snaps")]
    dir: String,
    /// First wait up to this many seconds for the cameras to answer (they boot after the network
    /// is restored).
    #[arg(long, default_value_t = 0)]
    wait_cameras: u64,
    /// Night comparison: the Starlink antenna shot with no light, IR auto, IR auto with black and
    /// white forced, and the white LED.
    #[arg(long)]
    test_lighting: bool,
}

// [@ANCHOR: seplos_rs_site_snapshot_main]
fn main() {
    let args = Args::parse();
    let text = match std::fs::read_to_string(&args.config) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("site_snapshot: {}: {e}", args.config);
            std::process::exit(2);
        }
    };
    let mut cfg = match Config::from_text(&text) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("site_snapshot: {}: {e}", args.config);
            std::process::exit(2);
        }
    };
    cfg.snap_dir = args.dir.into();
    if args.wait_cameras > 0
        && !snapshot::wait_for_cameras(&cfg, Duration::from_secs(args.wait_cameras))
    {
        eprintln!(
            "site_snapshot: cameras did not answer in {} s; trying anyway",
            args.wait_cameras
        );
    }
    let run = if args.test_lighting {
        snapshot::test_lighting(&cfg)
    } else {
        snapshot::run(&cfg, &args.reason)
    };
    println!("{}", run.to_json());
    std::process::exit(i32::from(run.saved() == 0));
}
