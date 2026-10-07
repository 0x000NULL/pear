//! Pear: Fruit Basket No. 10, a Nintendo DS emulator. The desktop player for pear-core: minifb
//! window, cpal audio, gilrs gamepads, and the GUI of the Fruit Basket emulators (library, the
//! game window with its pause panel, save states, settings) on the shared `fruit-basket` crates.
//!
//! Layout: `app` (screens and the game session), `ui` (basket-ui: window-resolution rendering),
//! `window` (minifb, input snapshot, full screen), `input` (the button mask), `glue` (pear-core
//! behind the generic traits, the host's touch and lid), `layout` (the two screens composed:
//! vertical, horizontal, hybrid, single; swapped; turned), `pixels` (BGR555 and the brand
//! marks), `debug_ui` (hotkeys, register dump, screenshots, title bar), `config` (CLI +
//! constants).
//!
//! `--headless --frames N [--input s.toml] [--dump-top a.png] [--dump-bottom b.png]
//! [--dump-wav s.wav] rom.nds` runs without a window and prints the frame hash (`pear-test`'s;
//! exit code 0, or 2 on an error); `--bench N [--input s.toml] rom.nds` measures the core's speed
//! in one line: `bench <title> frames=N fps=F speed=Sx worst=Wms worst60=Wms p99=Wms p999=Wms
//! hash=H` (worst60, p99 and p999 over frames 61..N: steady play without the game's boot-time
//! loading).
//!
//! Default keys: X=A Z=B S=X A=Y Q=L W=R RShift=Select Enter=Start arrows=D-pad; the mouse on
//! the bottom screen is the stylus. Esc pause; F5 save state; F7 load state; Tab fast forward;
//! P next layout; F8 swap screens; F9 turn the screens; F3 lid; F11 full screen; F2 save
//! states; F4 reset; F6 write .sav; N frame step (paused); Backspace (held) rewind; F10 dump
//! registers; F12 screenshot. Gamepad: East=A South=B North=X West=Y, triggers L/R, Start,
//! Select, D-pad. Keys and pad buttons are rebindable in Settings.

mod app;
mod brand;
mod config;
mod debug_ui;
mod glue;
mod input;
mod layout;
mod overlay;
mod pixels;
mod render_tests;
mod rewind;
mod screens;
mod settings;
mod window;

// the generic half of the frontend (fruit-basket), under the module names Crabapple uses
use basket_app::{audio, icon, library, pacing, prefs, saves, slots};
use basket_ui as ui;

use anyhow::{Result, anyhow};
use clap::Parser;
use config::Cli;
use pear_test::Screen;
use std::process::ExitCode;
use std::time::Instant;

