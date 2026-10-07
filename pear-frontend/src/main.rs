//! Pear, the desktop player for pear-core. The window, the two-screen layouts, touch and the
//! library arrive in M4 (on the fruit-basket crates); until then the binary runs headless.
//!
//! `--headless --frames N [--dump-top a.png] [--dump-bottom b.png] rom.nds` runs without a
//! window and prints the frame hash (`pear-test`'s); `--bench N` measures the core's speed.

mod layout;

use anyhow::{Result, bail};
use clap::Parser;
use pear_test::Screen;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

#[derive(Parser)]
#[command(name = "pear", version, about = "Pear, a Nintendo DS emulator")]
struct Cli {
    /// The cartridge image (.nds, or a .zip holding one).
    rom: Option<PathBuf>,
    /// Run without a window.
    #[arg(long)]
    headless: bool,
    /// Frames to run headless.
    #[arg(long, default_value_t = 60)]
    frames: u32,
    /// Write the top screen of the last frame as a PNG (headless).
    #[arg(long)]
    dump_top: Option<PathBuf>,
    /// Write the bottom screen of the last frame as a PNG (headless).
    #[arg(long)]
    dump_bottom: Option<PathBuf>,
    /// Run N frames as fast as possible and print the speed.
    #[arg(long)]
    bench: Option<u32>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = if cli.headless {
        headless(&cli)
    } else if let Some(n) = cli.bench {
        bench(&cli, n)
    } else {
        Err(anyhow::anyhow!("the window arrives in M4; use --headless or --bench"))
    };
    match result {
        Ok(()) => ExitCode::from(0),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// `--headless`: run the ROM for `--frames`, print the frame hash, optionally dump the screens.
fn headless(cli: &Cli) -> Result<()> {
    let Some(rom) = &cli.rom else { bail!("--headless needs a ROM") };
    let nds = pear_test::run_rom(rom, cli.frames)?;
    if let Some(p) = &cli.dump_top {
        pear_test::write_png(&nds, Screen::Top, p)?;
    }
    if let Some(p) = &cli.dump_bottom {
        pear_test::write_png(&nds, Screen::Bottom, p)?;
    }
    println!("{:016x}", pear_test::frame_hash(&nds));
    Ok(())
}

/// Headless speed measurement; the output format is consumed by performance tracking.
fn bench(cli: &Cli, frames: u32) -> Result<()> {
    let Some(rom) = &cli.rom else { bail!("--bench needs a ROM") };
    let mut nds = pear_test::open(rom)?;
    let t0 = Instant::now();
    for _ in 0..frames {
        nds.run_frame();
    }
    let dt = t0.elapsed().as_secs_f64();
    println!("{frames} frames in {dt:.2}s = {:.1} fps (hash {:016x})", frames as f64 / dt, pear_test::frame_hash(&nds));
    Ok(())
}
