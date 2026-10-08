//! Application state machine: which screen is up, the running game session, and the per-frame
//! update/render split that `main.rs` drives.
//!
//! Screens: Library (01), the game window with its pause panel (`screens::game`), Save states
//! (03), Settings (04). Only the game window, playing, advances the emulator.

use crate::audio::AudioOut;
use crate::config::{self, Cli, AUDIO_PACE_MAX_ADJUST, FAST_FORWARD_PRESENT, TITLE_REFRESH};
use crate::debug_ui::{self, Hotkey, HotkeyMap, TitleInfo};
use crate::glue::{local_now, Console, Machine, DS_SLOTS};
use crate::library::Library;
use crate::pacing::{paced_period, FpsCounter, Pacer};
use crate::rewind::Rewind;
use crate::saves::SaveManager;
use crate::screens::game::{GameScreen, Mode, Outcome, View};
use crate::screens::library::{LibraryOutcome, LibraryScreen};
use crate::screens::settings::{SettingsCtx, SettingsOutcome, SettingsScreen};
use crate::screens::states::{StatesCtx, StatesOutcome, StatesScreen};
use crate::settings::{AudioMode, PictureSize, ResumeMode, Settings};
use crate::slots::{self, SlotSet};
use crate::ui::fmt::frames_to_secs;
use crate::ui::input::{KeyMap, PadMap, UiInput};
use crate::ui::{self, Canvas, Fonts};
use crate::window::Video;
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    Library,
    Game,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Library,
    Game,
    SaveStates { back: Back },
    Settings { back: Back },
}

pub const TOAST_TIME: Duration = Duration::from_millis(1500);
/// Frames between rewind states (rewinding plays back at this many times real speed).
pub const REWIND_EVERY: u64 = 2;

/// A slot error or `broken` reason that means "written by another state version": basket-app
/// words it "state format N, this build reads M", pear-core "save state version N; this build
/// reads version M".
fn old_version(why: &str) -> bool {
    why.contains("state format") || why.contains("save state version")
}

/// The title a ROM file gives the game: the library's display name of its file name, else the
/// file stem.
pub fn game_title(rom: &Path) -> String {
    let file = rom.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match crate::library::names::from_file_name(&file) {
        Some(n) => n.title,
        None => rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Nintendo DS".into()),
    }
}

/// A loaded game and everything that runs it.
pub struct Session {
    pub console: Console,
    /// Where the firmware FLASH is kept between sessions (`<config dir>/pear/firmware.bin`; one
    /// for every game, as a DS has one), or None (tests).
    pub firmware_path: Option<PathBuf>,
    /// The firmware changed and is not yet written to `firmware_path`.
    pub firmware_dirty: bool,
    pub rom: PathBuf,
    pub game: String,
    pub saves: SaveManager,
    pub slots: SlotSet,
    pub audio: Option<AudioOut>,
    pub pacer: Pacer,
    pub fps: FpsCounter,
    pub paused: bool,
    /// Fast-forward is switched on (Tab); it runs only while not paused.
    pub ff_on: bool,
    pub fast: bool,
    was_fast: bool,
    /// Frames emulated in this session (also the autosave clock).
    pub frames: u64,
    samples: Vec<[i16; 2]>,
    last_present: Instant,
    last_title: Instant,
    pub started: Instant,
    pub toast: Option<(String, Instant)>,
    /// Host time of the last `step()` and the wall time between the last two steps.
    pub host_ms: f64,
    pub paced_ms: f64,
    last_step: Option<Instant>,
    /// Frames between `.sav` writes (Settings › Saves).
    pub autosave_frames: u64,
    /// The last seconds of play (Settings › Rewind), and whether the last frame went backwards.
    pub rewind: Rewind,
    rewinding: bool,
    /// Frames run ahead of the real one and shown in its place (Settings › Run-ahead, 0-2).
    pub run_ahead: u8,
    /// The resume question is up, over this picture (0RGB, the top screen where the last
    /// session quit).
    pub resume_prompt: Option<Vec<u32>>,
    /// When the battery save was last written (the file's time at start).
    pub sav_written: Option<SystemTime>,
}

impl Session {
    pub fn new(rom: &Path, audio_mode: AudioMode, device: Option<&str>, volume: u8, firmware_path: Option<PathBuf>) -> Result<Self> {
        let firmware = firmware_path.as_deref().and_then(|p| std::fs::read(p).ok());
        let kept = firmware.is_some();
        let mut console = Console::open_with_firmware(rom, firmware)?;
        if kept && let Some(p) = &firmware_path {
            println!("firmware: {}", p.display());
        }
        let game = match game_title(rom) {
            t if t.is_empty() => console.nds.sys.cart.header.title.clone(),
            t => t,
        };
        println!("rom: {game} [{}]", console.code());
        let saves = SaveManager::new(crate::glue::save_path_for(rom));
        match saves.load(&mut Machine::new(&mut console)) {
            Ok(true) => println!("loaded save {}", saves.path().display()),
            Ok(false) => {}
            Err(e) => eprintln!("warning: {e:#}"),
        }
        // the DS clock follows this computer
        console.set_host_time(local_now());
        let sav_written = std::fs::metadata(saves.path()).and_then(|m| m.modified()).ok();
        let slots = crate::glue::scan_slots(rom);
        let audio = if audio_mode == AudioMode::Off {
            None
        } else {
            match AudioOut::open_on(config::AUDIO_RATE as f64, audio_mode == AudioMode::Muted, device, config::AUDIO_BUFFERING) {
                Ok(a) => {
                    a.set_gain(crate::audio::volume_gain(volume));
                    Some(a)
                }
                Err(e) => {
                    eprintln!("warning: audio unavailable ({e:#}); running without sound");
                    None
                }
            }
        };
        let now = Instant::now();
        Ok(Session {
            console,
            firmware_path,
            firmware_dirty: false,
            rom: rom.to_path_buf(),
            game,
            saves,
            slots,
            audio,
            pacer: Pacer::new(),
            fps: FpsCounter::new(),
            paused: false,
            ff_on: false,
            fast: false,
            was_fast: false,
            frames: 0,
            samples: Vec::with_capacity(4096),
            last_present: now,
            last_title: now,
            started: now,
            toast: None,
            host_ms: 0.0,
            paced_ms: 0.0,
            last_step: None,
            autosave_frames: 60,
            rewind: Rewind::new(0),
            rewinding: false,
            run_ahead: 0,
            resume_prompt: None,
            sav_written,
        })
    }

    /// Run one emulated frame and feed audio/saves; fast-forward drops audio.
    pub fn step(&mut self) {
        let t0 = Instant::now();
        if let Some(last) = self.last_step {
            self.paced_ms = t0.duration_since(last).as_secs_f64() * 1000.0;
        }
        self.last_step = Some(t0);
        if self.rewinding {
            self.rewinding = false;
            self.resync();
        }
        self.console.run_frame();
        if self.rewind.enabled() && self.frames.is_multiple_of(REWIND_EVERY) {
            self.rewind.push(self.console.save_state());
        }
        self.host_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.frames += 1;
        self.console.drain_audio(&mut self.samples);
        if let Some(a) = &mut self.audio
            && !self.fast
        {
            a.push(&self.samples);
        }
        self.samples.clear();
        self.saves.poll(&mut Machine::new(&mut self.console));
        self.firmware_dirty |= self.console.firmware_written();
        if self.frames.is_multiple_of(self.autosave_frames.max(1)) {
            self.flush_save();
        }
        self.run_ahead_frames();
        self.fps.tick();
    }