/// macOS: ask the scheduler for the performance cores. The emulation runs on this thread, and
/// at the default QoS it can be parked on an efficiency core or preempted for tens of
/// milliseconds (seen on an A18 Pro). The iOS app's emulation thread does the same.
#[cfg(target_os = "macos")]
fn performance_cores() {
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    }
    const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
    // SAFETY: plain FFI call on the current thread with constant arguments.
    let r = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    if r != 0 {
        eprintln!("warning: could not raise the thread's QoS ({r})");
    }
}

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    performance_cores();
    let cli = Cli::parse();
    let r = if cli.headless {
        headless(&cli)
    } else if cli.bench.is_some() {
        bench(&cli)
    } else {
        run(&cli)
    };
    match r {
        Ok(()) => ExitCode::from(0),
        Err(e) => {
            eprintln!("pear: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn input_script(cli: &Cli) -> Result<pear_test::InputScript> {
    Ok(match &cli.input {
        Some(p) => pear_test::InputScript::load(p)?,
        None => pear_test::InputScript::default(),
    })
}

/// `--headless`: run the ROM for `--frames`, print the frame hash, optionally dump the screens
/// and the sound.
fn headless(cli: &Cli) -> Result<()> {
    let rom = cli.rom.as_ref().ok_or_else(|| anyhow!("--headless needs a ROM"))?;
    let mut nds = pear_test::open(rom)?;
    let script = input_script(cli)?;
    let mut sound = Vec::new();
    pear_test::run_with_input(&mut nds, &script, cli.frames, |_, n| n.drain_audio(&mut sound))?;
    if let Some(p) = &cli.dump_wav {
        write_wav(p, &sound, config::AUDIO_RATE)?;
    }
    if let Some(p) = &cli.dump_top {
        pear_test::write_png(&nds, Screen::Top, p)?;
    }
    if let Some(p) = &cli.dump_bottom {
        pear_test::write_png(&nds, Screen::Bottom, p)?;
    }
    println!("{:016x}", pear_test::frame_hash(&nds));
    Ok(())
}

/// `--bench N`: N frames unpaced (sound drained every frame, as when playing), then one line:
/// title, frames, emulated fps, speed against the DS, the worst frame time (overall and after
/// frame 60), the 99th and 99.9th percentile frame times after frame 60, the frame hash.
fn bench(cli: &Cli) -> Result<()> {
    let rom = cli.rom.as_ref().ok_or_else(|| anyhow!("--bench needs a ROM"))?;
    let frames = cli.bench.unwrap_or(600);
    let mut nds = pear_test::open(rom)?;
    let script = input_script(cli)?;
    let mut sound = Vec::new();
    let (mut worst, mut worst60) = (0f64, 0f64);
    let mut steady = Vec::with_capacity(frames as usize);
    let t0 = Instant::now();
    let mut last = t0;
    pear_test::run_with_input(&mut nds, &script, frames, |f, n| {
        n.drain_audio(&mut sound);
        sound.clear();
        let now = Instant::now();
        let dt = (now - last).as_secs_f64();
        worst = worst.max(dt);
        if f > 60 {
            worst60 = worst60.max(dt);
            steady.push(dt);
        }
        last = now;
    })?;
    let dt = t0.elapsed().as_secs_f64();
    steady.sort_by(f64::total_cmp);
    let pct = |p: f64| -> f64 {
        if steady.is_empty() {
            return 0.0;
        }
        let i = ((steady.len() as f64 * p).ceil() as usize).clamp(1, steady.len()) - 1;
        steady[i] * 1000.0
    };
    let title = rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    println!(
        "bench {title:?} frames={frames} fps={:.1} speed={:.2}x worst={:.2}ms worst60={:.2}ms p99={:.2}ms p999={:.2}ms hash={:016x}",
        frames as f64 / dt,
        frames as f64 / dt / config::fps(),
        worst * 1000.0,
        worst60 * 1000.0,
        pct(0.99),
        pct(0.999),
        pear_test::frame_hash(&nds)
    );
    Ok(())
}

/// A canonical PCM WAV: stereo, 16-bit little-endian.
fn write_wav(path: &std::path::Path, frames: &[[i16; 2]], rate: u32) -> Result<()> {
    let data = (frames.len() * 4) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for [l, r] in frames {
        out.extend_from_slice(&l.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
    }
    std::fs::write(path, out)?;
    Ok(())
}

/// The windowed player.
fn run(cli: &Cli) -> Result<()> {
    let mut app = app::App::new(cli)?;
    let (w, h) = app.initial_window_size();
    let title = match &app.session {
        Some(s) => s.title(),
        None => config::APP_NAME.to_string(),
    };
    if app.session.is_none() {
        println!("library: {} folder(s)", app.library.folders().len());
    }
    let mut video = if cli.fullscreen { window::Video::new_fullscreen(&title, w, h)? } else { window::Video::new(&title, w, h)? };
    video.set_brand_icon(app::App::cache_dir().as_deref());
    let (vw, vh) = video.size();
    println!("window: {vw}x{vh}{}", if cli.fullscreen { " (fullscreen)" } else { "" });
    let mut pads = basket_app::pads::Gamepads::new(app.settings.ports());

    while video.is_open() && !app.quit {
        let polls = pads.poll_ports(&[&app.padmap]);
        let input = video.gather_input(&app.keymap, &polls, Instant::now());
        app.update(&input, &video)?;
        if app.quit {
            break;
        }
        if app.fullscreen_request {
            app.fullscreen_request = false;
            let on = !video.is_fullscreen();
            if let Err(e) = video.set_fullscreen(on) {
                eprintln!("full screen: {e:#}");
            }
        }
        if app.settings_dirty {
            app.apply_settings();
            pads.set_ports(app.settings.ports());
        }
        app.render(&mut video)?;
        app.pace();
    }
    let size = video.windowed_size();
    app.shutdown(size);
    Ok(())
}
