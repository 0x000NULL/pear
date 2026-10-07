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
//! `--headless --frames N [--dump-top a.png] [--dump-bottom b.png] rom.nds` runs without a
//! window and prints the frame hash (`pear-test`'s; exit code 0, or 2 on an error); `--bench N`
//! measures the core's speed.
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

fn main() -> ExitCode {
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

/// `--headless`: run the ROM for `--frames`, print the frame hash, optionally dump the screens.
fn headless(cli: &Cli) -> Result<()> {
    let rom = cli.rom.as_ref().ok_or_else(|| anyhow!("--headless needs a ROM"))?;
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

/// `--bench N`: N frames unpaced, then fps (the output format is read by performance tracking).
fn bench(cli: &Cli) -> Result<()> {
    let rom = cli.rom.as_ref().ok_or_else(|| anyhow!("--bench needs a ROM"))?;
    let frames = cli.bench.unwrap_or(600);
    let mut nds = pear_test::open(rom)?;
    let t0 = Instant::now();
    for _ in 0..frames {
        nds.run_frame();
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "{frames} frames in {dt:.2}s = {:.1} fps ({:.2}x real time) (hash {:016x})",
        frames as f64 / dt,
        frames as f64 / dt / config::fps(),
        pear_test::frame_hash(&nds)
    );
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