    /// Run-ahead: from the real frame just played, run `run_ahead` more with the same input,
    /// keep their picture and throw away their sound, then load the real frame back. The game
    /// reacts to a press `run_ahead` frames sooner on screen; rewind and saves only ever see
    /// real frames. A state leaves the screens out, so loading keeps the run-ahead picture.
    fn run_ahead_frames(&mut self) {
        if self.run_ahead == 0 || self.fast {
            return;
        }
        let real = self.console.save_state();
        for _ in 0..self.run_ahead {
            self.console.run_frame();
        }
        let _ = self.console.load_state(&real);
    }

    pub fn flush_save(&mut self) {
        match self.saves.flush(&mut Machine::new(&mut self.console)) {
            Ok(true) => {
                self.sav_written = Some(SystemTime::now());
                println!("save written: {}", self.saves.path().display());
            }
            Ok(false) => {}
            Err(e) => eprintln!("save failed: {e:#}"),
        }
        self.flush_firmware();
    }

    /// Write the firmware FLASH to `firmware_path` if a game changed it (through a temporary
    /// file, so an interrupted write never leaves half an image).
    fn flush_firmware(&mut self) {
        let Some(path) = self.firmware_path.as_ref().filter(|_| self.firmware_dirty) else { return };
        let tmp = path.with_extension("bin.tmp");
        let r = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&tmp, self.console.firmware()))
            .and_then(|_| std::fs::rename(&tmp, path));
        match r {
            Ok(()) => {
                self.firmware_dirty = false;
                println!("firmware written: {}", path.display());
            }
            Err(e) => eprintln!("firmware write failed: {e}"),
        }
    }

    /// Write the battery save now (F6). Returns whether the save chip is in use yet.
    pub fn write_save_now(&mut self) -> Result<bool> {
        let r = self.saves.force_write(&mut Machine::new(&mut self.console));
        if matches!(r, Ok(true)) {
            self.sav_written = Some(SystemTime::now());
        }
        r
    }

    /// Audio queue reset after a state load or a fast-forward edge.
    pub fn resync(&mut self) {
        if let Some(a) = &mut self.audio {
            a.flush();
        }
        self.pacer.reset();
        self.fps.reset();
    }

    /// Apply the fast-forward switch: it runs while switched on and not paused.
    pub fn update_fast(&mut self) {
        self.fast = self.ff_on && !self.paused;
        if self.fast != self.was_fast {
            self.resync();
            self.was_fast = self.fast;
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            if !paused {
                // play goes on: the DS clock catches up on the pause
                self.console.set_host_time(local_now());
                self.pacer.reset();
                self.fps.reset();
            }
        }
        self.update_fast();
    }

    /// Play one frame backwards: load the newest rewind state and run a frame from it (the
    /// picture is not part of a state), without sound. False when there is nothing left.
    pub fn rewind_step(&mut self) -> bool {
        if !self.rewinding {
            // the newest state is this frame (or the one before): start one further back
            self.rewind.pop();
        }
        let Some(state) = self.rewind.pop() else { return false };
        if self.console.load_state(&state).is_err() {
            self.rewind.clear();
            return false;
        }
        self.rewinding = true;
        self.console.run_frame();
        self.console.drain_audio(&mut self.samples);
        self.samples.clear();
        self.fps.tick();
        true
    }

    /// Seconds of rewind to keep (0 = off).
    pub fn set_rewind_seconds(&mut self, secs: u32) {
        self.rewind.set_capacity((secs as f64 * config::fps() / REWIND_EVERY as f64).round() as usize);
    }

    /// The buttons held (`input::DS_BUTTONS` order).
    pub fn set_buttons(&mut self, mask: u16) {
        self.console.set_buttons(mask);
    }

    /// The stylus on the touch screen, or lifted.
    pub fn set_touch(&mut self, at: Option<(u8, u8)>) {
        if self.console.touch() != at {
            self.console.set_touch(at);
        }
    }

    /// Power-cycle (the battery save, the clock and the lid stay).
    pub fn reset(&mut self) {
        self.flush_save();
        self.console.reset();
        self.console.set_host_time(local_now());
        self.resync();
    }

    /// Play time as the design counts it: frames rendered by the machine.
    pub fn play_secs(&self) -> u64 {
        frames_to_secs(self.console.frame_count(), config::fps())
    }

    pub fn show_toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        println!("{text}");
        self.toast = Some((text, Instant::now()));
    }

    /// The toast still showing at `now`.
    pub fn toast_at(&mut self, now: Instant) -> Option<&str> {
        if let Some((_, t)) = &self.toast
            && now.duration_since(*t) >= TOAST_TIME
        {
            self.toast = None;
        }
        self.toast.as_ref().map(|(s, _)| s.as_str())
    }

    /// Save the machine into `slot`.
    pub fn save_slot(&mut self, slot: u8) -> Result<()> {
        let play = self.play_secs();
        let meta = DS_SLOTS.save(&Machine::new(&mut self.console), &self.rom, slot, play)?;
        self.slots.set(meta);
        Ok(())
    }

    /// `--slot N`: load `slot` into the freshly booted machine. A failed load leaves the boot
    /// untouched (the core swaps in the decoded state only on success), so play goes on from it.
    pub fn load_start_slot(&mut self, slot: u8) -> bool {
        match self.load_slot(slot) {
            Ok(()) => {
                println!("loaded slot {slot}");
                true
            }
            Err(e) => {
                eprintln!("error: slot {slot}: {e}; starting from a fresh boot");
                // Not blocking: the game boots fresh and says why in the status line.
                let why = match &e {
                    slots::SlotError::Missing => format!("Slot {slot} is empty"),
                    _ if old_version(&e.to_string()) => format!("Slot {slot} is from an older version of Pear; started fresh"),
                    _ => format!("Couldn't load slot {slot}; started fresh"),
                };
                self.show_toast(why);
                false
            }
        }
    }

    pub fn load_slot(&mut self, slot: u8) -> Result<(), slots::SlotError> {
        let meta = DS_SLOTS.load(&mut Machine::new(&mut self.console), &self.rom, slot)?;
        self.slots.set(meta);
        self.state_loaded();
        Ok(())
    }

    fn state_loaded(&mut self) {
        // the clock follows this computer, not the state's moment
        self.console.set_host_time(local_now());
        self.resync();
    }

    /// Keep the place on quitting (`RESUME_SLOT`, never one of the eight).
    pub fn save_resume(&mut self) -> Result<()> {
        let play = self.play_secs();
        DS_SLOTS.save(&Machine::new(&mut self.console), &self.rom, crate::glue::RESUME_SLOT, play)?;
        Ok(())
    }

    /// The picture of a loadable resume state, if there is one (0RGB).
    pub fn resume_picture(&self) -> Option<Vec<u32>> {
        match DS_SLOTS.read_meta(&self.rom, crate::glue::RESUME_SLOT) {
            Ok(m) if m.broken.is_none() => Some(crate::pixels::bgr555_frame_0rgb(&m.frame_full)),
            Ok(m) => {
                let why = m.broken.unwrap_or_default();
                eprintln!("resume: {why}");
                None
            }
            Err(_) => None,
        }
    }

    /// Go back to where the last session quit.
    pub fn load_resume(&mut self) -> Result<(), slots::SlotError> {
        DS_SLOTS.load(&mut Machine::new(&mut self.console), &self.rom, crate::glue::RESUME_SLOT)?;
        self.state_loaded();
        Ok(())
    }

    /// At the start of a game: resume straight away, or ask, when there is a place to resume.
    pub fn offer_resume(&mut self, mode: ResumeMode) {
        if mode == ResumeMode::Off {
            return;
        }
        let Some(picture) = self.resume_picture() else {
            // A resume point this build cannot load (an older state format, or damaged): the
            // game starts fresh and says so, without asking or stopping.
            if let Ok(m) = DS_SLOTS.read_meta(&self.rom, crate::glue::RESUME_SLOT)
                && let Some(why) = m.broken
            {
                self.show_toast(if old_version(&why) {
                    "Couldn't resume: the save state is from an older version of Pear"
                } else {
                    "Couldn't resume: the save state is damaged"
                });
            }
            return;
        };
        if mode == ResumeMode::Always {
            self.answer_resume(true);
        } else {
            self.set_paused(true);
            self.resume_prompt = Some(picture);
        }
    }

    /// The answer: resume (true) or start over; play starts either way.
    pub fn answer_resume(&mut self, resume: bool) {
        self.resume_prompt = None;
        self.set_paused(false);
        if resume {
            match self.load_resume() {
                Ok(()) => self.show_toast("Resumed where you left off"),
                Err(e) => {
                    eprintln!("resume: {e}");
                    self.show_toast("Couldn't resume");
                }
            }
        }
    }

    pub fn title(&self) -> String {
        debug_ui::format_title(&TitleInfo { game: &self.game, fps: self.fps.fps, paused: self.paused, fast_forward: self.fast })
    }
}

