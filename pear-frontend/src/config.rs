//! Command line and fixed tuning constants.

use clap::Parser;
use std::path::PathBuf;
use std::time::Duration;

/// The product name: window title, settings header, docs.
pub const APP_NAME: &str = "Pear";

/// The frontend's picture for slots, thumbnails and the library: the top screen, 256x192. The
/// game window shows both screens through `layout`.
pub const SCREEN_W: usize = pear_core::SCREEN_W;
pub const SCREEN_H: usize = pear_core::SCREEN_H;
pub const SCREEN: crate::ui::Screen = crate::ui::Screen { w: SCREEN_W as u32, h: SCREEN_H as u32 };

/// Emulated frame rate: the ARM7 clock over 2130 x 263 cycles (about 59.8261 Hz).
pub fn fps() -> f64 {
    pear_core::nds::frame_rate()
}

/// One emulated frame of wall time.
pub fn frame_period() -> Duration {
    Duration::from_secs_f64(1.0 / fps())
}

/// The core's audio rate (the DS mixer's output, about 32.768 kHz; silence until M6).
pub const AUDIO_RATE: u32 = 32_768;

/// Audio ring buffer capacity (0.25 s); audio-clocked pacing keeps it near 0.05 s.
pub const AUDIO_BUFFERING: crate::audio::Buffering = crate::audio::Buffering { ring_secs: 0.25, target_secs: 0.05 };
/// Maximum relative speed adjustment applied by audio-clocked pacing (+-2%).
pub const AUDIO_PACE_MAX_ADJUST: f64 = 0.02;

/// Title bar refresh interval.
pub const TITLE_REFRESH: Duration = Duration::from_millis(500);
/// Minimum interval between window presents while fast-forwarding.
pub const FAST_FORWARD_PRESENT: Duration = Duration::from_millis(16);

#[derive(Parser, Debug, Clone)]
#[command(name = "pear", about = "Pear, a Nintendo DS emulator (Fruit Basket No. 10)", version)]
pub struct Cli {
    /// The cartridge image (.nds, or a .zip holding one). Without it the library opens.
    pub rom: Option<PathBuf>,
    /// Fixed picture scale (the screen layout * N) and a window that fits it exactly; default:
    /// the 1280x800 design size with the largest whole-number picture that fits.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=10))]
    pub scale: Option<u32>,
    /// Start the ROM from save-state slot N (1-8); an empty or unreadable slot boots normally.
    #[arg(long, value_name = "N", requires = "rom", value_parser = clap::value_parser!(u8).range(1..=8))]
    pub slot: Option<u8>,
    /// Start the ROM from power-on, without the resume point. The resume point is kept;
    /// quitting this run replaces it as usual.
    #[arg(long, requires = "rom")]
    pub no_resume: bool,
    /// Borderless window covering the display, for this run only (nothing is saved).
    #[arg(long, conflicts_with = "scale")]
    pub fullscreen: bool,
    /// The pause menu's Quit exits the program (code 0) instead of returning to the library.
    #[arg(long)]
    pub exit_on_quit: bool,
    /// Extra library folder (repeatable). The folder of a ROM given on the command line is
    /// always included.
    #[arg(long, value_name = "DIR")]
    pub library: Vec<PathBuf>,
    /// Do not open an audio device; pacing uses the wall clock only.
    #[arg(long)]
    pub no_audio: bool,
    /// Open the audio device but output silence (pacing still follows the audio clock).
    #[arg(long)]
    pub mute: bool,
    /// Run N frames as fast as possible, print the speed and the frame hash, then exit.
    #[arg(long, value_name = "N")]
    pub bench: Option<u32>,
    /// Disable frame pacing: run as fast as the host allows.
    #[arg(long)]
    pub fullspeed: bool,
    /// Quit after N emulated frames (automated smoke tests).
    #[arg(long, hide = true, value_name = "N")]
    pub exit_after: Option<u64>,
    /// Run without a window: `--frames` frames, then print the frame hash (pear-test's).
    #[arg(long)]
    pub headless: bool,
    /// Frames to run headless.
    #[arg(long, default_value_t = 60)]
    pub frames: u32,
    /// Headless: write the top screen of the last frame as a PNG.
    #[arg(long, value_name = "PNG")]
    pub dump_top: Option<PathBuf>,
    /// Headless: write the bottom screen of the last frame as a PNG.
    #[arg(long, value_name = "PNG")]
    pub dump_bottom: Option<PathBuf>,
    /// Headless: write the sound of the whole run as a WAV (stereo, 16-bit, 32768 Hz).
    #[arg(long, value_name = "WAV")]
    pub dump_wav: Option<PathBuf>,
    /// Headless / bench: an input script (pear-test's TOML format).
    #[arg(long, value_name = "TOML")]
    pub input: Option<PathBuf>,
}

