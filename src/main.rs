#![forbid(unsafe_code)]

mod mascot;
mod pack;
mod render;
mod wayland;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use pack::PackCatalog;

#[derive(Debug, Parser)]
#[command(
    name = "wl-pet",
    version,
    about = "Lightweight, zero-IPC, native Wayland Layer::Top Shimeji runner"
)]
struct Args {
    /// Path to a Shimeji-EE pack directory (containing img/ and PNG sprites)
    #[arg(long)]
    pack: PathBuf,

    /// Initial coat variant name (case-insensitive)
    #[arg(long)]
    coat: Option<String>,

    /// Sprite scale factor (0.25 to 3.0)
    #[arg(long, default_value_t = 1.0)]
    scale: f32,

    /// Number of mascots to spawn (1 to 16)
    #[arg(long, default_value_t = 1)]
    count: usize,

    /// Idle/walking frame rate cap (10 to 120)
    #[arg(long, default_value_t = 30)]
    fps: u32,

    /// List discovered coat variants in the pack and exit
    #[arg(long)]
    list_coats: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();

    if !(0.25..=3.0).contains(&args.scale) || !args.scale.is_finite() {
        eprintln!("wl-pet: --scale must be between 0.25 and 3.0");
        return ExitCode::FAILURE;
    }

    let catalog = match PackCatalog::discover(&args.pack) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("wl-pet: {err}");
            return ExitCode::FAILURE;
        }
    };

    if args.list_coats {
        for name in catalog.coat_names() {
            println!("{name}");
        }
        return ExitCode::SUCCESS;
    }

    let coat_index = match args.coat {
        Some(ref name) => match catalog.find_coat_index(name) {
            Some(idx) => idx,
            None => {
                eprintln!(
                    "wl-pet: coat '{name}' not found (available: {})",
                    catalog.coat_names().join(", ")
                );
                return ExitCode::FAILURE;
            }
        },
        None => 0,
    };

    let count = args.count.clamp(1, 16);
    if let Err(err) = wayland::run(catalog, coat_index, args.scale, count, args.fps) {
        eprintln!("wl-pet: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
