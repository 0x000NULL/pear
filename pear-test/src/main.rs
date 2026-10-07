//! `pear-test`: run a ROM headless, print its header, hash or dump the screens.
//! Exit status: 0 pass, 1 a check failed (`--expect`), 2 error (bad ROM, I/O).

use clap::Parser;
use pear_test::Screen;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(about = "Pear's headless test harness")]
struct Args {
    rom: PathBuf,
    /// Print the decoded header and exit.
    #[arg(long)]
    header: bool,
    /// Frames to run.
    #[arg(long, default_value_t = 60)]
    frames: u32,
    /// Write the final top screen as a PNG.
    #[arg(long)]
    png_top: Option<PathBuf>,
    /// Write the final bottom screen as a PNG.
    #[arg(long)]
    png_bottom: Option<PathBuf>,
    /// Input script (TOML, see `pear_test::InputScript`).
    #[arg(long)]
    input: Option<PathBuf>,
    /// Also write `<png-top stem>-<frame>.png` (and the bottom one) at these frames.
    #[arg(long, value_delimiter = ',')]
    shots: Vec<u32>,
    /// Expected frame hash (16 hex digits); a mismatch exits 1.
    #[arg(long)]
    expect: Option<String>,
}

fn run(args: &Args) -> anyhow::Result<bool> {
    let mut nds = pear_test::open(&args.rom)?;
    println!("{}", pear_test::header_line(&args.rom, &nds));
    if args.header {
        return Ok(true);
    }
    let script = match &args.input {
        Some(p) => pear_test::InputScript::load(p)?,
        None => pear_test::InputScript::default(),
    };
    let start = std::time::Instant::now();
    let mut shot_err = None;
    pear_test::run_with_input(&mut nds, &script, args.frames, |f, n| {
        if args.shots.contains(&f) {
            for (screen, base) in [(Screen::Top, &args.png_top), (Screen::Bottom, &args.png_bottom)] {
                let Some(base) = base else { continue };
                let stem = base.file_stem().unwrap_or_default().to_string_lossy();
                let p = base.with_file_name(format!("{stem}-{f}.png"));
                if let Err(e) = pear_test::write_png(n, screen, &p) {
                    shot_err.get_or_insert(e);
                }
            }
            println!("shot {f}: top {:016x} bottom {:016x}", pear_test::screen_hash(n, Screen::Top), pear_test::screen_hash(n, Screen::Bottom));
        }
    })?;
    if let Some(e) = shot_err {
        return Err(e);
    }
    let dt = start.elapsed().as_secs_f64();
    if let Some(p) = &args.png_top {
        pear_test::write_png(&nds, Screen::Top, p)?;
    }
    if let Some(p) = &args.png_bottom {
        pear_test::write_png(&nds, Screen::Bottom, p)?;
    }
    let hash = format!("{:016x}", pear_test::frame_hash(&nds));
    println!(
        "frames={} hash={hash} arm9.pc={:08x} arm7.pc={:08x} ({:.1} fps)",
        args.frames,
        nds.arm9.regs.r[15],
        nds.arm7.regs.r[15],
        args.frames as f64 / dt.max(1e-9)
    );
    Ok(match &args.expect {
        Some(want) => {
            let ok = want.eq_ignore_ascii_case(&hash);
            if !ok {
                println!("FAIL: expected {want}");
            }
            ok
        }
        None => true,
    })
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(true) => ExitCode::from(0),
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}