impl Cli {
    /// The command-line ROM picks up where the last session quit: not when it starts from a
    /// slot, nor with `--no-resume`.
    pub fn offers_resume(&self) -> bool {
        self.slot.is_none() && !self.no_resume
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_is_59_8261() {
        assert!((fps() - 59.8261).abs() < 1e-3, "{}", fps());
        assert!((frame_period().as_secs_f64() - 1.0 / fps()).abs() < 1e-9);
        assert_eq!(SCREEN, crate::ui::Screen { w: 256, h: 192 });
    }

    #[test]
    fn slot_flag_needs_a_rom_and_a_slot_in_range() {
        let cli = Cli::try_parse_from(["pear", "--slot", "3", "game.nds"]).unwrap();
        assert_eq!(cli.slot, Some(3));
        assert_eq!(Cli::try_parse_from(["pear", "game.nds"]).unwrap().slot, None);
        // Slot 9 is the resume point: the launcher can never ask for it.
        for bad in ["0", "9", "x"] {
            assert!(Cli::try_parse_from(["pear", "--slot", bad, "game.nds"]).is_err(), "--slot {bad}");
        }
        assert!(Cli::try_parse_from(["pear", "--slot", "2"]).is_err());
    }

    #[test]
    fn no_resume_needs_a_rom_and_turns_the_resume_offer_off() {
        assert!(Cli::try_parse_from(["pear", "game.nds"]).unwrap().offers_resume());
        let cli = Cli::try_parse_from(["pear", "game.nds", "--no-resume"]).unwrap();
        assert!(cli.no_resume && !cli.offers_resume());
        assert!(!Cli::try_parse_from(["pear", "--slot", "2", "game.nds"]).unwrap().offers_resume());
        let cli = Cli::try_parse_from(["pear", "game.nds", "--no-resume", "--fullscreen", "--exit-on-quit"]).unwrap();
        assert!(cli.fullscreen && cli.exit_on_quit && !cli.offers_resume());
        assert!(Cli::try_parse_from(["pear", "--no-resume"]).is_err());
    }

    #[test]
    fn couch_flags_parse() {
        let cli = Cli::try_parse_from(["pear", "game.nds", "--fullscreen", "--exit-on-quit", "--slot", "1"]).unwrap();
        assert!(cli.fullscreen && cli.exit_on_quit);
        assert!(Cli::try_parse_from(["pear", "game.nds", "--fullscreen", "--scale", "3"]).is_err());
    }

    #[test]
    fn headless_command_line_parses() {
        let c = Cli::parse_from(["pear", "--headless", "--frames", "60", "--dump-top", "t.png", "--dump-bottom", "b.png", "rom.nds"]);
        assert!(c.headless);
        assert_eq!(c.frames, 60);
        assert_eq!(c.dump_top, Some(PathBuf::from("t.png")));
        assert_eq!(c.dump_bottom, Some(PathBuf::from("b.png")));
        assert_eq!(c.rom, Some(PathBuf::from("rom.nds")));
        let c = Cli::parse_from(["pear", "--bench", "1200", "--no-audio", "rom.nds"]);
        assert_eq!((c.bench, c.no_audio, c.headless), (Some(1200), true, false));
    }
}