/// Run-time options: the command line plus what the settings file resolved to.
#[derive(Clone, Debug)]
pub struct RunOptions {
    pub fullspeed: bool,
    pub exit_after: Option<u64>,
    /// Fixed picture scale (`--scale N` or Settings › Picture size); None = largest that fits.
    pub scale: Option<u32>,
    /// `--scale N` was given: the window opens at exactly the picture's size (plus the chrome).
    pub exact_window: bool,
    /// `--fullscreen`: borderless at the display size for this run (the window size isn't saved).
    pub fullscreen: bool,
    /// `--exit-on-quit`: Quit to library ends the program instead of opening the library.
    pub exit_on_quit: bool,
}

pub struct App {
    pub screen: Screen,
    pub session: Option<Session>,
    pub keymap: KeyMap,
    pub padmap: PadMap,
    pub hotkeys: HotkeyMap,
    pub opts: RunOptions,
    pub canvas: Canvas,
    pub quit: bool,
    /// Current slot (1..=8): what in-game F5/F7 act on; the last slot used in any menu.
    pub slot_cursor: u8,
    pub library: Library,
    library_screen: LibraryScreen,
    pub game_screen: GameScreen,
    /// The window title names the game; in the library it is set once.
    title_is_library: bool,
    pub settings: Settings,
    settings_path: Option<PathBuf>,
    settings_screen: SettingsScreen,
    audio_devices: Vec<String>,
    /// Settings changed: re-apply to the video/audio/session on the next loop iteration.
    pub settings_dirty: bool,
    /// Fast-forward speed limit as a multiple of real time (None = as fast as the host allows).
    pub ff_limit: Option<u32>,
    /// The save-states screen while it is open, and (without a session) the game it shows.
    states: Option<StatesScreen>,
    states_rom: Option<(PathBuf, String, SlotSet)>,
    /// Frame step requested while paused (N).
    step: bool,
    pad_pause: crate::input::PadPause,
    /// Full screen on/off was asked for (F11, the head's button); `main` reopens the window.
    pub fullscreen_request: bool,
    /// The two screens composed for the window, and the layout's scratch.
    pic: Vec<u32>,
    scratch: Vec<u32>,
}

/// The folder name under the user's config and cache dirs.
pub const APP_DIR: &str = "pear";

impl App {
    pub fn new(cli: &Cli) -> Result<Self> {
        let settings_path = Settings::default_path();
        let settings = settings_path.as_deref().map(Settings::load).unwrap_or_default();
        Self::with_settings(cli, settings, settings_path)
    }

    /// An app over `settings` (`settings_path` None: nothing is written, for tests).
    pub fn with_settings(cli: &Cli, mut settings: Settings, settings_path: Option<PathBuf>) -> Result<Self> {
        settings.apply_cli(cli);
        let scale = match (cli.scale, settings.picture) {
            (Some(n), _) => Some(n),
            (None, PictureSize::Fixed(n)) => Some(n),
            (None, PictureSize::Largest) => None,
        };
        let opts = RunOptions { fullspeed: cli.fullspeed, exit_after: cli.exit_after, scale, exact_window: cli.scale.is_some(), fullscreen: cli.fullscreen, exit_on_quit: cli.exit_on_quit };
        let keymap = settings.to_keymap();
        let padmap = settings.to_padmap();
        let hotkeys = settings.to_hotkeys();
        let ff_limit = settings.ff_limit.factor();
        let folders = Self::library_folders(&settings, cli.rom.as_deref());
        let cache = if settings_path.is_some() { Self::cache_dir() } else { None };
        let library = Library::new(folders, cache, std::sync::Arc::new(crate::glue::DsPlatform));
        let mut app = App {
            screen: Screen::Library,
            session: None,
            keymap,
            padmap,
            hotkeys,
            opts,
            canvas: Canvas::new(ui::tokens::layout::DESIGN_W, ui::tokens::layout::DESIGN_H, Fonts::new()),
            quit: false,
            slot_cursor: 1,
            library,
            library_screen: LibraryScreen::new(),
            game_screen: GameScreen::new(),
            title_is_library: false,
            settings,
            settings_path,
            settings_screen: SettingsScreen::new(),
            audio_devices: AudioOut::list_devices(),
            settings_dirty: false,
            ff_limit,
            states: None,
            states_rom: None,
            step: false,
            pad_pause: crate::input::PadPause::default(),
            fullscreen_request: false,
            pic: Vec::new(),
            scratch: Vec::new(),
        };
        app.library_screen.set_tab(app.settings.library_tab);
        if let Some(rom) = &cli.rom {
            app.start_game(rom, cli.offers_resume())?;
            app.library_screen.select(rom);
            if let Some(n) = cli.slot {
                app.slot_cursor = n;
                if let Some(s) = app.session.as_mut() {
                    s.load_start_slot(n);
                }
            }
        }
        Ok(app)
    }

    /// `<cache dir>/pear`: the library index, title captures, covers and the window icon.
    pub fn cache_dir() -> Option<PathBuf> {
        dirs::cache_dir().map(|d| d.join(APP_DIR))
    }

    /// Settings folders, then the command-line ROM's folder, else `./Games` when it exists.
    fn library_folders(settings: &Settings, rom: Option<&Path>) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = settings.library_folders.clone();
        if let Some(parent) = rom.and_then(|r| r.parent()) {
            let p = if parent.as_os_str().is_empty() { PathBuf::from(".") } else { parent.to_path_buf() };
            if !folders.contains(&p) {
                folders.push(p);
            }
        }
        if folders.is_empty() {
            let games = PathBuf::from("Games");
            if games.is_dir() {
                folders.push(games);
            }
        }
        folders
    }

    fn update_library(&mut self, input: &UiInput) -> Result<()> {
        self.library.poll();
        match self.library_screen.update(input, &self.library) {
            LibraryOutcome::None => {}
            LibraryOutcome::Quit => self.quit = true,
            LibraryOutcome::Play(p) => {
                if let Err(e) = self.start_game(&p, true) {
                    eprintln!("cannot start {}: {e:#}", p.display());
                }
            }
            LibraryOutcome::ResumeLatest(p) => match self.start_game(&p, false) {
                Ok(()) => {
                    let latest = self.session.as_ref().and_then(|s| s.slots.latest().map(|m| m.slot));
                    if let (Some(n), Some(s)) = (latest, self.session.as_mut()) {
                        self.slot_cursor = n;
                        match s.load_slot(n) {
                            Ok(()) => println!("resumed slot {n}"),
                            Err(e) => eprintln!("state load failed: {e}"),
                        }
                    }
                }
                Err(e) => eprintln!("cannot start {}: {e:#}", p.display()),
            },
            LibraryOutcome::OpenStates(p) => self.open_states(Back::Library, Some(&p)),
            LibraryOutcome::TabChanged(t) => {
                self.settings.library_tab = t;
                self.save_settings();
            }
            LibraryOutcome::OpenFolder(p) => Self::open_folder(&p),
            LibraryOutcome::OpenSettings => {
                self.open_settings(Back::Library);
                // folders are added on the System spread
                self.settings_screen.show_spread(1);
            }
        }
        Ok(())
    }

    /// Show a folder in the desktop's file manager (explorer / open / xdg-open).
    fn open_folder(p: &Path) {
        if !p.is_dir() {
            eprintln!("open folder: {} does not exist", p.display());
            return;
        }
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(program).arg(p).spawn() {
            eprintln!("open folder: {e}");
        }
    }

    /// Boot `rom` and switch to the game window. `offer_resume`: a plain start (not one that
    /// loads a slot straight away) picks up where the last session quit, per Settings › Resume.
    pub fn start_game(&mut self, rom: &Path, offer_resume: bool) -> Result<()> {
        let firmware = self.settings_path.as_deref().and_then(Path::parent).map(|d| d.join("firmware.bin"));
        let mut s = Session::new(rom, self.settings.audio, self.settings.audio_device.as_deref(), self.settings.volume, firmware)?;
        s.autosave_frames = self.settings.autosave_frames;
        s.run_ahead = self.settings.run_ahead;
        s.set_rewind_seconds(self.settings.rewind_seconds);
        self.game_screen = GameScreen::new();
        if offer_resume {
            s.offer_resume(self.settings.resume);
            if s.resume_prompt.is_some() {
                self.game_screen.mode = Mode::Resume;
            }
        }
        self.title_is_library = false;
        self.slot_cursor = s.slots.latest().map(|m| m.slot).unwrap_or(1);
        self.session = Some(s);
        self.screen = Screen::Game;
        Ok(())
    }

    /// Flush saves and drop the session (Quit to library); back to the library.
    pub fn end_game(&mut self) {
        if let Some(mut s) = self.session.take() {
            self.finish_session(&mut s);
            self.library_screen.select(&s.rom);
            self.library_screen.refresh_slots();
        }
        self.title_is_library = false;
        self.screen = Screen::Library;
    }

    /// A session ends (Quit, or the window closing): keep the place for Resume, write the
    /// battery save, count the play time.
    fn finish_session(&mut self, s: &mut Session) {
        // a session still at the question has not played: keep the place it would resume
        if self.settings.resume != ResumeMode::Off
            && s.frames > 0
            && s.resume_prompt.is_none()
            && let Err(e) = s.save_resume()
        {
            eprintln!("resume state: {e:#}");
        }
        s.flush_save();
        self.library.record_played(&s.rom, frames_to_secs(s.frames, config::fps()));
    }

    /// Initial window size: `--scale N` means the screens (in the current layout) at N plus the
    /// head and the foot, else the remembered size, else the 1280x800 design size.
    pub fn initial_window_size(&self) -> (usize, usize) {
        use crate::screens::game::{FOOT_H, HEAD_H};
        match (self.opts.exact_window, self.opts.scale, self.settings.window) {
            (true, Some(s), _) => {
                let (w, h) = self.settings.view().size();
                ((w as u32 * s).max(640) as usize, (h as u32 * s + (HEAD_H + FOOT_H) as u32) as usize)
            }
            (_, _, Some((w, h))) if w >= 480 && h >= 400 => (w as usize, h as usize),
            _ => (ui::tokens::layout::DESIGN_W as usize, ui::tokens::layout::DESIGN_H as usize),
        }
    }

    /// Push the current settings into the audio and the session; persist them.
    pub fn apply_settings(&mut self) {
        self.settings_dirty = false;
        self.opts.scale = match self.settings.picture {
            PictureSize::Fixed(n) => Some(n),
            PictureSize::Largest => None,
        };
        self.ff_limit = self.settings.ff_limit.factor();
        if let Some(s) = self.session.as_mut() {
            s.autosave_frames = self.settings.autosave_frames;
            s.run_ahead = self.settings.run_ahead;
            s.set_rewind_seconds(self.settings.rewind_seconds);
            let gain = crate::audio::volume_gain(self.settings.volume);
            match self.settings.audio {
                AudioMode::Off => {
                    s.audio = None;
                }
                mode => {
                    let want_device = self.settings.audio_device.clone();
                    let reopen = s.audio.is_none() || s.audio.as_ref().map(|a| a.device_name() != want_device.as_deref().unwrap_or("")).unwrap_or(false) && want_device.is_some();
                    if reopen {
                        match AudioOut::open_on(config::AUDIO_RATE as f64, mode == AudioMode::Muted, want_device.as_deref(), config::AUDIO_BUFFERING) {
                            Ok(a) => s.audio = Some(a),
                            Err(e) => eprintln!("warning: audio unavailable ({e:#})"),
                        }
                        s.resync();
                    }
                    if let Some(a) = s.audio.as_mut() {
                        a.set_muted(mode == AudioMode::Muted);
                        a.set_gain(gain);
                    }
                }
            }
        }
        self.keymap = self.settings.to_keymap();
        self.padmap = self.settings.to_padmap();
        self.hotkeys = self.settings.to_hotkeys();
        let rom = self.session.as_ref().map(|s| s.rom.clone());
        let folders = Self::library_folders(&self.settings, rom.as_deref());
        if folders != self.library.folders() {
            self.library = Library::new(folders, Self::cache_dir(), std::sync::Arc::new(crate::glue::DsPlatform));
            self.library_screen = LibraryScreen::new();
        }
        self.save_settings();
    }

    fn save_settings(&self) {
        if let Some(p) = &self.settings_path
            && let Err(e) = self.settings.save(p)
        {
            eprintln!("warning: settings not saved: {e:#}");
        }
    }

    /// Open the settings manual from the game or the library.
    pub fn open_settings(&mut self, back: Back) {
        if let Some(s) = self.session.as_mut() {
            s.set_paused(true);
        }
        self.settings_screen.reset();
        let dir = self.session.as_ref().and_then(|s| s.rom.parent().map(|p| p.to_path_buf()));
        self.settings_screen.set_game_dir(dir);
        self.screen = Screen::Settings { back };
    }

    fn update_settings(&mut self, input: &UiInput, back: Back) {
        let outcome = {
            let mut ctx = SettingsCtx {
                settings: &mut self.settings,
                keymap: &mut self.keymap,
                padmap: &mut self.padmap,
                hotkeys: &mut self.hotkeys,
                audio_devices: &self.audio_devices,
                rebinding: false,
            };
            self.settings_screen.update(input, &mut ctx)
        };
        match outcome {
            SettingsOutcome::None => {}
            SettingsOutcome::Changed => {
                self.settings.from_keymap(&self.keymap);
                self.settings.from_padmap(&self.padmap);
                self.settings.from_hotkeys(&self.hotkeys);
                self.settings_dirty = true;
            }
            SettingsOutcome::Back => {
                self.settings_screen.reset();
                self.go_back(back);
            }
            SettingsOutcome::OpenFolder(p) => Self::open_folder(&p),
        }
    }

    /// One iteration: react to input, advance the emulator if it is running.
    pub fn update(&mut self, input: &UiInput, video: &Video) -> Result<()> {
        self.step = false;
        // full screen works on every screen but Settings (where keys may be being rebound);
        // the game window handles its own
        if matches!(self.screen, Screen::Library | Screen::SaveStates { .. }) && self.hotkeys.pressed(input).contains(&Hotkey::FullScreen) {
            self.fullscreen_request = true;
        }
        match self.screen {
            Screen::Game => {
                let rewind_held = self.hotkeys.key_for(Hotkey::Rewind).is_some_and(|k| video.is_key_down(k));
                self.update_game(input, video.is_fullscreen(), rewind_held)?
            }
            Screen::Library => self.update_library(input)?,
            Screen::SaveStates { back } => self.update_states(input, back)?,
            Screen::Settings { back } => self.update_settings(input, back),
        }
        Ok(())
    }

    /// Open the save-states screen for the running game (or for `rom` from the library).
    pub fn open_states(&mut self, back: Back, rom: Option<&Path>) {
        if let Some(s) = self.session.as_mut() {
            s.set_paused(true);
            self.states_rom = None;
        } else if let Some(rom) = rom {
            self.states_rom = Some((rom.to_path_buf(), game_title(rom), DS_SLOTS.scan(rom)));
        } else {
            return;
        }
        self.states = Some(StatesScreen::new(self.slot_cursor));
        self.screen = Screen::SaveStates { back };
    }

    fn update_states(&mut self, input: &UiInput, back: Back) -> Result<()> {
        let Some(mut screen) = self.states.take() else {
            self.go_back(back);
            return Ok(());
        };
        let outcome = {
            let (slots, game, running) = match (&self.session, &self.states_rom) {
                (Some(s), _) => (&s.slots, s.game.as_str(), true),
                (None, Some((_, name, slots))) => (slots, name.as_str(), false),
                (None, None) => {
                    self.go_back(back);
                    return Ok(());
                }
            };
            let ctx = StatesCtx { slots, game, running };
            let mut o = screen.update(input, &ctx);
            if o == StatesOutcome::None && !screen.dialog_open() && input.pressed(minifb::Key::Escape) {
                o = StatesOutcome::Back;
            }
            o
        };
        self.slot_cursor = screen.selected().clamp(1, 8);
        let mut keep = true;
        match outcome {
            StatesOutcome::None => {}
            StatesOutcome::Back => {
                keep = false;
                self.go_back(back);
            }
            StatesOutcome::Load(n) => {
                self.slot_cursor = n;
                if self.session.is_none()
                    && let Some((rom, _, _)) = self.states_rom.take()
                {
                    self.start_game(&rom, false)?;
                }
                if let Some(s) = self.session.as_mut() {
                    match s.load_slot(n) {
                        Ok(()) => {
                            println!("state loaded from slot {n}");
                            s.set_paused(false);
                            self.game_screen.play();
                            keep = false;
                            self.screen = Screen::Game;
                        }
                        Err(e) => eprintln!("state load failed: {e}"),
                    }
                }
            }
            StatesOutcome::SaveOver(n) => {
                self.slot_cursor = n;
                if let Some(s) = self.session.as_mut() {
                    match s.save_slot(n) {
                        Ok(()) => println!("state saved to slot {n}"),
                        Err(e) => eprintln!("state save failed: {e:#}"),
                    }
                }
            }
            StatesOutcome::Delete(n) => {
                let rom = self.session.as_ref().map(|s| s.rom.clone()).or_else(|| self.states_rom.as_ref().map(|(r, _, _)| r.clone()));
                if let Some(rom) = rom {
                    match slots::delete(&rom, n) {
                        Ok(()) => {
                            println!("deleted slot {n}");
                            if let Some(s) = self.session.as_mut() {
                                s.slots.clear(n);
                            }
                            if let Some((_, _, set)) = self.states_rom.as_mut() {
                                set.clear(n);
                            }
                        }
                        Err(e) => eprintln!("{e:#}"),
                    }
                }
            }
        }
        self.states = if keep { Some(screen) } else { None };
        Ok(())
    }

    /// Back to where a screen was opened from: the game (paused if its pause panel is up) or
    /// the library.
    fn go_back(&mut self, back: Back) {
        self.screen = match back {
            Back::Game if self.session.is_some() => {
                let playing = self.game_screen.mode == Mode::Playing;
                if let Some(s) = self.session.as_mut() {
                    s.set_paused(!playing);
                }
                Screen::Game
            }
            _ => Screen::Library,
        };
    }

    /// Quit to library (or out of the program with `--exit-on-quit`).
    fn quit_to_library(&mut self) {
        self.end_game();
        if self.opts.exit_on_quit {
            self.quit = true;
        }
    }

    /// Compose what the game window shows into `self.pic`: the resume point's top screen while
    /// the question is up, else both screens in the chosen layout. Returns its size.
    fn compose(&mut self) -> (usize, usize) {
        let Some(s) = self.session.as_ref() else { return (0, 0) };
        if let Some(p) = &s.resume_prompt {
            self.pic.clear();
            self.pic.extend_from_slice(p);
            return (config::SCREEN_W, config::SCREEN_H);
        }
        let v = self.settings.view();
        v.compose(s.console.top(), s.console.bottom(), 0, &mut self.pic, &mut self.scratch);
        v.size()
    }

    /// The game window's frame: `fullscreen` for the head's button, `rewind_held` while the
    /// rewind key is down.
    fn update_game(&mut self, input: &UiInput, fullscreen: bool, rewind_held: bool) -> Result<()> {
        let mut hotkeys: Vec<Hotkey> = self.hotkeys.pressed(input);
        let now = Instant::now();
        // the controller route to the pause panel: Guide, or SELECT+START held 1 s
        if self.pad_pause.update(&input.pad_buttons, input.game_mask, now) && !hotkeys.contains(&Hotkey::Pause) {
            hotkeys.push(Hotkey::Pause);
        }
        let ff_pressed = input.pressed(self.hotkeys.fast_forward);
        let slot = self.slot_cursor;
        if self.session.is_none() {
            return Ok(());
        }
        let mode = self.game_screen.mode.clone();
        let (pic_w, pic_h) = self.compose();

        // --- what the panels and the head's buttons ask for, and the stylus ------------------
        let (outcome, touch) = {
            let s = self.session.as_mut().expect("session");
            let toast = s.toast_at(now).map(str::to_string);
            let view = View {
                pic: &self.pic,
                pic_w,
                pic_h,
                game: &s.game,
                fps: s.fps.fps,
                screens: self.settings.view(),
                lid: s.console.lid_closed(),
                slots: &s.slots,
                slot,
                fast: s.fast,
                ff_label: self.settings.ff_limit.label(),
                fit: self.settings.screen,
                fixed_scale: self.opts.scale,
                sav_written: s.sav_written,
                toast: toast.as_deref(),
                fullscreen,
            };
            let touch = if input.mouse_down { self.game_screen.touch_at(input.mouse, &view) } else { None };
            (self.game_screen.update(input, &view), touch)
        };
        let mut outcomes = vec![outcome];

        // --- hotkeys --------------------------------------------------------------------------
        match mode {
            Mode::Playing | Mode::Paused => {
                let paused = mode == Mode::Paused;
                for hk in &hotkeys {
                    outcomes.push(match hk {
                        Hotkey::Pause if paused => Outcome::Resume,
                        Hotkey::Pause => Outcome::Pause,
                        Hotkey::SaveState => Outcome::SaveState,
                        Hotkey::LoadState | Hotkey::SaveStates if paused => Outcome::LoadStates,
                        Hotkey::FullScreen => Outcome::FullScreen,
                        Hotkey::NextLayout => Outcome::SetLayout(self.settings.layout.next()),
                        Hotkey::Lid => Outcome::ToggleLid,
                        Hotkey::FrameStep if paused => {
                            self.step = true;
                            Outcome::None
                        }
                        _ => Outcome::None,
                    });
                }
                for hk in &hotkeys {
                    match hk {
                        Hotkey::SwapScreens => {
                            self.settings.swap_screens = !self.settings.swap_screens;
                            self.save_settings();
                        }
                        Hotkey::Rotate => {
                            self.settings.rotation = (self.settings.rotation + 1) % 4;
                            self.save_settings();
                        }
                        _ => {}
                    }
                }
                if ff_pressed {
                    outcomes.push(Outcome::ToggleFast);
                }
            }
            Mode::Resume => {}
        }
        for o in outcomes {
            if self.handle_outcome(o, now) {
                return Ok(());
            }
        }

        // --- the hotkeys that act on the running game -------------------------------------------
        let mut states = false;
        let view = self.settings.view();
        let Some(s) = self.session.as_mut() else { return Ok(()) };
        if self.game_screen.mode == Mode::Playing {
            for hk in &hotkeys {
                match hk {
                    Hotkey::DumpIo => debug_ui::dump_io(&s.console),
                    Hotkey::Screenshot => match debug_ui::screenshot(&s.console, &s.rom, &view) {
                        Ok(p) => {
                            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            s.show_toast(format!("Screenshot {name}"));
                        }
                        Err(e) => eprintln!("screenshot failed: {e:#}"),
                    },
                    Hotkey::SaveNow => match s.write_save_now() {
                        Ok(true) => s.show_toast(".sav written"),
                        Ok(false) => s.show_toast("The game has not used its save chip yet"),
                        Err(e) => eprintln!("save failed: {e:#}"),
                    },
                    Hotkey::LoadState => match s.load_slot(slot) {
                        Ok(()) => s.show_toast(format!("Loaded slot {slot}")),
                        Err(e) => {
                            eprintln!("state load failed: {e}");
                            s.show_toast(format!("Slot {slot}: {e}"));
                        }
                    },
                    Hotkey::Reset => {
                        s.reset();
                        s.show_toast("Reset");
                    }
                    Hotkey::SaveStates => states = true,
                    _ => {}
                }
            }
        }
        if states {
            self.open_states(Back::Game, None);
            return Ok(());
        }
        let Some(s) = self.session.as_mut() else { return Ok(()) };
        let playing = self.game_screen.mode == Mode::Playing;
        let rewinding = playing && !s.paused && rewind_held;
        s.set_paused(!playing);
        s.set_buttons(if playing { input.game_mask } else { 0 });
        // the pen lifts whenever the game is not being played
        s.set_touch(if playing { touch } else { None });
        if rewinding {
            s.rewind_step();
        } else if !s.paused || self.step {
            s.step();
            if self.opts.exit_after.is_some_and(|n| s.frames >= n) {
                self.quit = true;
            }
        }
        Ok(())
    }

    /// Act on what the game window asked for. True when the screen changed (stop this frame).
    fn handle_outcome(&mut self, o: Outcome, now: Instant) -> bool {
        let slot = self.slot_cursor;
        let Some(s) = self.session.as_mut() else { return true };
        match o {
            Outcome::None => {}
            Outcome::Pause => {
                s.set_paused(true);
                self.game_screen.pause();
            }
            Outcome::Resume => {
                s.set_paused(false);
                self.game_screen.play();
            }
            Outcome::SaveState => match s.save_slot(slot) {
                Ok(()) => s.show_toast(format!("Saved to slot {slot}")),
                Err(e) => {
                    eprintln!("state save failed: {e:#}");
                    s.show_toast(format!("Save failed: {e}"));
                }
            },
            Outcome::LoadStates => {
                self.open_states(Back::Game, None);
                return true;
            }
            Outcome::LoadSlot(n) => {
                self.slot_cursor = n;
                match s.load_slot(n) {
                    Ok(()) => {
                        s.show_toast(format!("Loaded slot {n}"));
                        s.set_paused(false);
                        self.game_screen.play();
                    }
                    Err(e) => s.show_toast(format!("Slot {n}: {e}")),
                }
            }
            Outcome::SelectSlot(n) => self.slot_cursor = n.clamp(1, 8),
            Outcome::ToggleFast => {
                s.ff_on = !s.ff_on;
                s.update_fast();
                let label = self.settings.ff_limit.label();
                s.show_toast(if s.ff_on { format!("Fast forward {label} on") } else { "Fast forward off".to_string() });
            }
            Outcome::Controls => {
                self.open_settings(Back::Game);
                self.settings_screen.show_spread(0);
                return true;
            }
            Outcome::SetFit(f) => {
                if self.settings.screen != f {
                    self.settings.screen = f;
                    self.save_settings();
                }
            }
            Outcome::SetLayout(l) => {
                if self.settings.layout != l {
                    self.settings.layout = l;
                    s.show_toast(format!("Screens · {}", l.name()));
                    self.save_settings();
                }
            }
            Outcome::ToggleLid => {
                let closed = !s.console.lid_closed();
                s.console.set_lid(closed);
                s.show_toast(if closed { "Lid closed" } else { "Lid open" });
            }
            Outcome::QuitToLibrary => {
                self.quit_to_library();
                return true;
            }
            Outcome::FullScreen => self.fullscreen_request = true,
            Outcome::AnswerResume(yes) => {
                s.answer_resume(yes);
                self.game_screen.play();
            }
        }
        let _ = now;
        false
    }

    /// Draw the game window into the canvas (also used by the render tests).
    pub fn render_game(&mut self, w: u32, h: u32, fullscreen: bool) {
        self.canvas.resize(w, h);
        if self.session.is_none() {
            return;
        }
        let (pic_w, pic_h) = self.compose();
        let s = self.session.as_mut().expect("session");
        let toast = s.toast_at(Instant::now()).map(str::to_string);
        let view = View {
            pic: &self.pic,
            pic_w,
            pic_h,
            game: &s.game,
            fps: s.fps.fps,
            screens: self.settings.view(),
            lid: s.console.lid_closed(),
            slots: &s.slots,
            slot: self.slot_cursor,
            fast: s.fast,
            ff_label: self.settings.ff_limit.label(),
            fit: self.settings.screen,
            fixed_scale: self.opts.scale,
            sav_written: s.sav_written,
            toast: toast.as_deref(),
            fullscreen,
        };
        self.game_screen.render(&mut self.canvas, &view);
    }

    /// Draw the current screen and present it.
    pub fn render(&mut self, video: &mut Video) -> Result<()> {
        let (w, h) = video.size();
        match self.screen {
            Screen::Game => {
                let Some(s) = self.session.as_mut() else { return Ok(()) };
                if !s.fast || s.last_present.elapsed() >= FAST_FORWARD_PRESENT {
                    self.render_game(w as u32, h as u32, video.is_fullscreen());
                    video.present_canvas(&self.canvas)?;
                    if let Some(s) = self.session.as_mut() {
                        s.last_present = Instant::now();
                    }
                } else {
                    video.poll();
                }
                if let Some(s) = self.session.as_mut()
                    && s.last_title.elapsed() >= TITLE_REFRESH
                {
                    video.set_title(&s.title());
                    s.last_title = Instant::now();
                }
            }
            Screen::SaveStates { .. } => {
                self.canvas.resize(w as u32, h as u32);
                let (slots, game, running) = match (&self.session, &self.states_rom) {
                    (Some(s), _) => (&s.slots, s.game.as_str(), true),
                    (None, Some((_, name, slots))) => (slots, name.as_str(), false),
                    (None, None) => return Ok(()),
                };
                let ctx = StatesCtx { slots, game, running };
                if let Some(screen) = self.states.as_mut() {
                    screen.render(&mut self.canvas, &ctx);
                }
                video.present_canvas(&self.canvas)?;
            }
            Screen::Settings { .. } => {
                self.canvas.resize(w as u32, h as u32);
                let ctx = SettingsCtx {
                    settings: &mut self.settings,
                    keymap: &mut self.keymap,
                    padmap: &mut self.padmap,
                    hotkeys: &mut self.hotkeys,
                    audio_devices: &self.audio_devices,
                    rebinding: false,
                };
                self.settings_screen.render(&mut self.canvas, &ctx);
                video.present_canvas(&self.canvas)?;
            }
            Screen::Library => {
                self.canvas.resize(w as u32, h as u32);
                self.library.poll();
                self.library_screen.render(&mut self.canvas, &self.library);
                video.present_canvas(&self.canvas)?;
                if !self.title_is_library {
                    video.set_title(config::APP_NAME);
                    self.title_is_library = true;
                }
            }
        }
        Ok(())
    }

    /// Sleep until the next frame is due.
    pub fn pace(&mut self) {
        match (self.screen, self.session.as_mut()) {
            (Screen::Game, Some(s)) if !s.paused => {
                if self.opts.fullspeed {
                    return;
                }
                let base_period = config::frame_period();
                if s.fast {
                    if let Some(n) = self.ff_limit.filter(|n| *n > 1) {
                        s.pacer.wait(base_period / n);
                    }
                    return;
                }
                let period = match (&s.audio, self.settings.pacing) {
                    (Some(a), crate::settings::Pacing::AudioClocked) => paced_period(base_period, a.fill(), a.target_fill(), AUDIO_PACE_MAX_ADJUST),
                    _ => base_period,
                };
                s.pacer.wait(period);
            }
            (_, s) => {
                if let Some(s) = s {
                    s.pacer.reset();
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }
    }

    /// Final save flush, remembered window size and the exit statistics line.
    pub fn shutdown(&mut self, window: (usize, usize)) {
        if !self.opts.exact_window && !self.opts.fullscreen {
            self.settings.window = Some((window.0 as u32, window.1 as u32));
            self.save_settings();
        }
        if let Some(mut s) = self.session.take() {
            self.finish_session(&mut s);
            let audio_stats = match &s.audio {
                Some(a) => format!("audio underruns {}, dropped frames {}", a.underruns(), a.dropped()),
                None => "no audio".to_string(),
            };
            let wall = s.started.elapsed().as_secs_f64();
            println!(
                "exit after {} frames in {wall:.2}s (avg {:.2} fps); late frames {}; sleep margin {:?}; {audio_stats}",
                s.frames,
                s.frames as f64 / wall.max(1e-9),
                s.pacer.late_frames,
                s.pacer.margin()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glue::tests::test_rom;
    use crate::layout::Layout;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pear-app-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn session(rom: &Path) -> Session {
        Session::new(rom, AudioMode::Off, None, 10, None).unwrap()
    }

    fn rom_in(tag: &str) -> (PathBuf, PathBuf) {
        let dir = temp(tag);
        let rom = dir.join("Loop (World).nds");
        std::fs::write(&rom, test_rom()).unwrap();
        (dir, rom)
    }

    #[test]
    fn firmware_writes_are_kept_for_the_next_session() {
        let (dir, rom) = rom_in("firmware");
        let path = dir.join("firmware.bin");
        let new = |p: &Path| Session::new(&rom, AudioMode::Off, None, 10, Some(p.to_path_buf())).unwrap();
        let mut s = new(&path);
        s.step();
        s.flush_save();
        assert!(!path.exists(), "nothing written while the game leaves the FLASH alone");
        // a game writes an access point byte over SPI
        s.console.nds.sys.firmware[0x3_FA40] = 0x5A;
        s.console.nds.sys.spi.firmware_written = true;
        s.step();
        s.flush_save();
        assert_eq!(std::fs::read(&path).unwrap()[0x3_FA40], 0x5A);
        let mut again = new(&path);
        assert_eq!(again.console.firmware()[0x3_FA40], 0x5A, "the next session boots with it");
        again.reset();
        assert_eq!(again.console.firmware()[0x3_FA40], 0x5A, "a power cycle keeps it");
        // a file that is not a firmware image is ignored: the default one boots
        std::fs::write(&path, [1u8; 16]).unwrap();
        assert_eq!(new(&path).console.firmware(), session(&rom).console.firmware());
    }

    #[test]
    fn titles_come_from_the_file_name() {
        assert_eq!(game_title(Path::new("C:/Games/Mario Kart DS (USA) (En,Fr,Es).nds")), "Mario Kart DS");
        assert_eq!(game_title(Path::new("hello.nds")), "hello");
    }

    #[test]
    fn start_slot_loads_a_saved_state_and_an_empty_one_keeps_the_boot() {
        let (dir, rom) = rom_in("slot");
        let mut s = session(&rom);
        assert!(!s.load_start_slot(4), "empty slot");
        assert_eq!(s.console.frame_count(), 0, "the boot is untouched");
        for _ in 0..30 {
            s.step();
        }
        s.save_slot(4).unwrap();
        let frame = s.console.frame_count();
        let mut fresh = session(&rom);
        assert!(fresh.load_start_slot(4));
        assert_eq!(fresh.console.frame_count(), frame, "booted from slot 4");
        let mut e = session(&rom);
        assert!(!e.load_start_slot(5));
        assert_eq!(e.toast.as_ref().map(|t| t.0.as_str()), Some("Slot 5 is empty"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitting_keeps_the_place_and_the_next_start_offers_it() {
        let (dir, rom) = rom_in("resume");
        let mut s = session(&rom);
        s.offer_resume(ResumeMode::Ask);
        assert!(s.resume_prompt.is_none() && !s.paused, "nothing to resume yet");
        for _ in 0..40 {
            s.step();
        }
        s.save_resume().unwrap();
        let place = s.console.frame_count();
        assert!(s.slots.slots.iter().all(|m| m.is_none()), "not one of the eight slots");
        assert!(crate::slots::slot_path(&rom, 9).is_file(), "<rom>.s9.state");

        let mut ask = session(&rom);
        ask.offer_resume(ResumeMode::Ask);
        assert!(ask.paused, "the game waits for the answer");
        let pic = ask.resume_prompt.clone().expect("the picture at quitting");
        assert_eq!(pic.len(), config::SCREEN_W * config::SCREEN_H);
        ask.answer_resume(true);
        assert!(!ask.paused && ask.resume_prompt.is_none());
        assert_eq!(ask.console.frame_count(), place, "resumed");

        let mut fresh = session(&rom);
        fresh.offer_resume(ResumeMode::Ask);
        fresh.answer_resume(false);
        assert_eq!(fresh.console.frame_count(), 0, "Start over boots fresh");

        let mut always = session(&rom);
        always.offer_resume(ResumeMode::Always);
        assert!(always.resume_prompt.is_none() && !always.paused);
        assert_eq!(always.console.frame_count(), place);

        let mut off = session(&rom);
        off.offer_resume(ResumeMode::Off);
        assert!(off.resume_prompt.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn states_from_an_older_version_start_fresh_with_a_notice() {
        let (dir, rom) = rom_in("oldstates");
        let mut s = session(&rom);
        for _ in 0..5 {
            s.step();
        }
        let old = crate::slots::SlotFormat { core_version: pear_core::state::STATE_VERSION + 1, ..DS_SLOTS };
        old.save(&Machine::new(&mut s.console), &rom, crate::glue::RESUME_SLOT, 1).unwrap();
        for mode in [ResumeMode::Ask, ResumeMode::Always] {
            let mut r = session(&rom);
            r.offer_resume(mode);
            assert!(r.resume_prompt.is_none() && !r.paused, "{mode:?}: no question, play starts");
            assert_eq!(r.console.frame_count(), 0, "{mode:?}: a fresh boot");
            let toast = r.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
            assert!(toast.contains("older version"), "{mode:?}: {toast:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_ahead_shows_a_later_frame_and_keeps_the_real_one() {
        let (dir, rom) = rom_in("runahead");
        let mut ahead = session(&rom);
        ahead.run_ahead = 2;
        let mut replay = session(&rom);
        for _ in 0..8 {
            ahead.step();
            replay.step();
        }
        assert_eq!(ahead.console.save_state(), replay.console.save_state(), "the real machine is untouched");
        assert_eq!(ahead.frames, 8);
        replay.step();
        replay.step();
        assert_eq!(ahead.console.top(), replay.console.top(), "the picture is two frames on");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rewind_steps_back_through_recent_frames() {
        let (dir, rom) = rom_in("rewind");
        let mut s = session(&rom);
        s.set_rewind_seconds(1);
        for _ in 0..80 {
            s.step();
        }
        let cap = (config::fps() / REWIND_EVERY as f64).round() as usize;
        assert_eq!(s.rewind.len(), cap, "one second of states");
        let now = s.console.frame_count();
        assert!(s.rewind_step());
        let back = s.console.frame_count();
        assert!(back < now && back + 2 * REWIND_EVERY >= now, "{back} vs {now}");
        s.set_rewind_seconds(0);
        assert!(!s.rewind_step(), "off");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_runs_resets_and_saves_slots() {
        let (dir, rom) = rom_in("session");
        let mut s = session(&rom);
        assert_eq!(s.game, "Loop");
        assert!(s.sav_written.is_none(), "no .sav yet");
        s.set_buttons(crate::input::A);
        s.set_touch(Some((10, 20)));
        for _ in 0..3 {
            s.step();
        }
        assert_eq!(s.frames, 3);
        s.save_slot(1).unwrap();
        assert!(s.slots.get(1).is_some());
        s.reset();
        assert_eq!(s.console.touch(), Some((10, 20)), "the pen stays across a reset");
        assert!(s.load_slot(1).is_ok());
        // a game that has used its chip: the .sav is written beside the ROM
        assert!(s.console.nds.sys.cartbus.backup.fix(&vec![0xFF; 0x2000]));
        s.console.nds.sys.cartbus.backup.dirty = true;
        s.step();
        s.flush_save();
        assert!(crate::glue::save_path_for(&rom).is_file());
        assert!(s.sav_written.is_some(), "the foot says when");
        let again = session(&rom);
        assert!(again.sav_written.is_some(), "the file's time at start");
        assert_eq!(again.console.nds.sys.cartbus.backup.size(), 0x2000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fast_forward_is_a_toggle_that_rests_while_paused() {
        let (dir, rom) = rom_in("ff");
        let mut s = session(&rom);
        s.ff_on = true;
        s.update_fast();
        assert!(s.fast);
        s.set_paused(true);
        assert!(!s.fast && s.ff_on, "paused: not running fast, still switched on");
        s.set_paused(false);
        assert!(s.fast);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn cli(args: &[&str]) -> Cli {
        use clap::Parser;
        Cli::parse_from(std::iter::once("pear").chain(args.iter().copied()))
    }

    #[test]
    fn the_app_routes_the_pause_panel_layouts_and_the_lid() {
        let (dir, rom) = rom_in("route");
        let rom_s = rom.to_string_lossy().into_owned();
        let mut app = App::with_settings(&cli(&[&rom_s, "--no-audio"]), Settings::default(), None).unwrap();
        assert_eq!(app.screen, Screen::Game);
        assert!(!app.handle_outcome(Outcome::Pause, Instant::now()));
        assert!(app.session.as_ref().unwrap().paused);
        assert_eq!(app.game_screen.mode, Mode::Paused);
        app.handle_outcome(Outcome::SetLayout(Layout::Hybrid), Instant::now());
        assert_eq!(app.settings.layout, Layout::Hybrid);
        app.handle_outcome(Outcome::ToggleLid, Instant::now());
        assert!(app.session.as_ref().unwrap().console.lid_closed());
        app.handle_outcome(Outcome::SaveState, Instant::now());
        assert!(app.session.as_ref().unwrap().slots.get(1).is_some());
        app.handle_outcome(Outcome::Resume, Instant::now());
        assert!(!app.session.as_ref().unwrap().paused);
        app.render_game(1280, 800, false);
        assert!(app.handle_outcome(Outcome::QuitToLibrary, Instant::now()));
        assert_eq!(app.screen, Screen::Library);
        assert!(!app.quit, "back to the library");
        // --exit-on-quit: Quit ends the program
        let mut app = App::with_settings(&cli(&[&rom_s, "--no-audio", "--exit-on-quit", "--no-resume"]), Settings::default(), None).unwrap();
        app.handle_outcome(Outcome::QuitToLibrary, Instant::now());
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The mouse held on the bottom screen is the stylus; it lifts when the button does and
    /// whenever the game is paused.
    #[test]
    fn the_mouse_is_the_stylus_on_the_bottom_screen() {
        let (dir, rom) = rom_in("touch");
        let rom_s = rom.to_string_lossy().into_owned();
        let mut app = App::with_settings(&cli(&[&rom_s, "--no-audio", "--no-resume"]), Settings::default(), None).unwrap();
        app.render_game(1280, 800, false);
        // vertical at 1x in 1280x700 under the 56 px head: the bottom screen starts at y 406
        let held = UiInput { mouse: (512.0 + 30.0, 406.0 + 40.0), mouse_down: true, ..UiInput::default() };
        app.update_game(&held, false, false).unwrap();
        assert_eq!(app.session.as_ref().unwrap().console.touch(), Some((30, 40)));
        app.update_game(&UiInput { mouse: held.mouse, ..UiInput::default() }, false, false).unwrap();
        assert_eq!(app.session.as_ref().unwrap().console.touch(), None, "lifted");
        let on_top = UiInput { mouse: (512.0 + 30.0, 214.0 + 40.0), mouse_down: true, ..UiInput::default() };
        app.update_game(&on_top, false, false).unwrap();
        assert_eq!(app.session.as_ref().unwrap().console.touch(), None, "the top screen is not touchable");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
