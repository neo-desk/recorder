//! NeoCap: record the screen, one window, or an area you frame.
//!
//!     cargo run -p neo-recorder
//!     cargo run -p neo-recorder -- --mode area --record --for 10
//!     cargo run -p neo-recorder -- --mode window --window Firefox --record
//!     cargo run -p neo-recorder -- --snapshot target/snapshots
//!
//! `--mode screen|window|area` picks what to record. A window is chosen
//! with `--window-id N` (its number), `--pid N` (a process's largest
//! window), `--app NAME` (the app of exactly that name) or `--window TEXT`
//! (the app called TEXT, else the first whose app or title has TEXT in
//! it); `--list-windows` prints the windows there are, a line to each:
//! number, process, app and title, with tabs between. `--record` starts
//! straight away, `--screenshot` takes a screenshot instead, `--for SECONDS` stops by itself, `--mic` records the
//! microphone, `--sound` records the computer's sound, `--gif` saves a GIF instead of a movie, and `--include-bar`
//! lets the recording bar appear in the recording. `--hidden` starts in the
//! tray without showing the window, which is how it starts at login.
//!
//! For scripts: `--screenshot` with `--hidden`, or with `--out FILE`, takes
//! the picture and ends, showing nothing. The file's name is printed; it
//! ends with 0 if the picture was taken, 2 if there was no such window,
//! and 1 if it could not be taken. A window is taken whole even when
//! other windows are over it. The clipboard is left alone.
//!
//! The Recorder keeps an icon in the menu bar or system tray, and by default
//! the installed app starts at login so the shortcut is always ready. A
//! build run from Cargo's `target` folder does not add itself to startup
//! unless you turn that on. `--dir FOLDER` saves
//! somewhere other than the Movies or Videos folder.
//!
//! Command+Shift+S (Ctrl+Shift+S elsewhere) brings up the same frame to take
//! a screenshot instead: a PNG of the screen, a window or the framed area,
//! saved and also copied to the clipboard, ready to paste.
//!
//! While recording, the window shrinks to a small bar with the time, Pause
//! and Stop, kept out of the recording where the system allows. Command+
//! Shift+R on macOS, Ctrl+Shift+R elsewhere, brings NeoCap up from
//! anywhere, set to record the whole screen, and stops a recording. In Area mode the window becomes a hollow
//! frame: drag and resize it over what you want, then press Record.

// Release builds on Windows open no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod capture;
mod displays;
mod hotkeys;
mod identify;
mod library;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod matroska;
#[cfg(target_os = "macos")]
mod mac_record;
mod media;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod mix;
mod pane;
mod pane_state;
mod sound;
#[cfg(test)]
mod pane_tests;
mod tray;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use neo::prelude::*;
use neo::{Color, Cx, CursorIcon, DrawCx, Event, EventCx, Key, KeyEvent, Limits, Point, PointerButton, Proxy, Rect, ResizeEdge, Size, Status, TextLayout, TextStyle, Widget, WindowGeometry, WindowRequest, WindowState};
use neo_desktop::capture_keys::{self, Action, Combo};
use neo_desktop::fs::{human_size, user_dir};
use neo_desktop::ui::notice;
use neo::frp::{self as frp, Behavior, Listener, Mut, Sample, Sink, Time};
use neo::frp::Event as Happens;
use neo::{Inputs, Outputs, Reactive};
use neo_desktop::control::{Commands, Effect, Reply};
use neo_desktop::live::{Known, Live};
use neo_desktop::reactive::Shared;
use neo_desktop::{Desktop, DesktopMsg};
use serde_json::{Value, json};

use audio::Side;
use capture::{Options, Saved, Session, Target, WindowInfo};
use pane::{Page, Slide, Watching};
use tray::{Tray, TrayAction, TrayState};

/// Where the NeoCap that is running notes the port it hears on, and what
/// asks it to show itself: see `one_copy`.
fn inbox_file() -> PathBuf {
    neo_desktop::config_dir().join("neo-cap.port")
}
const SHOW: &str = "\u{1}show";

/// The window's size, and the pane's before it knows the screen's.
const POPUP: Size = Size { w: 460.0, h: 700.0 };
/// The bar shown while recording.
const BAR: Size = Size { w: 300.0, h: 60.0 };
const FRAME: Size = Size { w: 760.0, h: 520.0 };
/// Thickness of the frame's outline, which is left out of the recording.
const BORDER: f32 = 3.0;
/// Size of the drag handles on the outline, and how close counts as a grab.
const HANDLE: f32 = 10.0;
const GRAB: f32 = 16.0;
/// Below this width the frame's controls shrink to icons.
const NARROW: f32 = 640.0;
const SHOT_SHORTCUT: &str = if cfg!(target_os = "macos") { "⌘⇧S" } else { "Ctrl+Shift+S" };
const SHORTCUT: &str = if cfg!(target_os = "macos") { "⌘⇧R" } else { "Ctrl+Shift+R" };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Screen,
    Window,
    Area,
}

const MODES: [Mode; 3] = [Mode::Screen, Mode::Window, Mode::Area];

impl Mode {
    /// Its name for `--mode`, commands and events: `screen`, `window` or `area`.
    fn name(self) -> &'static str {
        match self {
            Mode::Screen => "screen",
            Mode::Window => "window",
            Mode::Area => "area",
        }
    }

    fn named(name: &str) -> Option<Mode> {
        MODES.into_iter().find(|m| m.name() == name)
    }
}

/// What Enter and the main button do: the last thing the user reached for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    Record,
    Screenshot,
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    /// The window has been told to hide; capture starts once it is gone.
    Starting(Target),
    /// The window has been told to hide; the screenshot is taken once it is gone.
    Shooting(Target),
    /// The user is dragging out an area: on NeoCap's own dimmed overlay,
    /// or with the system's crosshair where that is used instead.
    Picking,
    /// A screenshot was just taken: the screen flashes, so it feels taken.
    Flash(Saved),
    Recording,
    Saving,
    Done(Saved),
    Failed(String),
}

/// What a restart waits for in `phase`, if anything: while a recording is
/// made or saved, restarting would lose it. It reads after "restarts once".
fn restart_hold(phase: &Phase) -> Option<&'static str> {
    matches!(phase, Phase::Starting(_) | Phase::Recording | Phase::Saving).then_some("the recording is saved")
}

struct Recorder {
    /// NeoCap shows itself as a pane that slides in over the screen (see
    /// `pane`), as it does on Windows, and not as a window: `look` in its
    /// settings file.
    pane: bool,
    mode: Mode,
    intent: Intent,
    phase: Phase,
    /// Whether the window is wanted on screen when nothing is being recorded.
    shown: bool,
    windows: Vec<WindowInfo>,
    selected: Option<u64>,
    /// The choices of what to record and how, as they stand after the
    /// message being handled: a fold of their own (see [`Choices`]).
    choices: Choices,
    /// What the desktop says, as it stood at the message being handled.
    env: Env,
    /// The inputs and outputs there are, as last listed.
    inputs: Vec<audio::Device>,
    outputs: Vec<audio::Device>,
    /// Why the computer's sound cannot be recorded here, if it cannot.
    sound_refused: Option<&'static str>,
    /// The device menu that is open, and the field it hangs from.
    device_menu: Option<(Side, Rect)>,
    /// The window's content area on the screen, for Area mode.
    frame: Rect,
    screen: Rect,
    scale: f32,
    /// Where the window was when recording began, to put it back afterwards.
    home: Option<Point>,
    /// What is being recorded, to keep the recording bar clear of it.
    subject: Option<Rect>,
    session: Option<Session>,
    permitted: bool,
    proxy: Option<Proxy<Msg>>,
    /// Kept alive so the shortcut stays registered.
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey_error: Option<String>,
    /// The shortcuts, in the order of [`Action::ALL`]; `None` if turned off.
    keys: [Option<Combo>; 3],
    /// Those the system has bound.
    bound: Vec<(Action, HotKey)>,
    /// Those another program has.
    taken: Vec<Action>,
    /// The shortcut being chosen, and why what was pressed would not do.
    rebinding: Option<Action>,
    key_note: Option<String>,
    /// Whether the pane was up when last looked: see [`Recorder::settle`].
    up: bool,
    /// How far out it is.
    slide: Slide,
    /// The display it comes out on, in physical pixels.
    place: Option<displays::Place>,
    /// Whether any window of NeoCap's was in sight when last looked.
    seen: bool,
    page: Page,
    /// The window has the keyboard.
    has_focus: bool,
    /// Until when losing the keyboard does not put the pane away: other
    /// copies of NeoCap are showing the displays their numbers.
    quiet_until: Option<Time>,
    /// Where the area frame was put when it last came up under the pane's rule.
    framed_at: Option<Point>,
    /// The icons of the apps whose windows are listed, by process, each
    /// read the first time it is shown. None for one that has none.
    window_icons: RefCell<HashMap<u32, Option<neo::Image>>>,
    /// The recordings listed in the pane, and what has been seen inside
    /// them, each with the size it then was.
    clips: Vec<library::Clip>,
    looks: HashMap<PathBuf, (u64, Option<(neo::Image, f64)>)>,
    /// Those being looked into.
    looking: HashSet<PathBuf>,
    /// The recording in the pane's player.
    watching: Option<Watching>,
    volume: f32,
    muted: bool,
    /// The screen recorded in the background, its last minutes kept; what
    /// was chosen for it when it was begun; and why it is not going, or
    /// what became of the last saving, to say under the option.
    replay: Option<capture::Replay>,
    replaying: Replaying,
    replay_note: Option<String>,
    /// How many times one has been asked for, so that one that arrives after
    /// another was asked for is known for what it is.
    replay_asked: u64,
    /// One being begun, on a thread of its own.
    replay_starting: Option<(capture::Begun, std::thread::JoinHandle<()>)>,
    /// Failures to begin one, in a row, and when the last was.
    replay_failures: u32,
    replay_failed: Time,
    /// Replays being saved.
    saves: Vec<std::thread::JoinHandle<()>>,
    /// Something has been recorded or taken, or begun to be.
    worked: bool,
    /// The displays there are, as the background recording numbers them.
    displays: Vec<(u32, (i32, i32, i32, i32))>,
    tray: Option<Tray>,
    tray_state: TrayState,
    autostart_error: Option<String>,
    /// A problem to report once the recording made so far has been saved.
    status_after_stop: Option<String>,
    /// The recording being finished and saved, behind the window.
    saving: Option<std::thread::JoinHandle<()>>,
    /// Off for screenshots and tests, which must not grab a system-wide shortcut.
    register_hotkey: bool,
    /// Start recording as soon as the window is up (`--record`).
    auto_record: bool,
    /// Take a screenshot as soon as the window is up (`--screenshot`).
    auto_shot: bool,
    /// A screenshot has been asked for and has not come back yet.
    shot_in_flight: bool,
    /// The drag-to-select in progress, to take down if the user asks for
    /// NeoCap's window instead.
    picker: Option<capture::Picker>,
    /// Whether NeoCap draws the selection itself: the screen dimmed, and
    /// the area dragged out left clear. Otherwise the system's does.
    own_overlay: bool,
    /// NeoCap's own selection is up.
    overlay: bool,
    /// Where on the screen the overlay really is, once the system has
    /// said. It is asked to cover the screen from its corner, but the
    /// system may put it lower, under the menu bar.
    overlay_at: Option<Point>,
    /// The screen as it stood when a screenshot was asked for, shown in
    /// its place while an area is dragged out, and what the picture is
    /// then cut from: nothing that moves afterwards is in it.
    still: Option<(capture::Still, neo::Image)>,
    /// That picture has been asked for and has not come back yet.
    stilling: bool,
    /// The drag so far, from where it began to where the mouse is, within
    /// the overlay.
    drag: Option<(Point, Point)>,
    /// When the flash after a screenshot began, in the network's time.
    flash_from: Option<Time>,
    /// When the flash was asked for, and whether its window has since been
    /// put over the whole screen: see [`FLASH_HOLD`].
    flash_asked: Option<Time>,
    flash_up: bool,
    /// How long has been recorded, as a behavior of time: what was
    /// recorded before the last pause, and since when it has gone on.
    lap: Lap,
    /// Kept alive after a screenshot is copied: on Linux the picture stays
    /// on the clipboard only while its owner is running.
    clipboard: Option<arboard::Clipboard>,
    /// Whether the last screenshot reached the clipboard, or why not.
    copied: Option<Result<(), String>>,
    /// Off for screenshots of the app and for tests, which must not replace
    /// what the user has copied.
    copy_shots: bool,
    /// Where recordings are saved (`--dir`); the Movies or Videos folder by default.
    dir: PathBuf,
    /// Where screenshots are saved; the Pictures folder by default.
    shots_dir: PathBuf,
    /// Leave the recording bar visible in recordings and screenshots (`--include-bar`).
    include_bar: bool,
    /// Stop by itself after this long (`--for`).
    stop_after: Option<Duration>,
    quit: bool,
    /// Do the work in place instead of on threads, as tests do: they have
    /// no event loop to wait on.
    inline: bool,
    /// What happened, for `neo watch` and the hooks, said once the message
    /// that made it happen has been handled.
    said: RefCell<Vec<(&'static str, Value)>>,
    /// Queries waiting for what they asked for to be saved: answered with
    /// what is said of it, or told why it was not.
    asked: RefCell<Vec<(Wanted, Reply)>>,
}

/// What a query waits for: `recorder.screenshot` and `recorder.stop`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wanted {
    Screenshot,
    Recording,
}

impl Wanted {
    /// The message that does what it asks.
    fn msg(self) -> Msg {
        match self {
            Wanted::Screenshot => Msg::Screenshot,
            Wanted::Recording => Msg::Stop,
        }
    }

    /// What is said once it is saved, which answers it.
    fn said(self) -> &'static str {
        match self {
            Wanted::Screenshot => "screenshot-saved",
            Wanted::Recording => "recording-saved",
        }
    }
}

#[derive(Clone, Debug)]
enum Msg {
    Mode(Mode),
    Select(u64),
    Refresh,
    ShowClicks(bool),
    Microphone(bool),
    /// Record the sound an output plays, or stop.
    OutputSound(bool),
    /// Open the menu of devices on one side, under the field at this rectangle.
    Devices(Side, Rect),
    /// Use this device on that side; `None` is the system's default.
    Device(Side, Option<String>),
    /// Close the device menu with nothing chosen.
    CloseDevices,
    Gif(bool),
    Record,
    Screenshot,
    /// The window is out of the way: take the screenshot.
    Shoot,
    Begin,
    Pause,
    Resume,
    Stop,
    Finished(Result<Saved, String>),
    Hotkey,
    ScreenshotHotkey,
    /// `S` pressed while dragging out a screenshot: show NeoCap's window
    /// for its other choices instead.
    PickMore,
    /// The mouse went down, or moved while down, on NeoCap's own overlay.
    PickDrag(Point, Point),
    /// It was let go.
    PickDrop,
    PickCancel,
    /// The picture of the screen as it stood, taken to choose an area of.
    Still(Result<capture::Still, String>),
    /// The drag-to-select ended: with a picture, an error, or neither.
    Picked(Option<Result<Saved, String>>),
    /// A frame of the flash after a screenshot is drawn, at this time:
    /// the first starts its fade, and the one after it has faded ends it.
    FlashFrame(Time),
    Tray(TrayAction),
    Autostart(bool),
    /// How many minutes to keep ready in the background; none stops it.
    ReplayMinutes(u32),
    /// Which display to keep: its number from 1, or -1 for all of them.
    ReplayOn(i32),
    /// Whether the background recording keeps what the computer plays, and the microphone.
    ReplayOutputSound(bool),
    ReplayMicrophone(bool),
    /// Save what the background recording holds.
    SaveReplay,
    ReplaySaved(Result<Saved, String>),
    /// See that the background recording is still going, as it was asked for.
    ReplayCheck,
    /// Time to see whether the recording is still going.
    RecordingCheck,
    /// The background recording asked for by this number has begun, or has not.
    ReplayBegun(u64, capture::Begun),
    /// A shortcut was pressed: the system's number for it.
    Pressed(u32),
    /// The pane's page.
    Show(Page),
    /// Begin choosing a shortcut, or leave off.
    Rebind(Option<Action>),
    /// A key pressed while choosing one.
    Captured(KeyEvent),
    ResetKeys,
    /// The pane has had the time it takes to slide.
    Slid,
    /// The window gained or lost the keyboard.
    Focus(bool),
    /// The dimmed screen beside the pane was clicked.
    Outside,
    /// Look again at what has been recorded.
    Library,
    /// What was seen inside a recording that was this size.
    Looked(PathBuf, u64, Option<library::Look>),
    /// Play a recording in the pane, and put the player away.
    Watch(PathBuf),
    Unwatch,
    Toggle,
    Seek(f32),
    Skip(f64),
    Volume(f32),
    Mute,
    PlayerTick,
    ShowFile(PathBuf),
    OpenFolder,
    /// The app is ending.
    Exiting,
    /// Whether this app's window is glass when the desktop's windows are.
    Glass(bool),
    Hide,
    Quit,
    /// Start again on the version installed, as NeoToolbox asks once
    /// NeoCap was updated while open: after any recording is saved.
    RestartForUpdate,
    Geometry(WindowGeometry),
    Open,
    Reveal,
    Reset,
    AskPermission,
    /// `recorder.screenshot` or `recorder.stop`, answered once what it
    /// does is saved.
    Asked(Wanted, Reply),
    /// A command a key or hook named could not be run, and why.
    CommandFailed(String),
    /// The settings file says this now.
    FromFile(FileChoices),
}

/// What NeoCap can be asked to do by name: from a key in its settings
/// file, a hook, or `neo run recorder.…`.
fn commands() -> Commands<Msg> {
    Commands::new("neo-recorder", "recorder")
        .add("record", "Starts recording what the mode says: the screen, the chosen window or the framed area.", || Msg::Record)
        .effect(Effect::Change)
        .query("screenshot", "", SHOT, "Takes a screenshot of what the mode says, saved and copied to the clipboard; answers with where it was saved.", |_, reply| Ok(Msg::Asked(Wanted::Screenshot, reply)))
        .effect(Effect::Change)
        .timeout(Duration::from_secs(30))
        .query("stop", "", FILM, "Stops the recording and saves it; answers with where it was saved.", |_, reply| Ok(Msg::Asked(Wanted::Recording, reply)))
        .effect(Effect::Change)
        // Joining the parts, or making a GIF, can take a while.
        .timeout(Duration::from_secs(300))
        .add("pause", "Pauses the recording.", || Msg::Pause)
        .effect(Effect::Change)
        .add("resume", "Goes on with a paused recording.", || Msg::Resume)
        .effect(Effect::Change)
        .add("toggle", "Does what the recording shortcut does: shows or hides the window, set to record the screen, or stops a recording.", || Msg::Hotkey)
        .effect(Effect::Change)
        .add("pick", "Does what the screenshot shortcut does: drag out an area to take, where the system allows, or else the window set to take an area.", || Msg::ScreenshotHotkey)
        .effect(Effect::Change)
        .with("mode", "mode: screen|window|area", "Chooses what to record: the whole screen, one window, or an area in a frame.", |a| {
            let name = a.text(0)?;
            Mode::named(&name.to_ascii_lowercase()).map(Msg::Mode).ok_or_else(|| format!("recorder.mode takes screen, window or area, not {name}"))
        })
        .effect(Effect::Change)
        .with("choose-window", "n: integer", "Chooses the window numbered N to record, as `neo-recorder --list-windows` numbers them.", |a| Ok(Msg::Select(a.number(0)? as u64)))
        .effect(Effect::Change)
        .add("refresh", "Looks again at what windows there are.", || Msg::Refresh)
        .effect(Effect::Read)
        .with("show-clicks", "on: bool", "Shows clicks in recordings, or not.", |a| Ok(Msg::ShowClicks(a.flag(0)?)))
        .effect(Effect::Change)
        .with("microphone", "on: bool", "Records the microphone too, or not.", |a| Ok(Msg::Microphone(a.flag(0)?)))
        .effect(Effect::Change)
        .with("computer-sound", "on: bool", "Records the computer's sound too, or not.", |a| Ok(Msg::OutputSound(a.flag(0)?)))
        .effect(Effect::Change)
        .add("save-replay", "Saves the last few minutes the background recording holds.", || Msg::SaveReplay)
        .effect(Effect::Change)
        .with("gif", "on: bool", "Saves recordings as GIFs instead of movies, or not.", |a| Ok(Msg::Gif(a.flag(0)?)))
        .effect(Effect::Change)
        .with("launch-at-startup", "on: bool", "Starts NeoCap at login, or not.", |a| Ok(Msg::Autostart(a.flag(0)?)))
        .effect(Effect::Change)
        .add("show", "Shows the window.", || Msg::Tray(TrayAction::Show))
        .effect(Effect::Change)
        .add("hide", "Puts the window away.", || Msg::Hide)
        .effect(Effect::Change)
        .add("open", "Opens what was just saved: a screenshot in Photos, a recording in Videos.", || Msg::Open)
        .effect(Effect::Change)
        .add("reveal", "Shows what was just saved in its folder.", || Msg::Reveal)
        .effect(Effect::Change)
        .add("done", "Goes back from what was saved, or what went wrong, to choosing what to record.", || Msg::Reset)
        .effect(Effect::Change)
        .add("ask-permission", "Asks the system for leave to record the screen.", || Msg::AskPermission)
        .effect(Effect::Change)
        .add("quit", "Finishes any recording and quits.", || Msg::Quit)
        .effect(Effect::Change)
        .add("updates.restart", "Starts NeoCap again on the version installed: at once, or once a recording is saved.", || Msg::RestartForUpdate)
        .effect(Effect::Change)
        .event("recording-started", "mode: screen|window|area, path: file", "A recording began: of the screen, a window or an area, to be saved at path.")
        .event("recording-saved", FILM_FIELDS, "A recording was stopped and saved.")
        .event("replay-saved", FILM_FIELDS, "The last minutes of the background recording were saved.")
        .event("screenshot-saved", SHOT_FIELDS, "A screenshot was saved; copied says whether it is on the clipboard too.")
        .event("failed", "error: text", "A recording or screenshot could not be made, or stopped early.")
}

/// What is said of a screenshot saved, and what `recorder.screenshot` answers.
const SHOT_FIELDS: &str = "path: image, bytes: integer, copied: bool";
const SHOT: &str = "{path: image, bytes: integer, copied: bool}";
/// What is said of a recording saved, and what `recorder.stop` answers: its
/// length in seconds.
const FILM_FIELDS: &str = "path: file, seconds: number, bytes: integer";
const FILM: &str = "{path: file, seconds: number, bytes: integer}";

/// The Recorder's own settings: `launch-at-startup` in `apps/neo-recorder.toml`.
mod settings {
    use neo_desktop::config::File;

    const KEY: &[&str] = &["launch-at-startup"];

    /// Whether to start at login, if the user has ever chosen.
    pub fn load() -> Option<bool> {
        // Kept in `recorder.conf` before, which is still read if nothing newer says.
        File::app("neo-recorder").flag(KEY).or_else(|| parse(&std::fs::read_to_string(neo_desktop::config_dir().join("recorder.conf")).ok()?))
    }

    /// Reads the old `recorder.conf`.
    pub fn parse(src: &str) -> Option<bool> {
        src.lines().find_map(|l| l.trim().strip_prefix("launch-at-startup")).and_then(|v| match v.trim_start_matches([' ', '=']).trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
    }

    pub fn save(launch_at_startup: bool) {
        let mut file = File::app("neo-recorder");
        file.set(KEY, launch_at_startup);
        let _ = file.save();
    }

    /// Where each side's device is kept: its name in the sound system.
    fn device_key(side: super::Side) -> &'static [&'static str] {
        match side {
            super::Side::Input => &["audio-input"],
            super::Side::Output => &["audio-output"],
        }
    }

    /// The device chosen for one side, if one has been; else the default.
    pub fn device(side: super::Side) -> Option<String> {
        File::app("neo-recorder").text(device_key(side)).filter(|n| !n.is_empty()).map(str::to_string)
    }

    /// Keeps the device chosen for one side; `None` goes back to the default.
    pub fn save_device(side: super::Side, name: Option<&str>) {
        let mut file = File::app("neo-recorder");
        match name {
            Some(n) => file.set(device_key(side), n),
            None => file.remove(device_key(side)),
        }
        let _ = file.save();
    }

    /// Whether NeoCap is a pane that slides in over the screen, as it is
    /// unless `look` says `window` or no window can be placed here.
    pub fn pane() -> bool {
        neo::can_place_windows() && look(File::app("neo-recorder").text(&["look"]))
    }

    pub fn look(said: Option<&str>) -> bool {
        match said {
            Some("pane") => true,
            Some("window") => false,
            _ => true,
        }
    }

    /// Keeps the choices the pane makes for good. Not from a test, which
    /// must not write over the user's.
    pub fn keep(set: impl FnOnce(&mut File)) {
        if cfg!(test) {
            return;
        }
        let mut file = File::app("neo-recorder");
        set(&mut file);
        let _ = file.save();
    }

    /// Whether this is an installed copy and not one run from Cargo's build
    /// folder, which should not add itself to startup uninvited.
    pub fn installed() -> bool {
        std::env::current_exe().is_ok_and(|p| !p.components().any(|c| c.as_os_str() == "target"))
    }
}

fn recordings_dir() -> PathBuf {
    if cfg!(target_os = "macos") { neo_desktop::fs::home_dir().join("Movies") } else { user_dir("VIDEOS") }
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Recorder {
    fn new(register_hotkey: bool) -> Self {
        Self {
            pane: false,
            mode: Mode::Screen,
            intent: Intent::Record,
            phase: Phase::Idle,
            shown: true,
            windows: capture::windows(),
            selected: None,
            choices: Choices::default(),
            env: Env::default(),
            inputs: audio::devices(Side::Input),
            outputs: audio::devices(Side::Output),
            sound_refused: audio::output_refused(),
            device_menu: None,
            frame: Rect::ZERO,
            screen: Rect::ZERO,
            scale: 1.0,
            home: None,
            subject: None,
            session: None,
            permitted: capture::permitted(),
            proxy: None,
            hotkeys: None,
            hotkey_error: None,
            keys: Action::ALL.map(|a| Some(a.default_keys())),
            bound: vec![],
            taken: vec![],
            rebinding: None,
            key_note: None,
            up: false,
            slide: Slide::OUT,
            place: None,
            seen: false,
            page: Page::Main,
            has_focus: false,
            quiet_until: None,
            framed_at: None,
            window_icons: Default::default(),
            clips: vec![],
            looks: HashMap::new(),
            looking: HashSet::new(),
            watching: None,
            volume: 1.0,
            muted: false,
            replay: None,
            replaying: Replaying::default(),
            replay_note: None,
            replay_asked: 0,
            replay_starting: None,
            replay_failures: 0,
            replay_failed: 0.0,
            saves: vec![],
            worked: false,
            displays: vec![],
            tray: None,
            tray_state: TrayState::default(),
            autostart_error: None,
            status_after_stop: None,
            saving: None,
            register_hotkey,
            auto_record: false,
            auto_shot: false,
            shot_in_flight: false,
            picker: None,
            own_overlay: cfg!(any(target_os = "macos", windows)),
            overlay: false,
            overlay_at: None,
            still: None,
            stilling: false,
            drag: None,
            flash_from: None,
            flash_asked: None,
            flash_up: false,
            lap: Lap::default(),
            clipboard: None,
            copied: None,
            copy_shots: register_hotkey,
            dir: recordings_dir(),
            shots_dir: user_dir("PICTURES"),
            include_bar: false,
            stop_after: None,
            quit: false,
            inline: false,
            said: RefCell::new(vec![]),
            asked: RefCell::new(vec![]),
        }
    }

    /// The part of the screen inside the frame, in Area mode.
    fn area(&self) -> Rect {
        Rect::new(self.frame.x + BORDER, self.frame.y + BORDER, (self.frame.w - BORDER * 2.0).max(0.0), (self.frame.h - BORDER * 2.0).max(0.0))
    }

    fn target(&self) -> Result<Target, String> {
        match self.mode {
            Mode::Screen => Ok(Target::Screen),
            Mode::Window => self.selected.and_then(|id| self.windows.iter().find(|w| w.id == id)).cloned().map(Target::Window).ok_or_else(|| "Choose a window to record first.".into()),
            Mode::Area => {
                let a = self.area();
                if a.w < 32.0 || a.h < 32.0 { Err("Make the frame a little bigger.".into()) } else { Ok(Target::Area(a)) }
            }
        }
    }

    /// Puts the picture at `path` on the clipboard, ready to paste.
    fn copy_picture(&mut self, path: &std::path::Path) -> Result<(), String> {
        let (width, height, bytes) = capture::read_png(path)?;
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        let clipboard = self.clipboard.as_mut().expect("set above");
        clipboard.set_image(arboard::ImageData { width, height, bytes: bytes.into() }).map_err(|e| e.to_string())
    }

    /// Whether a hidden window can be brought back: by the shortcut or the tray.
    fn can_hide(&self) -> bool {
        self.tray.is_some() || self.bound.iter().any(|(action, _)| *action == Action::Open)
    }

    /// Adds the tray icon. Called once the event loop is running, which
    /// macOS needs.
    fn add_tray(&mut self) {
        let Some(proxy) = self.proxy.clone() else { return };
        self.tray_state = self.tray_now();
        // No tray is not fatal: the window and shortcut still work.
        match Tray::new(self.tray_state, move |action| {
            proxy.send(Msg::Tray(action));
        }) {
            Ok(tray) => self.tray = Some(tray),
            Err(e) => eprintln!("neo-recorder: no tray icon: {e}"),
        }
    }

    /// What the tray's icon and menu should say. Only with the pane is
    /// there anywhere to turn the background recording on.
    fn tray_now(&self) -> TrayState {
        TrayState { recording: self.busy(), autostart: self.choices.autostart, replay: self.pane.then(|| if self.replay.is_some() { self.replaying.minutes } else { 0 }) }
    }

    /// Makes startup match the setting, and points it at this copy of the app.
    fn apply_autostart(&mut self) {
        let Ok(program) = std::env::current_exe() else { return };
        let entry = neo_desktop::autostart::Entry { id: "org.neo.Recorder", name: "NeoCap", program: &program, args: &["--hidden"] };
        let result = if self.choices.autostart {
            if neo_desktop::autostart::is_enabled(&entry) { Ok(()) } else { neo_desktop::autostart::enable(&entry) }
        } else {
            neo_desktop::autostart::disable(&entry)
        };
        self.autostart_error = result.err().map(|e| format!("Could not change the startup setting: {e}"));
    }

    /// Where the recording bar goes: just below what is being recorded, or
    /// above it, so the bar is out of the picture even where the system
    /// cannot hide it. Full-screen recordings put it at the bottom centre.
    fn bar_origin(&self) -> Point {
        let s = self.screen;
        let gap = 10.0;
        let (cx, y) = match self.subject {
            Some(r) if r.bottom() + gap + BAR.h <= s.bottom() => (r.center().x, r.bottom() + gap),
            Some(r) if r.y - gap - BAR.h >= s.y => (r.center().x, r.y - gap - BAR.h),
            Some(r) => (r.center().x, r.bottom() - gap - BAR.h),
            None => (s.center().x, s.bottom() - BAR.h - 96.0),
        };
        let x = (cx - BAR.w * 0.5).clamp(s.x + 8.0, (s.right() - BAR.w - 8.0).max(s.x + 8.0));
        Point::new(x.round(), y.round())
    }

    /// How to record, as the choices stand.
    fn options(&self) -> Options {
        Options {
            show_clicks: self.choices.show_clicks,
            // A GIF has no sound, so there is no point recording any.
            microphone: self.choices.microphone && !self.choices.gif,
            // A device that has been unplugged gives way to the default.
            input: audio::resolve(self.choices.input.as_deref(), &self.inputs).map(str::to_string),
            output_sound: self.choices.output_sound && !self.choices.gif && self.sound_refused.is_none(),
            output: audio::resolve(self.choices.output.as_deref(), &self.outputs).map(str::to_string),
            scale: self.scale,
            // The display NeoCap is on is the one recorded, where there are several.
            on: self.here(),
            show_us: self.include_bar,
        }
    }

    /// The switch for the computer's own sound, which is `on` for a recording
    /// or for the background one: how it stands, what turns it over, if it
    /// can be turned, and what is said under it.
    fn sound_offered(&self, on: bool, f: fn(bool) -> Msg) -> pane::Offered {
        match self.sound_refused {
            Some(why) => (false, None, Some(why)),
            None => (on, Some(f), None),
        }
    }

    /// What is said under the switch for showing mouse clicks.
    fn clicks_note(&self) -> &'static str {
        if capture::recorded_by_us(self.choices.output_sound, self.choices.microphone, audio::resolve(self.choices.input.as_deref(), &self.inputs).is_some()) && !capture::clicks_with_sound() { "Needs macOS 15 or newer while computer sound or a chosen microphone is recorded." } else { "" }
    }

    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Starting(_) | Phase::Recording)
    }

    fn stop(&mut self) {
        let Some(session) = self.session.take() else { return };
        self.phase = Phase::Saving;
        // The pane does not come up over what was being recorded: the news of it does.
        self.shown = !self.pane;
        let gif = self.choices.gif;
        match self.proxy.clone() {
            // Joining parts and making a GIF take a while; keep the window responsive.
            Some(proxy) => {
                self.saving = Some(std::thread::spawn(move || {
                    proxy.send(Msg::Finished(session.finish(gif)));
                }));
            }
            None => self.update(Msg::Finished(session.finish(gif))),
        }
    }
}

/// How long the screen flashes after a screenshot.
const FLASH: Duration = Duration::from_millis(260);
/// How long the flash is held at its brightest once its window is over
/// the screen, before it fades. On Windows a window is some 150 ms from
/// being put up to its first frame being seen (measured: the flash was
/// first seen at a quarter of its strength); the fade waits that out.
const FLASH_HOLD: Time = if cfg!(windows) { 0.18 } else { 0.0 };
/// And how long that is waited for, in case it is never told of.
const FLASH_WAIT: Time = 0.6;

impl Recorder {
    /// Whether to flash: not with motion reduced, and not before the
    /// screen's size is known.
    fn flashes(&self) -> bool {
        !self.env.reduce_motion && self.screen != Rect::ZERO
    }

    /// How bright the flash is at `now`: it starts strong and fades away.
    fn flash_strength(&self, now: Option<Time>) -> f32 {
        // Full strength until the fade has started.
        let t = match (self.flash_from, now) {
            (Some(from), Some(now)) => ((now - from) / FLASH.as_secs_f64()).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        };
        0.55 * (1.0 - t) * (1.0 - t)
    }

    /// The flash itself: white over everything, fading.
    fn flash(&self, now: Option<Time>) -> Element<Msg> {
        container(Space::new(Length::Fill, Length::Fill)).width(Length::Fill).height(Length::Fill).background(Background::Color(Color::WHITE.with_alpha(self.flash_strength(now)))).into()
    }

    /// Says a screenshot was taken. NeoShell shows it as a notification,
    /// with the picture and a way to find the file; without NeoShell this
    /// window says so itself.
    fn announce(&mut self, saved: Saved) {
        // A recording has a length; a screenshot has none, and a picture to show.
        let recording = !saved.length.is_zero();
        let title = if recording {
            "Recording saved"
        } else if matches!(self.copied, Some(Ok(()))) {
            "Screenshot copied to clipboard"
        } else {
            "Screenshot saved"
        };
        let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Clicking the notification opens it, in Photos or Videos.
        let mut note = neo_desktop::notify::Notification::new(title, name).reveal(&saved.path).open(&saved.path);
        if !recording {
            note = note.image(&saved.path);
        }
        // Tests must not reach a NeoShell that happens to be running here.
        let sent = !cfg!(test) && note.send();
        if self.pane && (sent || (self.shown && recording)) {
            // With the pane already out, a recording appears in its list.
            self.phase = Phase::Idle;
            self.refresh_library();
        } else if sent {
            self.phase = Phase::Idle;
            self.shown = false;
        } else {
            self.phase = Phase::Done(saved);
            self.shown = true;
        }
    }

    /// The key that, pressed while dragging out a screenshot, opens
    /// NeoCap's window instead. It is a plain letter, so it is claimed only
    /// for as long as the crosshair is up.
    fn more_key() -> HotKey {
        HotKey::new(None, Code::KeyS)
    }

    /// Hands over to the system's drag-to-select. Returns false if that
    /// could not be started, so the caller can fall back to the frame.
    fn start_pick(&mut self) -> bool {
        // NeoCap's own overlay needs to know how big the screen is.
        // Over the display the pointer is on, which NeoCap may not have been on last.
        if self.pane && self.proxy.is_some() && self.own_overlay && self.screen != Rect::ZERO
            && let Some(display) = displays::under_pointer()
        {
            self.screen = display.logical(self.scale);
        }
        self.overlay = self.own_overlay && self.screen != Rect::ZERO;
        self.overlay_at = None;
        self.drag = None;
        // Without an event loop there is nothing to report back to, which
        // is how tests run: they stand in for the crosshair themselves.
        if let Some(proxy) = self.proxy.clone().filter(|_| !self.overlay) {
            let name = format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"));
            match capture::pick(&self.shots_dir.join(name), move |result| {
                proxy.send(Msg::Picked(result));
            }) {
                Ok(picker) => self.picker = Some(picker),
                Err(_) => return false,
            }
        }
        // The screen is taken as it stands now, before anything is put over
        // it: that is what is shown to choose from, and what is cut from.
        if let Some(proxy) = self.proxy.clone().filter(|_| self.overlay) {
            self.stilling = true;
            let (screen, scale) = (self.screen, self.scale);
            let file = std::env::temp_dir().join(format!("neo-cap-still-{}-{}.png", std::process::id(), chrono::Local::now().format("%H%M%S%3f")));
            std::thread::spawn(move || {
                proxy.send(Msg::Still(capture::still(&file, screen, scale)));
            });
        }
        if let Some(keys) = &self.hotkeys {
            let _ = keys.register(Self::more_key());
        }
        self.intent = Intent::Screenshot;
        self.shown = false;
        self.phase = Phase::Picking;
        true
    }

    /// Lets go of the picture of the screen as it stood, and its file.
    fn drop_still(&mut self) {
        if let Some((still, _)) = self.still.take() {
            let _ = std::fs::remove_file(&still.file);
        }
    }

    /// Takes the crosshair down if it is up, and gives `S` back to
    /// whatever the user types next.
    fn end_pick(&mut self) {
        self.overlay = false;
        self.drag = None;
        self.stilling = false;
        self.drop_still();
        if let Some(picker) = self.picker.take() {
            picker.cancel();
        }
        if let Some(keys) = &self.hotkeys {
            let _ = keys.unregister(Self::more_key());
        }
    }
}

/// How dark the screen goes while an area is dragged out.
const DIM: f32 = 0.42;

/// NeoCap's own selection: the whole screen dimmed, and the area being
/// dragged out left as it is, so what will be in the picture stands out.
struct PickArea {
    drag: Option<(Point, Point)>,
    /// The display as it stood, and where it lies against the overlay's
    /// own corner: drawn there, so that each thing in it is exactly over
    /// the thing itself.
    still: Option<(neo::Image, Rect)>,
}

impl PickArea {
    /// The area dragged out so far, within `b`.
    fn chosen(&self, b: Rect) -> Option<Rect> {
        let (from, to) = self.drag?;
        let (x0, x1) = (from.x.min(to.x).max(b.x), from.x.max(to.x).min(b.right()));
        let (y0, y1) = (from.y.min(to.y).max(b.y), from.y.max(to.y).min(b.bottom()));
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

impl Widget<Msg> for PickArea {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, _cx: &mut Cx, limits: Limits) -> Size {
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        // The screen as it was when the screenshot was asked for, under everything:
        // what moves on the real one meanwhile is neither seen nor taken.
        if let Some((still, place)) = &self.still {
            cx.scene.push_clip(b);
            cx.scene.image(still, Rect::new(b.x + place.x, b.y + place.y, place.w, place.h));
            cx.scene.pop_clip();
            // The dimming goes over the picture, which is drawn above the shapes of its own layer.
            cx.scene.push_layer();
        }
        let dim = Color::BLACK.with_alpha(DIM);
        let Some(r) = self.chosen(b) else {
            cx.scene.fill(b, 0.0, dim, None);
            return;
        };
        // Four pieces around the area, which is left untouched.
        cx.scene.fill(Rect::new(b.x, b.y, b.w, r.y - b.y), 0.0, dim, None);
        cx.scene.fill(Rect::new(b.x, r.bottom(), b.w, b.bottom() - r.bottom()), 0.0, dim, None);
        cx.scene.fill(Rect::new(b.x, r.y, r.x - b.x, r.h), 0.0, dim, None);
        cx.scene.fill(Rect::new(r.right(), r.y, b.right() - r.right(), r.h), 0.0, dim, None);
        // A thin edge, just outside it so it is not in the picture.
        cx.scene.fill(Rect::new(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), 0.0, Color::TRANSPARENT, Some((1.0, Color::WHITE.with_alpha(0.9))));
    }

    fn event(&mut self, cx: &mut EventCx<Msg>, event: &Event) -> Status {
        match event {
            Event::PointerPressed { pos, button: PointerButton::Primary } => {
                cx.emit(Msg::PickDrag(*pos, *pos));
                Status::Captured
            }
            Event::PointerPressed { .. } => {
                // Any other button backs out.
                cx.emit(Msg::PickCancel);
                Status::Captured
            }
            Event::PointerMoved { pos } => {
                cx.set_cursor(CursorIcon::Crosshair);
                if let Some((from, _)) = self.drag {
                    cx.emit(Msg::PickDrag(from, *pos));
                }
                Status::Captured
            }
            Event::PointerReleased { button: PointerButton::Primary, .. } if self.drag.is_some() => {
                cx.emit(Msg::PickDrop);
                Status::Captured
            }
            _ => Status::Ignored,
        }
    }
}

impl Recorder {
    fn window_state(&self) -> WindowState {
        let recording = self.busy();
        let framing = self.framing();
        // Not until the screen has been taken as it stood: the overlay is not to be in that.
        if self.phase == Phase::Picking && self.overlay && !self.stilling {
            // Over the whole screen, and out of the picture it is about to take.
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(Size::new(self.screen.w, self.screen.h)), position: Some(Point::new(self.screen.x, self.screen.y)), hidden_from_capture: true, passive: false };
        }
        if matches!(self.phase, Phase::Flash(_)) {
            // Over the whole screen for an instant, without taking the keyboard.
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(Size::new(self.screen.w, self.screen.h)), position: Some(Point::new(self.screen.x, self.screen.y)), hidden_from_capture: true, passive: true };
        }
        if self.pane {
            return self.pane_state();
        }
        WindowState {
            // Out of the way for the instant a screenshot is taken.
            visible: !matches!(self.phase, Phase::Shooting(_)) && (recording || self.shown),
            // Only the overlays float: the area frame, which has to sit over
            // what it frames, and the recording bar. The ordinary window
            // goes behind whatever the user clicks, like any other.
            always_on_top: recording || framing,
            bare: recording || framing,
            size: Some(if recording { BAR } else if framing { FRAME } else { POPUP }),
            position: if recording { Some(self.bar_origin()) } else { self.home },
            hidden_from_capture: recording && !self.include_bar,
            passive: false,
        }
    }

    /// What closing the window does: it stays running for the shortcut
    /// when there is one.
    fn on_close(&self) -> Msg {
        if self.can_hide() { Msg::Hide } else { Msg::Quit }
    }

    /// Takes in the app's proxy, and does what was asked on the command
    /// line once there is somewhere to report to.
    fn start(&mut self, proxy: Proxy<Msg>) {
        // Tests do everything in place, with nothing to report back to.
        if self.inline {
            self.settle();
            return;
        }
        self.proxy = Some(proxy.clone());
        if self.auto_record {
            proxy.send(Msg::Record);
        }
        if self.auto_shot {
            proxy.send(Msg::Screenshot);
        }
        self.settle();
        if !self.register_hotkey {
            return;
        }
        if self.pane {
            self.hear_other_copies(proxy.clone());
            // What a run that ended by force left behind, whether or not another replay is wanted.
            std::thread::spawn(|| capture::sweep_ended(&std::env::temp_dir()));
            // Which encoder this computer has is found out now, behind the
            // window, so that the first recording does not wait to learn it.
            capture::warm();
        }
        match GlobalHotKeyManager::new() {
            Ok(manager) => {
                GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                    if e.state() == HotKeyState::Pressed {
                        proxy.send(Msg::Pressed(e.id()));
                    }
                }));
                self.hotkeys = Some(manager);
                self.register_keys();
                // Said, since otherwise the key would seem to do nothing.
                if let Some(keys) = self.key_name(Action::SaveReplay)
                    && self.taken.contains(&Action::SaveReplay)
                    && self.choices.replay.minutes > 0
                {
                    let why = format!("Another program has {keys}, so it cannot save the background recording. Choose other keys in NeoCap's settings.");
                    neo_desktop::notify::Notification::new("NeoCap's key is taken", why).send();
                }
            }
            Err(e) => self.hotkey_error = Some(e.to_string()),
        }
    }

    /// A key no widget took, once the settings files' keys have had it.
    fn on_key(&self, k: &KeyEvent) -> Option<Msg> {
        match k.key {
            Key::Escape if self.phase == Phase::Picking && self.overlay => Some(Msg::PickCancel),
            // What is on top of the pane goes first: the player, then its settings.
            Key::Escape if self.watching.is_some() => Some(Msg::Unwatch),
            Key::Escape if self.page == Page::Settings && self.pane_up() => Some(Msg::Show(Page::Main)),
            Key::Enter if self.phase == Phase::Idle && self.watching.is_none() && self.page == Page::Main => Some(if self.intent == Intent::Screenshot { Msg::Screenshot } else { Msg::Record }),
            Key::Enter if self.phase == Phase::Recording => Some(Msg::Stop),
            Key::Space if self.phase == Phase::Recording => Some(if self.session.as_ref().is_some_and(|s| s.paused()) { Msg::Resume } else { Msg::Pause }),
            Key::Escape if self.can_hide() && !self.busy() => Some(Msg::Hide),
            _ => None,
        }
    }

    /// Says that `name` happened, once the message being handled is done,
    /// answering the queries that waited for it.
    fn say(&self, name: &'static str, fields: Value) {
        self.asked.borrow_mut().retain(|(wanted, reply)| {
            if wanted.said() == name {
                reply.send(fields.clone());
            } else if name == "failed" {
                reply.fail(fields["error"].as_str().unwrap_or("it went wrong"));
            } else {
                return true;
            }
            false
        });
        self.said.borrow_mut().push((name, fields));
    }

    /// Whether what a query waits for is still under way; it is told why
    /// not otherwise.
    fn under_way(&self, wanted: Wanted) -> Result<(), &'static str> {
        match (wanted, &self.phase) {
            (Wanted::Screenshot, Phase::Shooting(_)) | (Wanted::Recording, Phase::Recording | Phase::Saving) => Ok(()),
            (Wanted::Screenshot, _) => Err("no screenshot is being taken"),
            (Wanted::Recording, _) => Err("nothing is being recorded"),
        }
    }

    fn update(&mut self, m: Msg) {
        // A command that a key or hook named and could not run is shown as
        // a failure, but is not one of the recorder's own to tell hooks of.
        let polled = matches!(m, Msg::CommandFailed(_));
        let failed = matches!(self.phase, Phase::Failed(_));
        let m = match m {
            Msg::Asked(wanted, reply) => {
                self.asked.borrow_mut().push((wanted, reply));
                wanted.msg()
            }
            m => m,
        };
        self.apply(m);
        self.settle();
        // While a recording is made or saved, restarting NeoCap would lose
        // it: an update's restart, asked here or from NeoToolbox, waits.
        neo_desktop::update::hold_restart(restart_hold(&self.phase));
        if let (Phase::Failed(e), false, false) = (&self.phase, failed, polled) {
            self.say("failed", json!({ "error": e }));
        }
        let asked = std::mem::take(&mut *self.asked.borrow_mut());
        let (waiting, done): (Vec<_>, Vec<_>) = asked.into_iter().partition(|(wanted, _)| self.under_way(*wanted).is_ok());
        for (wanted, reply) in done {
            reply.fail(self.under_way(wanted).err().unwrap_or_default());
        }
        self.asked.borrow_mut().extend(waiting);
        // Keep the tray's icon and menu in step with what just happened.
        let state = self.tray_now();
        if state != self.tray_state {
            self.tray_state = state;
            if let Some(tray) = &self.tray {
                tray.update(state);
            }
        }
    }
}

impl Recorder {
    fn apply(&mut self, m: Msg) {
        match m {
            Msg::Tray(action) => match action {
                TrayAction::Screenshot => {
                    if !self.busy() && self.phase != Phase::Saving {
                        self.open();
                        self.phase = Phase::Idle;
                        self.mode = Mode::Area;
                        self.intent = Intent::Screenshot;
                        self.apply(Msg::Refresh);
                    }
                }
                TrayAction::Show => {
                    self.open();
                    self.apply(Msg::Refresh);
                }
                TrayAction::ToggleRecording => match self.phase {
                    Phase::Recording => self.stop(),
                    Phase::Idle | Phase::Done(_) | Phase::Failed(_) => {
                        self.phase = Phase::Idle;
                        self.apply(Msg::Record);
                        // A problem, such as no window chosen, needs the window to say so.
                        if matches!(self.phase, Phase::Failed(_)) {
                            self.shown = true;
                        }
                    }
                    Phase::Starting(_) | Phase::Shooting(_) | Phase::Picking | Phase::Flash(_) | Phase::Saving => {}
                },
                // The choices have turned it over already.
                TrayAction::ToggleAutostart => self.apply(Msg::Autostart(self.choices.autostart)),
                TrayAction::SaveReplay => self.apply(Msg::SaveReplay),
                TrayAction::Quit => self.apply(Msg::Quit),
            },
            Msg::Autostart(on) => {
                self.choices.autostart = on;
                settings::save(on);
                self.apply_autostart();
            }
            Msg::Mode(mode) => {
                self.mode = mode;
                if mode == Mode::Window {
                    self.windows = capture::windows();
                }
            }
            Msg::Select(id) => self.selected = Some(id),
            Msg::Refresh => {
                self.windows = capture::windows();
                self.permitted = capture::permitted();
                self.list_devices();
            }
            Msg::ShowClicks(on) => self.choices.show_clicks = on,
            Msg::Microphone(on) => self.choices.microphone = on,
            Msg::OutputSound(on) => {
                self.choices.output_sound = on;
                if self.pane {
                    settings::keep(|f| f.set(&["record-computer-sound"], on));
                }
            }
            Msg::Devices(side, field) => {
                // Devices come and go, so the menu shows the ones there are now.
                self.list_devices();
                self.device_menu = Some((side, field));
            }
            Msg::Device(side, name) => {
                self.device_menu = None;
                settings::save_device(side, name.as_deref());
                match side {
                    Side::Input => self.choices.input = name,
                    Side::Output => self.choices.output = name,
                }
            }
            Msg::CloseDevices => self.device_menu = None,
            Msg::Gif(on) => self.choices.gif = on,
            Msg::Record => match self.target() {
                Ok(target) => {
                    self.intent = Intent::Record;
                    if !self.pane || self.mode == Mode::Area {
                        self.home = Some(Point::new(self.frame.x, self.frame.y));
                    }
                    self.subject = match &target {
                        Target::Screen => None,
                        // Windows tells a window's place in the screen's own pixels.
                        Target::Window(w) if cfg!(windows) => Some(displays::logical(w.frame, self.scale)),
                        Target::Window(w) => Some(w.frame),
                        Target::Area(r) => Some(*r),
                    };
                    self.phase = Phase::Starting(target);
                }
                Err(e) => self.phase = Phase::Failed(e),
            },
            Msg::Screenshot => match self.target() {
                Ok(target) => {
                    self.intent = Intent::Screenshot;
                    if !self.pane || self.mode == Mode::Area {
                        self.home = Some(Point::new(self.frame.x, self.frame.y));
                    }
                    self.phase = Phase::Shooting(target);
                }
                Err(e) => self.phase = Phase::Failed(e),
            },
            Msg::Shoot => {
                let Phase::Shooting(target) = &self.phase else { return };
                // The window stays hidden until the picture is taken, so the
                // phase does not change yet; this stops a second attempt.
                if std::mem::replace(&mut self.shot_in_flight, true) {
                    return;
                }
                let target = target.clone();
                #[cfg(target_os = "macos")]
                let target = if self.pane { target.on_display(self.screen) } else { target };
                let name = format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"));
                let path = self.shots_dir.join(name);
                let options = Options { scale: self.scale, ..Default::default() };
                match self.proxy.clone() {
                    Some(proxy) => {
                        std::thread::spawn(move || proxy.send(Msg::Finished(capture::screenshot(&target, options, &path))));
                    }
                    None => self.apply(Msg::Finished(capture::screenshot(&target, options, &path))),
                }
            }
            Msg::Begin => {
                let Phase::Starting(target) = self.phase.clone() else { return };
                let name = format!("Neo Recording {}.{}", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"), capture::EXTENSION);
                self.list_devices();
                let options = self.options();
                let path = self.dir.join(name);
                #[cfg(target_os = "macos")]
                let target = if self.pane { target.on_display(self.screen) } else { target };
                match Session::start(target, options, path.clone()) {
                    Ok(session) => {
                        self.say("recording-started", json!({ "mode": self.mode.name(), "path": path.display().to_string() }));
                        self.session = Some(session);
                        self.lap = Lap { recorded: 0.0, since: Some(frp::now()) };
                        self.phase = Phase::Recording;
                    }
                    Err(e) => {
                        self.phase = Phase::Failed(e);
                        self.shown = true;
                    }
                }
            }
            Msg::Pause => {
                if let Some(s) = &mut self.session {
                    s.pause();
                    self.lap = self.lap.paused(frp::now());
                }
            }
            Msg::Resume => {
                let was_paused = self.session.as_ref().is_some_and(|s| s.paused());
                match self.session.as_mut().map(|s| s.resume()) {
                    Some(Err(e)) => {
                        // Keep what was recorded so far.
                        self.status_after_stop = Some(e);
                        self.stop();
                    }
                    Some(Ok(())) if was_paused => self.lap = self.lap.resumed(frp::now()),
                    _ => {}
                }
            }
            Msg::Stop => self.stop(),
            Msg::RecordingCheck => {
                // What is saved, or why it ended, is said as for any other.
                if self.phase == Phase::Recording && self.session.as_ref().is_some_and(|s| s.ended()) {
                    self.stop();
                }
            }
            Msg::Finished(result) => {
                self.shot_in_flight = false;
                // A screenshot, which has no length, also goes on the clipboard.
                self.copied = match &result {
                    Ok(saved) if saved.length.is_zero() && self.copy_shots => Some(self.copy_picture(&saved.path)),
                    _ => None,
                };
                if let Ok(saved) = &result {
                    let path = saved.path.display().to_string();
                    if saved.length.is_zero() {
                        self.say("screenshot-saved", json!({ "path": path, "bytes": saved.bytes, "copied": matches!(self.copied, Some(Ok(()))) }));
                    } else {
                        self.say("recording-saved", json!({ "path": path, "seconds": saved.length.as_secs_f64(), "bytes": saved.bytes }));
                    }
                }
                self.phase = match result {
                    // A screenshot flashes, then says where it went.
                    Ok(saved) if saved.length.is_zero() => {
                        if self.flashes() {
                            // The fade is timed from the first frame, below.
                            self.flash_from = None;
                            (self.flash_asked, self.flash_up) = (Some(frp::now()), false);
                            self.shown = false;
                            self.phase = Phase::Flash(saved);
                        } else {
                            self.announce(saved);
                        }
                        return;
                    }
                    Ok(saved) => Phase::Done(saved),
                    Err(e) => Phase::Failed(e),
                };
                if let (Phase::Done(_), Some(e)) = (&self.phase, self.status_after_stop.take()) {
                    self.phase = Phase::Failed(format!("Recording could not resume, so it stopped early: {e}"));
                }
                // A recording that went well is announced the same way a
                // screenshot is, where NeoShell is there to show it; one
                // that did not is shown here.
                match self.phase.clone() {
                    Phase::Done(saved) => {
                        self.shown |= !self.pane;
                        self.announce(saved);
                    }
                    _ => self.shown = true,
                }
            }
            Msg::Hotkey => match self.phase {
                Phase::Recording => self.stop(),
                Phase::Starting(_) => {
                    self.phase = Phase::Idle;
                    self.open();
                }
                Phase::Saving if !self.pane => {}
                _ if self.shown && !self.slide.leaving() => self.put_away(),
                // The pane can be had while a recording is still being saved.
                Phase::Saving => self.open(),
                _ => {
                    // The shortcut comes up ready to record the whole
                    // screen, the usual thing to want from a video. A
                    // window or an area is one click away.
                    self.open();
                    self.phase = Phase::Idle;
                    self.mode = Mode::Screen;
                    self.intent = Intent::Record;
                    self.apply(Msg::Refresh);
                }
            },
            // Pressed again while dragging: the same as `S`.
            Msg::ScreenshotHotkey if self.phase == Phase::Picking => self.apply(Msg::PickMore),
            // The shortcut goes straight to the mouse: drag out an area and
            // let go. Where the system has no drag-to-select of its own, or
            // its tool is missing, the frame below stands in.
            Msg::ScreenshotHotkey if capture::can_pick() && matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_)) && self.start_pick() => {}
            Msg::PickMore => {
                if self.phase == Phase::Picking {
                    // The crosshair goes, and the picture it never took is not waited for.
                    self.end_pick();
                    self.phase = Phase::Idle;
                    self.mode = Mode::Screen;
                    self.intent = Intent::Screenshot;
                    self.shown = true;
                    self.apply(Msg::Refresh);
                }
            }
            Msg::PickDrag(from, to) => {
                if self.phase == Phase::Picking && self.overlay {
                    self.drag = Some((from, to));
                }
            }
            Msg::PickDrop => {
                if self.phase == Phase::Picking && self.overlay {
                    // The drag is measured within the overlay, so the area on
                    // the screen is counted from where the overlay really is.
                    let origin = self.overlay_at.unwrap_or(Point::new(self.screen.x, self.screen.y));
                    let area = self.drag.map(|(a, b)| Rect::new(a.x.min(b.x) + origin.x, a.y.min(b.y) + origin.y, (a.x - b.x).abs(), (a.y - b.y).abs()));
                    // Cut from the screen as it stood, if it was taken: nothing is taken again.
                    if let (Some((still, _)), Some((a, b)), true) = (self.still.take(), self.drag, self.screen.w > 0.0) {
                        self.end_pick();
                        if (a.x - b.x).abs() < 4.0 || (a.y - b.y).abs() < 4.0 {
                            let _ = std::fs::remove_file(&still.file);
                            self.phase = Phase::Idle;
                            return;
                        }
                        // From the overlay's own measure to the display's, which the still
                        // is of from its very corner, and then to the still's pixels.
                        let by = self.scale.max(1.0);
                        // (Which is not always where the desktop begins: see `Still::corner`.)
                        let origin = Point::new(origin.x - still.corner.0, origin.y - still.corner.1);
                        let part = (((a.x.min(b.x) + origin.x).max(0.0) * by).round() as u32, ((a.y.min(b.y) + origin.y).max(0.0) * by).round() as u32, ((a.x - b.x).abs() * by).round() as u32, ((a.y - b.y).abs() * by).round() as u32);
                        let path = self.shots_dir.join(format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S")));
                        self.phase = Phase::Saving;
                        let cut = move || {
                            let saved = capture::save_part(&still, part, &path);
                            let _ = std::fs::remove_file(&still.file);
                            saved
                        };
                        match self.proxy.clone() {
                            Some(proxy) => drop(std::thread::spawn(move || proxy.send(Msg::Finished(cut())))),
                            None => self.apply(Msg::Finished(cut())),
                        }
                        return;
                    }
                    self.end_pick();
                    match area {
                        // The overlay goes, and then the picture is taken.
                        Some(area) if area.w >= 4.0 && area.h >= 4.0 => self.phase = Phase::Shooting(Target::Area(area)),
                        // A click without a drag picks nothing.
                        _ => self.phase = Phase::Idle,
                    }
                }
            }
            Msg::Still(result) => {
                self.stilling = false;
                match result {
                    // Still choosing: shown in the screen's place from now on.
                    Ok(still) if self.phase == Phase::Picking && self.overlay => {
                        let image = neo::Image::frame(still.width, still.height, still.rgba.clone());
                        self.drop_still();
                        self.still = Some((still, image));
                    }
                    // Too late to be of use: the choosing is over.
                    Ok(still) => drop(std::fs::remove_file(&still.file)),
                    // It could not be taken: the area is chosen over the screen as it moves, as before.
                    Err(_) => {}
                }
            }
            Msg::PickCancel => {
                if self.phase == Phase::Picking {
                    self.end_pick();
                    self.phase = Phase::Idle;
                }
            }
            Msg::Picked(result) => {
                // Word from a crosshair that was since taken down is stale.
                if self.phase == Phase::Picking {
                    self.end_pick();
                    match result {
                        Some(result) => self.apply(Msg::Finished(result)),
                        // Backed out with Escape: nothing happened.
                        None => self.phase = Phase::Idle,
                    }
                }
            }
            Msg::ScreenshotHotkey => {
                // Not while something is being recorded or saved.
                if matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_)) {
                    let showing_it = self.shown && self.intent == Intent::Screenshot && self.phase == Phase::Idle;
                    self.shown = !showing_it;
                    if self.shown {
                        self.phase = Phase::Idle;
                        self.mode = Mode::Area;
                        self.intent = Intent::Screenshot;
                        self.apply(Msg::Refresh);
                    }
                }
            }
            Msg::FlashFrame(now) if matches!(self.phase, Phase::Flash(_)) => {
                match self.flash_from {
                    // The window is up and drawing: the fade starts now, so
                    // the time it took to appear is not taken out of it.
                    // (Held a moment first where that frame is slow to be seen.)
                    None => {
                        let waited = self.flash_asked.map_or(Time::MAX, |since| now - since);
                        if self.proxy.is_none() || FLASH_HOLD == 0.0 || waited >= if self.flash_up { FLASH_HOLD } else { FLASH_WAIT } {
                            self.flash_from = Some(now);
                        }
                    }
                    Some(from) if now - from >= FLASH.as_secs_f64() => {
                        if let Phase::Flash(saved) = std::mem::replace(&mut self.phase, Phase::Idle) {
                            self.flash_from = None;
                            self.announce(saved);
                        }
                    }
                    Some(_) => {}
                }
            }
            Msg::Hide => self.put_away(),
            Msg::RestartForUpdate => {
                neo_desktop::update::restart_when_free();
            }
            Msg::Quit => {
                self.end_pick();
                // Finish the file rather than leave a broken one behind.
                if let Some(session) = self.session.take() {
                    let _ = session.finish(self.choices.gif);
                }
                // And one already being finished is waited for.
                if let Some(saving) = self.saving.take() {
                    let _ = saving.join();
                }
                self.end_replay();
                self.quit = true;
            }
            Msg::Geometry(g) => {
                // The first report means the event loop is up, so the tray can go in.
                if self.tray.is_none() && self.register_hotkey && self.screen == Rect::ZERO {
                    self.add_tray();
                }
                self.screen = g.screen;
                self.scale = g.scale;
                // The flash's window has been put over the screen: its hold is counted from now.
                if matches!(self.phase, Phase::Flash(_)) && !self.flash_up && g.frame.w >= g.screen.w - 2.0 && g.frame.h >= g.screen.h - 2.0 {
                    (self.flash_up, self.flash_asked) = (true, Some(frp::now()));
                }
                // The recording bar's own frame is not the area to record.
                // Where the selection overlay has been put, which is not
                // always where it was asked to go.
                if self.overlay && self.phase == Phase::Picking {
                    self.overlay_at = Some(Point::new(g.frame.x, g.frame.y));
                }
                // Nor are the overlays that cover the whole screen, or the pane's window.
                if !self.busy() && !self.overlay && !matches!(self.phase, Phase::Flash(_)) && (!self.pane || self.framing()) {
                    self.frame = g.frame;
                }
            }
            Msg::Open => {
                if let Phase::Done(saved) = &self.phase {
                    // Screenshots open in Photos and recordings in Videos, when installed.
                    let _ = neo_desktop::fs::open_file(&saved.path);
                }
            }
            Msg::Reveal => {
                if let Phase::Done(saved) = &self.phase {
                    let _ = neo_desktop::fs::reveal(&saved.path);
                }
            }
            Msg::Reset => self.phase = Phase::Idle,
            Msg::AskPermission => {
                capture::request_permission();
                self.permitted = capture::permitted();
            }
            // A key or hook that named a command that could not run says
            // why, where nothing else is being said.
            Msg::CommandFailed(e) => {
                if matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_)) {
                    self.phase = Phase::Failed(e);
                }
            }
            // The settings file changed: the choices have taken it in, and
            // startup follows the setting, as it does when NeoCap starts.
            Msg::FromFile(_) => {
                if self.tray_state.autostart != self.choices.autostart && settings::installed() {
                    self.apply_autostart();
                }
                self.check_replay();
            }
            _ => self.apply_to_pane(m),
        }
    }

    fn window_view(&self, shown: &Shown) -> Element<Msg> {
        if self.busy() {
            return self.recording_bar(shown.elapsed);
        }
        // Before the frame below: the flash's window is bare too, and must
        // not be mistaken for the area frame.
        if matches!(self.phase, Phase::Flash(_)) {
            return self.flash(shown.now);
        }
        if self.phase == Phase::Picking && self.overlay {
            // The still is of the whole display, menu bar and all; the overlay is
            // only the part of it below the menu bar, so the still is drawn from
            // where the display begins, not from where the overlay does.
            let origin = self.overlay_at.unwrap_or(Point::new(self.screen.x, self.screen.y));
            let scale = self.scale.max(1.0);
            let still = self.still.as_ref().map(|(still, image)| (image.clone(), Rect::new(still.corner.0 - origin.x, still.corner.1 - origin.y, still.width as f32 / scale, still.height as f32 / scale)));
            return Element::new(PickArea { drag: self.drag, still });
        }
        if self.framing() {
            return self.frame_view();
        }
        if self.pane {
            return self.pane_view(shown.out);
        }
        let body: Element<Msg> = match &self.phase {
            Phase::Idle => self.chooser(&shown.env),
            // Shown as the recording bar instead; see `recording_bar`.
            Phase::Starting(_) | Phase::Recording | Phase::Shooting(_) | Phase::Picking => Space::fill_y().into(),
            Phase::Flash(_) => self.flash(shown.now),
            Phase::Saving => status(icons::VIDEO, Tone::Accent, "Saving…".into(), if self.choices.gif { "Making the GIF. Long recordings take a while.".into() } else { String::new() }, row()),
            Phase::Done(saved) => {
                let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = saved.path.parent().map(|d| d.display().to_string()).unwrap_or_default();
                // A screenshot has no length.
                let picture = saved.length.is_zero();
                let clipboard = match &self.copied {
                    Some(Ok(())) => " · copied to the clipboard".to_string(),
                    Some(Err(e)) => format!(" · not copied to the clipboard: {e}"),
                    None => String::new(),
                };
                let detail = if picture { format!("{} · saved in {dir}{clipboard}", human_size(saved.bytes)) } else { format!("{} · {} · saved in {dir}", clock(saved.length), human_size(saved.bytes)) };
                status(
                    icons::CIRCLE_CHECK,
                    Tone::Good,
                    name,
                    detail,
                    row().spacing(10.0).push(button(if picture { "Open" } else { "Play" }).on_press(Msg::Open)).push(button("Show in folder").on_press(Msg::Reveal)).push(Button::new(text("Done").role(TextRole::Strong)).kind(ButtonKind::Accent).on_press(Msg::Reset)),
                )
            }
            Phase::Failed(e) => status(icons::TRIANGLE_ALERT, Tone::Warn, "That didn't work".into(), e.clone(), row().push(button("Back").on_press(Msg::Reset))),
        };
        let page = column().width(Length::Fill).height(Length::Fill).padding([0.0, 16.0, 16.0, 16.0]).push(body);
        match (&self.phase, self.device_menu()) {
            (Phase::Idle, Some(menu)) => stack().width(Length::Fill).height(Length::Fill).push(page).push(menu).into(),
            _ => page.into(),
        }
    }
}

/// A centred message with an icon and actions, for every state but choosing.
fn status(glyph: neo::theme::Icon, tone: Tone, title: String, detail: String, actions: Row<Msg>) -> Element<Msg> {
    let mut col = column().spacing(10.0).align(Align::Center).push(icon(glyph).size(40.0).tone(tone)).push(text(title).role(TextRole::Title).align(Align::Center));
    if !detail.is_empty() {
        col = col.push(container(text(detail).role(TextRole::Caption).tone(Tone::Muted).align(Align::Center)).max_width(380.0));
    }
    container(col.push(Space::new(0.0, 6.0)).push(actions)).width(Length::Fill).height(Length::Fill).center().into()
}

fn mode_switch(mode: Mode) -> Element<Msg> {
    segmented(["Full screen", "Window", "Area"], MODES.iter().position(|m| *m == mode), |i| Msg::Mode(MODES[i])).into()
}

impl Recorder {
    fn shortcut_hint(&self) -> String {
        match &self.hotkey_error {
            None if self.taken.contains(&Action::Open) => format!("The {SHORTCUT} shortcut is unavailable: another program has it."),
            None if self.hotkeys.is_some() && capture::can_pick() => format!("{SHORTCUT} records the screen. {SHOT_SHORTCUT} takes a screenshot: drag out an area, or press S for this window."),
            None if self.hotkeys.is_some() => format!("{SHORTCUT} records the screen; {SHOT_SHORTCUT} takes a screenshot."),
            Some(e) => format!("The {SHORTCUT} shortcut is unavailable: {e}"),
            None => String::new(),
        }
    }

    fn chooser(&self, env: &Env) -> Element<Msg> {
        let detail: Element<Msg> = match self.mode {
            Mode::Window => self.window_list(),
            _ => {
                let col = column()
                    .spacing(10.0)
                    .align(Align::Center)
                    .push(icon(icons::MONITOR).size(40.0).tone(Tone::Accent))
                    .push(text("Everything on your main display").role(TextRole::Strong))
                    .push(text("A small bar with Pause and Stop stays on screen while recording.").role(TextRole::Caption).tone(Tone::Muted).align(Align::Center));
                container(col).width(Length::Fill).height(Length::Fill).center().into()
            }
        };
        let mut col = column().spacing(14.0).width(Length::Fill).height(Length::Fill);
        if !self.permitted {
            col = col.push(
                container(row().spacing(10.0).align(Align::Center).width(Length::Fill).push(container(notice(Tone::Warn, "This app is not allowed to record the screen yet.")).width(Length::Fill)).push(button("Allow…").on_press(Msg::AskPermission)))
                    .surface(Surface::Well)
                    .padding([14.0, 10.0])
                    .width(Length::Fill),
            );
        }
        col = col.push(container(mode_switch(self.mode)).width(Length::Fill).align_x(Align::Center)).push(container(detail).surface(Surface::Well).width(Length::Fill).height(Length::Fill));
        let option = |title: &str, note: String, on: bool, f: fn(bool) -> Msg| -> Element<Msg> {
            let mut label = column().spacing(1.0).width(Length::Fill).push(text(title));
            if !note.is_empty() {
                label = label.push(text(note).role(TextRole::Caption).tone(Tone::Muted));
            }
            row().spacing(12.0).align(Align::Center).width(Length::Fill).push(label).push(toggle(on, f)).into()
        };
        // A sound option with the device it records beside its switch.
        let sound = |title: &str, note: String, on: bool, f: fn(bool) -> Msg, side: Side| -> Element<Msg> {
            let mut label = column().spacing(1.0).width(Length::Fill).push(text(title));
            if !note.is_empty() {
                label = label.push(text(note).role(TextRole::Caption).tone(Tone::Muted));
            }
            row().spacing(12.0).align(Align::Center).width(Length::Fill).push(label).push(self.device_field(side)).push(toggle(on, f)).into()
        };
        let mut options = column().spacing(10.0).width(Length::Fill);
        if capture::MICROPHONE && audio::chosen_here(Side::Input) {
            let note = if self.choices.gif { "GIFs have no sound." } else { "Sound from the input chosen." };
            options = options.push(sound("Record microphone", note.into(), self.choices.microphone && !self.choices.gif, Msg::Microphone, Side::Input));
        } else if capture::MICROPHONE {
            let note = if self.choices.gif { "GIFs have no sound." } else { "Sound from the default input." };
            options = options.push(option("Record microphone", note.into(), self.choices.microphone && !self.choices.gif, Msg::Microphone));
        }
        if !audio::CHOOSE_OUTPUT {
            let (on, turned, refused) = self.sound_offered(self.choices.output_sound && !self.choices.gif, Msg::OutputSound);
            // macOS hands over everything it plays, whichever device plays it.
            let note = refused.unwrap_or(if self.choices.gif { "GIFs have no sound." } else { "Everything the computer plays, on any output." });
            let label = column().spacing(1.0).width(Length::Fill).push(text("Record computer sound")).push(text(note).role(TextRole::Caption).tone(Tone::Muted));
            options = options.push(row().spacing(12.0).align(Align::Center).width(Length::Fill).push(label).push(pane::toggle_of(on, turned)));
        } else {
            let note = if self.choices.gif {
                "GIFs have no sound."
            } else if self.choices.microphone && self.choices.output_sound && std::env::var_os("WAYLAND_DISPLAY").is_some() {
                // wf-recorder records one source at a time.
                "With the microphone on, only the microphone is recorded here."
            } else {
                "What plays on the output chosen."
            };
            options = options.push(sound("Record computer sound", note.into(), self.choices.output_sound && !self.choices.gif, Msg::OutputSound, Side::Output));
        }
        options = options.push(option("Launch at startup", format!("Starts in the tray, so {SHORTCUT} is always ready."), self.choices.autostart, Msg::Autostart));
        options = options.push(option("Save as GIF", format!("{} frames a second, up to {} pixels wide.", media::GIF_FPS, media::GIF_MAX_WIDTH), self.choices.gif, Msg::Gif));
        // The Recorder has no menu bar to put a Settings entry in, so its
        // glass switch lives with its other options.
        let glass_note = if env.glass_enabled { "Translucent, like other Neo windows." } else { "Glass windows are off in Settings." };
        options = options.push(option("Glass window", glass_note.into(), env.glass, Msg::Glass));
        if cfg!(target_os = "macos") {
            options = options.push(option("Show mouse clicks", self.clicks_note().into(), self.choices.show_clicks, Msg::ShowClicks));
        }
        col = col.push(options);
        let ready = self.mode != Mode::Window || self.selected.is_some_and(|id| self.windows.iter().any(|w| w.id == id));
        col.push(
            row()
                .spacing(12.0)
                .align(Align::Center)
                .width(Length::Fill)
                .push(text(self.shortcut_hint()).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
                .push(self.secondary_button(ready))
                .push(self.primary_button(ready)),
        )
        .into()
    }

    /// What a device field says: the device chosen, the default, or a
    /// device chosen before that is not there now.
    fn device_label(&self, side: Side) -> String {
        let (chosen, devices) = match side {
            Side::Input => (&self.choices.input, &self.inputs),
            Side::Output => (&self.choices.output, &self.outputs),
        };
        match chosen {
            None => "System default".into(),
            Some(name) => devices.iter().find(|d| &d.name == name).map_or_else(|| format!("{name} (not connected)"), |d| d.description.clone()),
        }
    }

    /// A field showing a side's device, which opens the menu of devices.
    fn device_field(&self, side: Side) -> Element<Msg> {
        let face = row().spacing(6.0).align(Align::Center).width(Length::Fill).push(text(self.device_label(side)).no_wrap().width(Length::Fill)).push(icon(icons::CHEVRON_DOWN).size(15.0).tone(Tone::Muted));
        let open = self.device_menu.is_some_and(|(s, _)| s == side);
        let field = container(face).surface(if open { Surface::Pressed } else { Surface::Raised }).radius(8.0).padding([7.0, 10.0]).width(Length::Fixed(180.0));
        mouse_area(field).on_press_in(move |r| Msg::Devices(side, r)).into()
    }

    /// The open device menu: the default first, then each device, with a
    /// tick beside the one in use.
    fn device_menu(&self) -> Option<Element<Msg>> {
        let (side, field) = self.device_menu?;
        let (chosen, devices) = match side {
            Side::Input => (&self.choices.input, &self.inputs),
            Side::Output => (&self.choices.output, &self.outputs),
        };
        let item = |label: String, name: Option<String>| {
            let ticked = *chosen == name;
            let item = MenuItem::new(label, Msg::Device(side, name));
            if ticked { item.icon(icons::CHECK) } else { item }
        };
        let mut items = vec![item("System default".into(), None)];
        if !devices.is_empty() {
            items.push(MenuItem::separator());
        }
        for d in devices {
            items.push(item(d.description.clone(), Some(d.name.clone())));
        }
        if let Some(name) = chosen.as_ref().filter(|n| !devices.iter().any(|d| &d.name == *n)) {
            items.push(MenuItem::disabled(format!("{name} (not connected)")).icon(icons::CHECK));
        }
        if devices.is_empty() {
            items.push(MenuItem::disabled(audio::NONE_FOUND));
        }
        Some(popup_menu(Point::new(field.x, field.bottom() + 4.0), items, Msg::CloseDevices).into())
    }

    /// Lists the devices there are now.
    fn list_devices(&mut self) {
        self.inputs = audio::devices(Side::Input);
        self.outputs = audio::devices(Side::Output);
    }

    fn window_list(&self) -> Element<Msg> {
        if self.windows.is_empty() {
            let why = if cfg!(all(unix, not(target_os = "macos"))) { "Listing windows needs an X11 session with wmctrl installed. Use Area to frame a window instead." } else { "No windows are open." };
            let col = column().spacing(10.0).align(Align::Center).push(icon(icons::APP_WINDOW).size(36.0).tone(Tone::Faint)).push(container(text(why).tone(Tone::Muted).align(Align::Center)).max_width(320.0)).push(button("Look again").on_press(Msg::Refresh));
            return container(col).width(Length::Fill).height(Length::Fill).center().into();
        }
        let mut list = column().spacing(1.0).width(Length::Fill).padding(6.0);
        for w in &self.windows {
            let (name, sub) = match (w.app.is_empty(), w.title.is_empty()) {
                (false, false) => (w.app.clone(), w.title.clone()),
                (false, true) => (w.app.clone(), String::new()),
                _ => (w.title.clone(), String::new()),
            };
            let mut label = column().spacing(1.0).width(Length::Fill).push(text(name).role(TextRole::Strong).no_wrap());
            if !sub.is_empty() {
                label = label.push(text(sub).role(TextRole::Caption).tone(Tone::Muted).no_wrap());
            }
            let content = row()
                .spacing(10.0)
                .align(Align::Center)
                .width(Length::Fill)
                .push(match self.window_icons.borrow_mut().entry(w.pid).or_insert_with(|| capture::program_of(w.pid).and_then(|program| neo_desktop::icons::of_file(&program, 40))) {
                    Some(image) => Element::from(picture(image).width(20.0).height(20.0)),
                    None => icon(icons::APP_WINDOW).size(17.0).tone(Tone::Muted).into(),
                })
                .push(label)
                .push(text(format!("{} × {}", w.frame.w.round(), w.frame.h.round())).mono().role(TextRole::Caption).tone(Tone::Faint));
            list = list.push(Button::new(content).kind(ButtonKind::Ghost).selected(self.selected == Some(w.id)).padding([10.0, 7.0]).width(Length::Fill).align_x(Align::Start).on_press(Msg::Select(w.id)));
        }
        scrollable(list).height(Length::Fill).into()
    }

    /// Area mode: the whole window is the frame, with its controls floating
    /// inside. The window hides while recording, so they are never captured.
    fn frame_view(&self) -> Element<Msg> {
        let a = self.area();
        let ready = a.w >= 32.0 && a.h >= 32.0;
        let close = icon_button(icons::X, 34.0).kind(ButtonKind::Ghost).on_press(if self.can_hide() { Msg::Hide } else { Msg::Quit });
        let controls = if self.frame.w >= NARROW {
            let mut r = row().spacing(8.0).align(Align::Center).push(mode_switch(self.mode));
            if capture::MICROPHONE {
                let on = self.choices.microphone && !self.choices.gif;
                r = r.push(icon_button(if on { icons::MIC } else { icons::MIC_OFF }, 34.0).kind(ButtonKind::Ghost).selected(on).on_press_maybe((!self.choices.gif).then_some(Msg::Microphone(!self.choices.microphone))));
            }
            r.push(Button::new(text("GIF").role(TextRole::Strong)).kind(ButtonKind::Ghost).selected(self.choices.gif).padding([10.0, 7.0]).on_press(Msg::Gif(!self.choices.gif))).push(self.secondary_button(ready)).push(self.primary_button(ready)).push(close)
        } else {
            // Too narrow for the mode switch: a way back, record, and close.
            row()
                .spacing(6.0)
                .align(Align::Center)
                .push(icon_button(icons::ARROW_LEFT, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Mode(Mode::Screen)))
                .push(self.secondary_button(ready))
                .push(icon_button(if self.intent == Intent::Screenshot { icons::CAMERA } else { icons::VIDEO }, 34.0).kind(ButtonKind::Accent).on_press_maybe(ready.then_some(if self.intent == Intent::Screenshot { Msg::Screenshot } else { Msg::Record })))
                .push(close)
        };
        let bar = container(container(controls).surface(Surface::Card).padding([10.0, 8.0])).padding([0.0, 0.0, 14.0, 0.0]);
        stack().width(Length::Fill).height(Length::Fill).align_x(Align::Center).align_y(Align::End).push(Element::new(Viewfinder { label: format!("{} × {}", a.w.round(), a.h.round()), layout: None })).push(bar).into()
    }
}

impl Recorder {
    /// The bar shown while recording: time, Pause or Resume, and Stop.
    fn recording_bar(&self, elapsed: Duration) -> Element<Msg> {
        let paused = self.session.as_ref().is_some_and(|s| s.paused());
        let starting = self.session.is_none();
        let (dot, label) = if starting { (Tone::Muted, "Starting…".to_string()) } else if paused { (Tone::Warn, format!("Paused {}", clock(elapsed))) } else { (Tone::Bad, clock(elapsed)) };
        let pause = if paused { icon_button(icons::PLAY, 36.0).on_press_maybe((!starting).then_some(Msg::Resume)) } else { icon_button(icons::PAUSE, 36.0).on_press_maybe((!starting).then_some(Msg::Pause)) };
        let controls = row()
            .spacing(10.0)
            .align(Align::Center)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([16.0, 0.0])
            .push(icon(icons::CIRCLE).size(12.0).tone(dot))
            .push(text(label).mono().role(TextRole::Strong).no_wrap().width(Length::Fill))
            .push(pause)
            .push(Button::new(row().spacing(6.0).align(Align::Center).push(icon(icons::SQUARE).size(13.0)).push(text("Stop").role(TextRole::Strong))).kind(ButtonKind::Accent).padding([14.0, 8.0]).on_press_maybe((!starting).then_some(Msg::Stop)));
        stack().width(Length::Fill).height(Length::Fill).push(Element::new(Grip)).push(controls).into()
    }
}

/// The recording bar's background, which also drags the window.
struct Grip;

impl<M> Widget<M> for Grip {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, _cx: &mut Cx, limits: Limits) -> Size {
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        let p = cx.theme().palette();
        // Opaque, whatever the glass setting: it sits over anything.
        cx.scene.fill(b.inset(1.0), (b.h * 0.5).min(18.0), p.surface, Some((1.0, p.line)));
    }

    fn event(&mut self, cx: &mut EventCx<M>, event: &Event) -> Status {
        match event {
            Event::PointerPressed { pos, button: PointerButton::Primary } if cx.bounds().contains(*pos) => {
                cx.window_request(WindowRequest::Drag);
                Status::Captured
            }
            _ => Status::Ignored,
        }
    }
}

impl Recorder {
    /// The main button: Record or Screenshot, whichever the user last reached for.
    fn primary_button(&self, enabled: bool) -> Element<Msg> {
        let (glyph, label, msg) = match self.intent {
            Intent::Record => (icons::VIDEO, "Record", Msg::Record),
            Intent::Screenshot => (icons::CAMERA, "Screenshot", Msg::Screenshot),
        };
        Button::new(row().spacing(8.0).align(Align::Center).push(icon(glyph).size(16.0)).push(text(label).role(TextRole::Strong))).kind(ButtonKind::Accent).on_press_maybe(enabled.then_some(msg)).into()
    }

    /// The other action, as a small button beside the main one.
    fn secondary_button(&self, enabled: bool) -> Element<Msg> {
        let (glyph, msg) = match self.intent {
            Intent::Record => (icons::CAMERA, Msg::Screenshot),
            Intent::Screenshot => (icons::VIDEO, Msg::Record),
        };
        icon_button(glyph, 34.0).on_press_maybe(enabled.then_some(msg)).into()
    }
}

/// The frame around what will be recorded: an outline with drag handles.
/// Dragging a handle or an edge resizes the window; dragging inside moves it.
struct Viewfinder {
    label: String,
    layout: Option<TextLayout>,
}

impl Viewfinder {
    /// The eight handles: corners and the middle of each side.
    fn handles(b: Rect) -> [(ResizeEdge, Point); 8] {
        let (l, r, t, m) = (b.x, b.right(), b.y, b.bottom());
        let c = b.center();
        [
            (ResizeEdge::NorthWest, Point::new(l, t)),
            (ResizeEdge::North, Point::new(c.x, t)),
            (ResizeEdge::NorthEast, Point::new(r, t)),
            (ResizeEdge::East, Point::new(r, c.y)),
            (ResizeEdge::SouthEast, Point::new(r, m)),
            (ResizeEdge::South, Point::new(c.x, m)),
            (ResizeEdge::SouthWest, Point::new(l, m)),
            (ResizeEdge::West, Point::new(l, c.y)),
        ]
    }

    /// The edge or corner a pointer position would resize, if it is on the outline.
    fn edge_at(b: Rect, p: Point) -> Option<ResizeEdge> {
        // Corners reach further than sides, so they are easy to catch.
        if let Some((edge, _)) = Self::handles(b).iter().step_by(2).find(|(_, h)| (p.x - h.x).abs() <= GRAB && (p.y - h.y).abs() <= GRAB) {
            return Some(*edge);
        }
        let near = GRAB * 0.5;
        if p.y - b.y <= near {
            Some(ResizeEdge::North)
        } else if b.bottom() - p.y <= near {
            Some(ResizeEdge::South)
        } else if p.x - b.x <= near {
            Some(ResizeEdge::West)
        } else if b.right() - p.x <= near {
            Some(ResizeEdge::East)
        } else {
            None
        }
    }
}

impl<M> Widget<M> for Viewfinder {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn layout(&mut self, cx: &mut Cx, limits: Limits) -> Size {
        self.layout = Some(cx.text().layout(&self.label, &TextStyle { size: 13.0, weight: 700, family: neo::FontFamily::Mono, ..Default::default() }, None));
        limits.max
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        let p = cx.theme().palette();
        // A faint wash shows the frame is there without hiding what is under
        // it. A thin dark line inside the accent outline keeps the outline
        // visible over backgrounds of the same colour.
        cx.scene.fill(b, 0.0, p.accent.with_alpha(0.06), Some((BORDER, p.accent)));
        cx.scene.fill(b.inset(BORDER), 0.0, Color::TRANSPARENT, Some((1.0, Color::BLACK.with_alpha(0.35))));
        for (_, at) in Self::handles(b) {
            // Keep handles inside the window, where they can be drawn.
            let x = (at.x - HANDLE * 0.5).clamp(b.x, b.right() - HANDLE);
            let y = (at.y - HANDLE * 0.5).clamp(b.y, b.bottom() - HANDLE);
            cx.scene.fill(Rect::new(x, y, HANDLE, HANDLE), 2.0, Color::WHITE, Some((2.0, p.accent)));
        }
        if let Some(l) = &self.layout {
            let s = l.size();
            let pill = Rect::new((b.x + BORDER + 10.0).round(), (b.y + BORDER + 10.0).round(), s.w + 20.0, s.h + 10.0);
            if pill.right() < b.right() - 16.0 && pill.bottom() < b.bottom() - 16.0 {
                cx.scene.fill(pill, pill.h * 0.5, p.surface, Some((1.0, p.line)));
                cx.scene.text(l, Point::new(pill.x + 10.0, pill.y + 5.0), p.text);
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx<M>, event: &Event) -> Status {
        let b = cx.bounds();
        match event {
            Event::PointerMoved { pos } if b.contains(*pos) => {
                cx.set_cursor(Self::edge_at(b, *pos).map_or(CursorIcon::Grab, CursorIcon::Resize));
                Status::Ignored
            }
            Event::PointerPressed { pos, button: PointerButton::Primary } if b.contains(*pos) => {
                cx.window_request(Self::edge_at(b, *pos).map_or(WindowRequest::Drag, WindowRequest::Resize));
                Status::Captured
            }
            _ => Status::Ignored,
        }
    }
}

/// How a window is asked for on the command line.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice<'a> {
    /// The system's own number for it, as `--list-windows` prints.
    Id(u64),
    /// The process it belongs to.
    Pid(u32),
    /// Its app's name, exactly, whatever the case.
    App(&'a str),
    /// Some of its app's name or of its title.
    Named(&'a str),
}

/// The window asked for, or why there is none. A process or an app with
/// several windows gives its largest, which is its main one. Something
/// only named gives the app that is called exactly that before one whose
/// name or title merely has it in it: `mira` is the app mira, not an
/// editor with a file of mira's open.
fn choose<'w>(windows: &'w [WindowInfo], choice: Choice) -> Result<&'w WindowInfo, String> {
    let largest = |of: &dyn Fn(&&WindowInfo) -> bool| windows.iter().filter(of).max_by(|a, b| (a.frame.w * a.frame.h).total_cmp(&(b.frame.w * b.frame.h)));
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let has = |a: &str, b: &str| a.to_lowercase().contains(&b.to_lowercase());
    match choice {
        Choice::Id(id) => windows.iter().find(|w| w.id == id).ok_or_else(|| format!("no window has the number {id}; --list-windows says which there are")),
        Choice::Pid(pid) => largest(&|w| w.pid == pid).ok_or_else(|| format!("process {pid} has no window on the screen")),
        Choice::App(name) => largest(&|w| is(&w.app, name)).ok_or_else(|| format!("no app called {name} has a window on the screen")),
        Choice::Named(text) => largest(&|w| is(&w.app, text)).or_else(|| largest(&|w| is(&w.title, text))).or_else(|| windows.iter().find(|w| has(&w.app, text))).or_else(|| windows.iter().find(|w| has(&w.title, text))).ok_or_else(|| format!("no window matches {text}")),
    }
}

/// The choices of what to record and how: switches, devices and whether to
/// start at login. Each is set by its own message, or by the settings file
/// changing; nothing else in the recorder changes them.
#[derive(Clone, Debug, Default, PartialEq)]
struct Choices {
    show_clicks: bool,
    microphone: bool,
    /// The microphone to record, by its name in the sound system; `None`
    /// is the system's default. Saved in `apps/neo-recorder.toml`.
    input: Option<String>,
    /// Record the sound an output is playing (`--sound`).
    output_sound: bool,
    /// That output, as `input` is for the microphone.
    output: Option<String>,
    /// Save a GIF instead of a movie.
    gif: bool,
    /// Start at login. Saved in `apps/neo-recorder.toml`.
    autostart: bool,
    /// The background recording.
    replay: Replaying,
}

/// What is asked of the background recording. Saved in
/// `apps/neo-recorder.toml`, as `background-recording-…`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Replaying {
    /// How many minutes it keeps; none if 0.
    minutes: u32,
    /// Which display it is of: one of them by its number counted from 1,
    /// every one of them if -1, and if 0, never chosen, the one NeoCap is on.
    on: i32,
    /// The sounds it keeps, chosen apart from a recording's: a game's
    /// sound, say, always, and the microphone never.
    output_sound: bool,
    microphone: bool,
}

impl Choices {
    /// The choices after `m`.
    fn step(&self, m: &Msg) -> Choices {
        let mut c = self.clone();
        match m {
            Msg::ShowClicks(on) => c.show_clicks = *on,
            Msg::Microphone(on) => c.microphone = *on,
            Msg::OutputSound(on) => c.output_sound = *on,
            Msg::Gif(on) => c.gif = *on,
            Msg::Device(Side::Input, name) => c.input = name.clone(),
            Msg::Device(Side::Output, name) => c.output = name.clone(),
            Msg::Autostart(on) => c.autostart = *on,
            Msg::Tray(TrayAction::ToggleAutostart) => c.autostart = !c.autostart,
            Msg::ReplayMinutes(minutes) => c.replay.minutes = *minutes,
            Msg::ReplayOn(display) => c.replay.on = *display,
            Msg::ReplayOutputSound(on) => c.replay.output_sound = *on,
            Msg::ReplayMicrophone(on) => c.replay.microphone = *on,
            Msg::FromFile(file) => {
                c.input = file.input.clone();
                c.output = file.output.clone();
                if let Some(on) = file.autostart {
                    c.autostart = on;
                }
                if let Some(on) = file.output_sound {
                    c.output_sound = on;
                }
                c.replay = file.replay;
            }
            _ => {}
        }
        c
    }
}

/// What the settings file says of the choices, once this computer's
/// `[when.*]` blocks and the rules are laid over it.
#[derive(Clone, Debug, Default, PartialEq)]
struct FileChoices {
    input: Option<String>,
    output: Option<String>,
    autostart: Option<bool>,
    output_sound: Option<bool>,
    replay: Replaying,
}

impl FileChoices {
    fn read(file: &neo_desktop::config::File) -> Self {
        let device = |key: &str| file.text(&[key]).filter(|n| !n.is_empty()).map(str::to_string);
        let replay = Replaying {
            minutes: file.number(&["background-recording-minutes"]).map_or(0, |n| n.clamp(0.0, 60.0) as u32),
            on: file.number(&["background-recording-display"]).map_or(0, |n| n.clamp(-1.0, 16.0) as i32),
            // What the computer plays unless told otherwise, being what is
            // wanted of a game; the microphone only if asked for.
            output_sound: file.flag(&["background-recording-computer-sound"]).unwrap_or(true),
            microphone: file.flag(&["background-recording-microphone"]).unwrap_or(false),
        };
        Self { input: device("audio-input"), output: device("audio-output"), autostart: file.flag(&["launch-at-startup"]), output_sound: file.flag(&["record-computer-sound"]), replay }
    }
}

/// What the recorder needs of the desktop's appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Env {
    reduce_motion: bool,
    /// Glass windows are on for the desktop.
    glass_enabled: bool,
    /// This app's window is glass when they are.
    glass: bool,
}

impl Env {
    fn of(d: &Desktop) -> Self {
        Self { reduce_motion: d.appearance.reduce_motion, glass_enabled: d.appearance.glass.enabled, glass: d.prefs.glass }
    }
}

/// How long has been recorded, in the network's time: what was recorded
/// before the last pause, and when recording last went on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Lap {
    recorded: Time,
    since: Option<Time>,
}

impl Lap {
    fn at(&self, now: Time) -> Duration {
        Duration::from_secs_f64((self.recorded + self.since.map_or(0.0, |s| (now - s).max(0.0))).max(0.0))
    }

    fn paused(self, now: Time) -> Lap {
        Lap { recorded: self.recorded + self.since.map_or(0.0, |s| (now - s).max(0.0)), since: None }
    }

    fn resumed(self, now: Time) -> Lap {
        Lap { since: Some(now), ..self }
    }
}

/// What the window shows besides the recorder itself.
#[derive(Clone, Copy, Debug)]
struct Shown {
    env: Env,
    /// The time, while the screen flashes.
    now: Option<Time>,
    /// How long has been recorded.
    elapsed: Duration,
    /// How far out the pane is, from 0 to 1.
    out: f32,
}

/// A behavior's value at whatever moment it is looked at, without asking
/// for frames: for the recording clock, which a tick redraws twice a
/// second rather than every frame.
struct Quiet<T>(Behavior<T>);

impl<T: 'static> Sample<T> for Quiet<T> {
    fn sample_at(&self, t: Time) -> T {
        self.0.sample_at(t)
    }
    fn version(&self) -> u64 {
        self.0.version()
    }
    fn moving(&self, _: Time) -> bool {
        false
    }
}

/// Each new value of `b`, looked at once each occurrence of `when` has
/// committed, in a transaction of its own.
fn changes<T: Clone + PartialEq + 'static>(keep: &mut Vec<Listener>, b: &Behavior<T>, when: &Happens<()>) -> Happens<T> {
    let out = Sink::new();
    let event = out.event();
    let last = RefCell::new(b.sample());
    let b = b.clone();
    keep.push(when.listen(move |()| {
        let now = b.sample();
        if *last.borrow() != now {
            *last.borrow_mut() = now.clone();
            out.send(now);
        }
    })
    );
    event
}

/// One occurrence `period` after each occurrence of `start`, timed by the
/// driver as [`Happens::every`] is; a later `start` begins the wait again.
fn after<T: Clone + 'static>(keep: &mut Vec<Listener>, start: &Happens<T>, period: Duration) -> Happens<()> {
    let out = Sink::new();
    let event = out.event();
    let waiting: Rc<RefCell<Option<(Happens<()>, Listener)>>> = Rc::default();
    let slot = waiting.clone();
    keep.push(start
        .listen(move |_| {
            // A timer of its own, which the driver starts now; it goes once it has fired.
            let timer = Happens::every(period);
            let (out, gone) = (out.clone(), Rc::downgrade(&slot));
            let fired = timer.listen(move |()| {
                out.send(());
                if let Some(slot) = gone.upgrade() {
                    slot.borrow_mut().take();
                }
            });
            *slot.borrow_mut() = Some((timer, fired));
        })
        );
    drop(waiting);
    event
}

/// NeoCap, as it starts.
struct NeoCap {
    desktop: Desktop,
    recorder: Recorder,
}

/// What a running NeoCap shows, for tests to look at.
#[cfg_attr(not(test), allow(dead_code))]
struct Running {
    /// The network's listeners, which go when the app does.
    _keep: Vec<Listener>,
    recorder: Mut<Recorder>,
    choices: Behavior<Choices>,
    elapsed: Behavior<Duration>,
    shared: Shared<Msg>,
}

impl Reactive for NeoCap {
    type Message = Msg;
    type Handle = Running;

    fn build(self, io: Inputs<Msg>) -> (Outputs<Msg>, Running) {
        // The network's listeners, kept for as long as the app runs.
        let mut keep: Vec<Listener> = vec![];
        // The desktop's own switch, which NeoCap shows with its other options.
        let glass = io.ui.filter_map(|m| if let Msg::Glass(on) = m { Some(DesktopMsg::Glass(on)) } else { None });
        let shared = Shared::with(&io, self.desktop, commands(), glass);
        let first = self.recorder.choices.clone();
        let stop_after = self.recorder.stop_after;
        let self_pane = self.recorder.pane;
        let recorder = Mut::new(self.recorder);
        // What the timers, the settings and the control send back.
        let back = Sink::<Msg>::new();

        // The settings file, read again when it changes, with this
        // computer's blocks and the rules laid over it.
        let live = Live::new("neo-recorder", &shared.poll);
        let file = live.file(&Behavior::constant(Known::new())).map(|f| FileChoices::read(&f));
        let seen = RefCell::new(file.sample());
        // The poll after the one the file was read again at.
        let read = shared.poll.delay();
        let from_file = read
            .snapshot(&file, |_, f| f)
            .filter(move |f| {
                let new = *seen.borrow() != *f;
                *seen.borrow_mut() = f.clone();
                new
            })
            .map(Msg::FromFile);
        {
            let (control, back) = (shared.control.clone(), back.clone());
            keep.push(read.listen(move |()| {
                if let Some(e) = control.with(|c| c.take_failure()) {
                    back.send(Msg::CommandFailed(e));
                }
            })
            );
        }

        // The flash fades over frames, which come only while it shows.
        let flashing = recorder.map(|r| matches!(r.phase, Phase::Flash(_)));
        let flash_frames = io.frames.gate(&flashing).snapshot(&io.time, |_, t| Msg::FlashFrame(t));
        // For the pane: what is recorded or deleted while it is out, the
        // player's clock (a slower look while paused still picks up the
        // picture after a seek), and a look now and then at the background
        // recording. None of these timers runs otherwise.
        let playing = |on: bool| recorder.map(move |r| r.watching.as_ref().is_some_and(|w| w.player.is_some() && w.playing == on));
        let looks = Happens::every_while(Duration::from_secs(2), &recorder.map(|r| r.pane_up())).map(|()| Msg::Library);
        let plays = Happens::every_while(Duration::from_millis(16), &playing(true)).merge(&Happens::every_while(Duration::from_millis(120), &playing(false))).map(|()| Msg::PlayerTick);
        let checks = Happens::every_while(Duration::from_secs(5), &recorder.map(|r| r.pane && r.register_hotkey && r.choices.replay.minutes > 0)).map(|()| Msg::ReplayCheck);
        // One that NeoCap makes itself may end by itself (see `Session::ended`).
        let ends = Happens::every_while(Duration::from_secs(1), &recorder.map(|r| cfg!(target_os = "macos") && r.phase == Phase::Recording)).map(|()| Msg::RecordingCheck);
        let pane = Behavior::constant(self_pane);
        let msgs = io
            .ui
            .merge(&back.event())
            .merge(&from_file)
            .merge(&io.close_requested.snapshot(&recorder.map(|r| r.on_close()), |(), m| m))
            .merge(&io.geometry.map(Msg::Geometry))
            .merge(&io.focus_changed.gate(&pane).map(Msg::Focus))
            .merge(&io.exiting.map(|()| Msg::Exiting))
            .merge(&looks)
            .merge(&plays)
            .merge(&checks)
            .merge(&ends)
            .merge(&flash_frames);

        let choices = msgs.fold(first, |c, m| c.step(&m));
        let env = shared.desktop.map(Env::of);
        let context = choices.zip(&env, |c, e| (c, e));
        recorder.on(&msgs.snapshot(&context, |m, (c, e)| (c.step(&m), e, m)), |r, (c, e, m)| {
            r.choices = c;
            r.env = e;
            r.update(m);
            true
        });
        recorder.on(&io.started, |r, proxy| {
            r.start(proxy);
            true
        });

        // What happened, said for `neo watch` and the hooks.
        let any = msgs.map(|_| ()).merge(&io.started.map(|_| ()));
        let said = Sink::<(&'static str, Value)>::new();
        {
            let (r, said) = (recorder.clone(), said.clone());
            keep.push(any.listen(move |()| {
                for s in r.with(|r| r.said.borrow_mut().drain(..).collect::<Vec<_>>()) {
                    said.send(s);
                }
            })
            );
        }
        for name in ["recording-started", "recording-saved", "replay-saved", "screenshot-saved", "failed"] {
            shared.emit(&said.event().filter(move |(n, _)| *n == name), name, |(_, fields)| fields);
        }

        // Each wait starts when its phase does: long enough for the window
        // to leave the screen before capture begins or the picture is
        // taken, and the time a recording was asked to last.
        let recording = recorder.map(|r| r.phase == Phase::Recording);
        let waits = [
            (recorder.map(|r| matches!(r.phase, Phase::Starting(_))), Duration::from_millis(400), Msg::Begin),
            (recorder.map(|r| matches!(r.phase, Phase::Shooting(_))), Duration::from_millis(350), Msg::Shoot),
        ];
        let waits = waits.into_iter().chain(stop_after.map(|limit| (recording.clone(), limit, Msg::Stop)));
        for (phase, wait, then) in waits {
            let back = back.clone();
            let begun = changes(&mut keep, &phase, &any).filter(|on| *on);
            let kept = after(&mut keep, &begun, wait).listen(move |()| back.send(then.clone()));
            keep.push(kept);
        }

        // The pane's slide is one too, moving only from when it is asked
        // out or away until it is there; then it is told so.
        let slide = recorder.map(|r| r.slide);
        let turned = changes(&mut keep, &slide, &any);
        for (which, lasts) in [(false, pane::HOLD + pane::SLIDE), (true, pane::SLIDE)] {
            let back = back.clone();
            let begun = turned.filter(move |s| !s.still() && s.leaving() == which);
            let kept = after(&mut keep, &begun, Duration::from_secs_f64(lasts)).listen(move |()| back.send(Msg::Slid));
            keep.push(kept);
        }
        let time = io.time.clone();
        let out = slide.map(move |s| if s.still() { Behavior::constant(s.at(0.0)) } else { time.map(move |t| s.at(t)) }).switch();

        // The recording clock: a behavior of time while recording goes on,
        // still while it is paused, redrawn twice a second.
        let time = io.time.clone();
        let elapsed = recorder.map(|r| r.lap).map(move |lap| if lap.since.is_some() { time.map(move |t| lap.at(t)) } else { Behavior::constant(lap.at(0.0)) }).switch();
        let ticks = Happens::every(Duration::from_millis(500)).gate(&recording).fold(0u64, |n, ()| n + 1);
        // The time, while the screen flashes: frames are asked for then only.
        let time = io.time.clone();
        let now = flashing.map(move |on| if on { time.map(Some) } else { Behavior::constant(None) }).switch();
        let shown = env.zip(&now, |env, now| (env, now)).zip(&Behavior::from_sample(Quiet(elapsed.clone())), |(env, now), elapsed| Shown { env, now, elapsed, out: 1.0 }).zip(&out, |s, out| Shown { out, ..s }).zip(&ticks, |s, _| s);

        let mut out = Outputs::new(recorder.map_with(&shown, |r, s| r.window_view(&s)));
        out.title = Behavior::constant("NeoCap".into());
        out.window = WindowSettings { size: POPUP, min_size: Some(Size::new(240.0, 150.0)), app_id: Some("org.neo.Recorder".into()), skip_taskbar: self_pane, placed: self_pane, ..Default::default() };
        out.window_state = recorder.map(|r| r.window_state());
        // Closing hides it or quits, as `on_close` says.
        out.keep_open = Behavior::constant(true);
        out.should_exit = recorder.map(|r| r.quit);
        let keys = recorder.clone();
        out.on_key = shared.on_key(move |k| keys.with(|r| r.on_key(k)));
        // NeoCap has no menu bar to put a Settings entry in: its look only.
        neo::themed(&mut out, &shared.theme(&io));
        (out, Running { _keep: keep, recorder, choices, elapsed, shared })
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        let dir = PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "target/snapshots".into()));
        snapshots(&dir);
        pane_snapshots(&dir, args.get(i + 2).map(PathBuf::from));
        return;
    }
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    // A copy started only to show a display its number: see `identify`.
    if let (Some(number), Some(place)) = (value("--identify").and_then(|n| n.parse().ok()), value("--place").and_then(|p| identify::place(p))) {
        if let Err(e) = neo::run(identify::Identify::new(number, place)) {
            eprintln!("neo-recorder: {e}");
        }
        return;
    }
    let pane = settings::pane();
    let Some(alone) = one_copy(pane, &args) else { return };
    let mut app = Recorder::new(true);
    app.pane = pane;
    app.register_hotkey = alone;
    match value("--mode").map(String::as_str) {
        None => {}
        Some("screen") => app.mode = Mode::Screen,
        Some("window") => app.mode = Mode::Window,
        Some("area") => app.mode = Mode::Area,
        Some(other) => {
            eprintln!("neo-recorder: unknown mode {other}; use screen, window or area");
            std::process::exit(2);
        }
    }
    // `--list-devices` says what sound devices there are to choose from, a
    // line to each: its side, its name to choose it by (`audio-input` and
    // `audio-output` in the settings) and what people call it, with tabs between.
    if args.iter().any(|a| a == "--list-devices") {
        for (side, devices) in [("input", &app.inputs), ("output", &app.outputs)] {
            for d in devices.iter() {
                println!("{side}\t{}\t{}", d.name, d.description);
            }
        }
        return;
    }
    // `--list-windows` says what windows there are to choose from, a line
    // to each: its number, its process, its app and its title, with tabs between.
    if args.iter().any(|a| a == "--list-windows") {
        for w in &app.windows {
            println!("{}\t{}\t{}\t{}", w.id, w.pid, w.app, w.title);
        }
        return;
    }
    // A window chosen exactly, by its number, its process or its app's name, or loosely by some of its name.
    let wanted = [("--window-id", 0), ("--pid", 1), ("--app", 2), ("--window", 3)].into_iter().find_map(|(flag, how)| value(flag).map(|v| (how, v.as_str())));
    let mut chosen = None;
    if let Some((how, want)) = wanted {
        let choice = match (how, want.parse::<u64>()) {
            (0, Ok(id)) => Choice::Id(id),
            (1, Ok(pid)) => Choice::Pid(pid as u32),
            (0 | 1, Err(_)) => {
                eprintln!("neo-recorder: {want} is not a number");
                std::process::exit(2);
            }
            (2, _) => Choice::App(want),
            _ => Choice::Named(want),
        };
        match choose(&app.windows, choice) {
            Ok(window) => {
                app.mode = Mode::Window;
                app.selected = Some(window.id);
                chosen = Some(window.clone());
            }
            Err(why) => {
                eprintln!("neo-recorder: {why}");
                std::process::exit(2);
            }
        }
    }
    // A screenshot asked for with nothing to be shown, or with a file named for it,
    // is taken and that is all: no window, no waiting about afterwards. The file's
    // name is printed, and whether it worked is said by how it ends.
    let out = value("--out").map(PathBuf::from);
    if args.iter().any(|a| a == "--screenshot") && (out.is_some() || args.iter().any(|a| a == "--hidden")) {
        let dir = value("--dir").map(PathBuf::from).unwrap_or_else(|| app.shots_dir.clone());
        let path = out.unwrap_or_else(|| dir.join(format!("Neo Screenshot {}.png", chrono::Local::now().format("%Y-%m-%d at %H.%M.%S"))));
        let target = chosen.map_or(Target::Screen, Target::Window);
        match capture::screenshot(&target, Options::default(), &path) {
            Ok(saved) => {
                println!("{}", saved.path.display());
                return;
            }
            Err(why) => {
                eprintln!("neo-recorder: {why}");
                std::process::exit(1);
            }
        }
    }
    app.auto_record = args.iter().any(|a| a == "--record");
    app.auto_shot = args.iter().any(|a| a == "--screenshot");
    app.shown = !args.iter().any(|a| a == "--hidden");
    // On unless it has been turned off. Only an installed copy sets startup
    // up by itself; a development build changes it only when asked, so it
    // never replaces the installed app's startup item with its own path.
    app.choices.autostart = settings::load().unwrap_or_else(settings::installed);
    if settings::installed() {
        app.apply_autostart();
    }
    if let Some(dir) = value("--dir") {
        app.dir = PathBuf::from(dir);
        app.shots_dir = PathBuf::from(dir);
    }
    app.include_bar = args.iter().any(|a| a == "--include-bar");
    // Leave the clipboard alone, for scripts that only want the file.
    if args.iter().any(|a| a == "--no-copy") {
        app.copy_shots = false;
    }
    app.choices.gif = args.iter().any(|a| a == "--gif");
    app.choices.microphone = args.iter().any(|a| a == "--mic");
    let file = FileChoices::read(&neo_desktop::config::File::app("neo-recorder"));
    app.choices.output_sound = args.iter().any(|a| a == "--sound") || file.output_sound.unwrap_or(false);
    app.choices.replay = file.replay;
    if pane {
        app.keys = capture_keys::load();
        app.displays = capture::displays();
    }
    app.choices.input = settings::device(Side::Input);
    app.choices.output = settings::device(Side::Output);
    app.stop_after = value("--for").and_then(|s| s.parse::<f32>().ok()).filter(|s| *s > 0.0).map(Duration::from_secs_f32);
    if let Err(e) = neo::run_reactive(NeoCap { desktop: Desktop::load(), recorder: app }) {
        eprintln!("neo-recorder: {e}");
        std::process::exit(1);
    }
}

/// With the pane, one NeoCap keeps the tray, the keys and the background
/// recording. Opened again, that one shows itself and this one is done:
/// `None`. Asked for something by a script, this one does it beside that
/// one, without them: `Some(false)`.
fn one_copy(pane: bool, args: &[String]) -> Option<bool> {
    let inbox = inbox_file();
    if !pane || !neo_desktop::notify::answers(&inbox) {
        return Some(true);
    }
    if args.iter().any(|a| a.starts_with("--") && a != "--hidden") {
        return Some(false);
    }
    let shown = args.iter().any(|a| a == "--hidden") || neo_desktop::notify::send_to(&inbox, &neo_desktop::notify::Notification::new(SHOW, ""));
    // One that is on its way out, having started this one in its place
    // after an update, is not there a moment later: this one stays then.
    std::thread::sleep(Duration::from_millis(700));
    if shown && neo_desktop::notify::answers(&inbox) { None } else { Some(true) }
}

fn snapshots(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).expect("create snapshot dir");
    let shots: [(&str, Mode, Size, neo_desktop::SchemePref); 4] = [
        ("recorder-screen", Mode::Screen, POPUP, neo_desktop::SchemePref::Light),
        ("recorder-window", Mode::Window, POPUP, neo_desktop::SchemePref::Dark),
        ("recorder-area", Mode::Area, FRAME, neo_desktop::SchemePref::Dark),
        ("recorder-done", Mode::Screen, POPUP, neo_desktop::SchemePref::Light),
    ];
    for (name, mode, size, scheme) in shots {
        let mut desktop = Desktop::load();
        desktop.appearance.scheme = scheme;
        let mut app = Recorder::new(false);
        app.mode = mode;
        app.frame = Rect::new(200.0, 160.0, size.w, size.h);
        app.selected = app.windows.first().map(|w| w.id);
        if name == "recorder-done" {
            app.phase = Phase::Done(Saved { path: recordings_dir().join(format!("Neo Recording 2026-10-04 at 14.32.05.{}", capture::EXTENSION)), bytes: 4_812_000, length: Duration::from_secs(83) });
        }
        let mut h = neo::testing::reactive(NeoCap { desktop, recorder: app }, size).expect("GPU");
        let path = dir.join(format!("{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }
}


/// Where the pane's two device fields are, for its pictures with their menus open.
const DEVICE_FIELDS: (Rect, Rect) = (Rect { x: 160.0, y: 169.0, w: 180.0, h: 40.0 }, Rect { x: 160.0, y: 221.0, w: 180.0, h: 40.0 });

/// The pane, over a full screen, with the recordings of the folder given in it.
fn pane_snapshots(dir: &std::path::Path, recordings: Option<PathBuf>) {
    let screen = Size::new(1920.0, 1080.0);
    let shots = [
        ("pane", neo_desktop::SchemePref::Dark),
        ("pane-window", neo_desktop::SchemePref::Light),
        ("pane-settings", neo_desktop::SchemePref::Dark),
        ("pane-player", neo_desktop::SchemePref::Dark),
        ("pane-input-menu", neo_desktop::SchemePref::Dark),
        ("pane-output-menu", neo_desktop::SchemePref::Light),
    ];
    for (name, scheme) in shots {
        let mut desktop = Desktop::load();
        desktop.appearance.scheme = scheme;
        // Where the pane comes to rest, not part way out.
        desktop.appearance.reduce_motion = true;
        let mut app = Recorder::new(false);
        app.pane = true;
        app.inline = true;
        app.selected = app.windows.first().map(|w| w.id);
        // With the background recording on, and two displays to choose between.
        app.choices.replay = Replaying { minutes: 5, output_sound: true, ..Default::default() };
        app.displays = vec![(0, (0, 0, 2560, 1440)), (1, (2560, 0, 2560, 1440))];
        if let Some(recordings) = &recordings {
            app.dir = recordings.clone();
        }
        app.refresh_library();
        // Looked into here and now.
        for clip in app.clips.clone() {
            let look = library::look(&clip.path);
            app.apply(Msg::Looked(clip.path, clip.bytes, look));
        }
        match name {
            "pane-window" => app.mode = Mode::Window,
            "pane-settings" => app.page = Page::Settings,
            _ => {}
        }
        let first = app.clips.first().map(|c| c.path.clone());
        app.muted = true;
        let mut h = neo::testing::reactive(NeoCap { desktop, recorder: app }, screen).expect("GPU");
        if let (Some(path), "pane-player") = (first, name) {
            h.app_mut().send(Msg::Watch(path));
            for _ in 0..60 {
                std::thread::sleep(Duration::from_millis(25));
                h.app_mut().send(Msg::PlayerTick);
            }
        }
        // The devices there are on this computer, as the menu beside each sound switch lists them.
        let menu = match name {
            "pane-input-menu" => Some((Side::Input, DEVICE_FIELDS.0)),
            "pane-output-menu" if audio::CHOOSE_OUTPUT => Some((Side::Output, DEVICE_FIELDS.1)),
            _ => None,
        };
        if let Some((side, field)) = menu {
            let _ = h.render(1.0);
            h.app_mut().send(Msg::Devices(side, field));
        } else if name.ends_with("-menu") {
            continue;
        }
        let path = dir.join(format!("recorder-{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type H = neo::testing::ReactiveHarness<NeoCap>;

    /// A recorder that does its work in place, with one window to choose.
    fn recorder() -> Recorder {
        let mut r = Recorder::new(false);
        r.inline = true;
        r.windows = vec![WindowInfo { id: 7, pid: 0, app: "Files".into(), title: "Home".into(), frame: Rect::new(10.0, 20.0, 800.0, 600.0) }];
        r
    }

    /// `r` running, with the desktop's motion reduced or not, in a window of `size`.
    fn running_with(r: Recorder, reduce_motion: Option<bool>, size: Size) -> H {
        let mut desktop = Desktop::load();
        if let Some(on) = reduce_motion {
            desktop.appearance.reduce_motion = on;
        }
        neo::testing::reactive(NeoCap { desktop, recorder: r }, size).expect("a GPU adapter is required for these tests")
    }

    fn running(r: Recorder) -> H {
        running_with(r, None, POPUP)
    }

    fn send(h: &mut H, m: Msg) {
        h.app_mut().send(m);
    }

    /// What holds a restart reads after "restarts once", in NeoCap's
    /// settings and NeoToolbox: only while a recording is made or saved.
    #[test]
    fn a_restart_waits_until_the_recording_is_saved() {
        let saved = capture::Saved { path: PathBuf::from("a.mp4"), bytes: 1, length: Duration::from_secs(1) };
        for phase in [Phase::Starting(capture::Target::Screen), Phase::Recording, Phase::Saving] {
            assert_eq!(restart_hold(&phase), Some("the recording is saved"), "{phase:?}");
        }
        for phase in [Phase::Idle, Phase::Shooting(capture::Target::Screen), Phase::Picking, Phase::Flash(saved.clone()), Phase::Done(saved), Phase::Failed("no".into())] {
            assert_eq!(restart_hold(&phase), None, "{phase:?}");
        }
    }

    fn with<T>(h: &H, f: impl FnOnce(&Recorder) -> T) -> T {
        h.app().handle().recorder.with(f)
    }

    fn change(h: &H, f: impl FnOnce(&mut Recorder)) {
        h.app().handle().recorder.with_mut(f);
    }

    fn state(h: &H) -> WindowState {
        with(h, |r| r.window_state())
    }

    fn phase(h: &H) -> Phase {
        with(h, |r| r.phase.clone())
    }

    fn geometry(frame: Rect) -> WindowGeometry {
        WindowGeometry { frame, screen: Rect::new(0.0, 0.0, 1512.0, 982.0), scale: 2.0 }
    }

    #[test]
    fn the_device_menu_opens_under_its_field_and_closes() {
        let mut r = recorder();
        r.inputs = vec![audio::Device { name: "yeti".into(), description: "Yeti Microphone".into() }];
        assert_eq!(r.device_label(Side::Input), "System default");
        r.choices.input = Some("yeti".into());
        assert_eq!(r.device_label(Side::Input), "Yeti Microphone");
        r.choices.input = Some("gone".into());
        assert_eq!(r.device_label(Side::Input), "gone (not connected)", "an unplugged choice is still shown");
        let mut h = running(r);
        let field = Rect::new(200.0, 340.0, 180.0, 36.0);
        send(&mut h, Msg::Devices(Side::Output, field));
        assert_eq!(with(&h, |r| r.device_menu), Some((Side::Output, field)));
        assert!(with(&h, |r| r.device_menu().is_some()));
        send(&mut h, Msg::CloseDevices);
        assert!(with(&h, |r| r.device_menu.is_none() && r.device_menu().is_none()));
    }

    #[test]
    fn where_the_computers_sound_cannot_be_recorded_the_switch_says_why_and_stays_off() {
        let mut r = recorder();
        r.sound_refused = None;
        r.choices.output_sound = true;
        let (on, turns, note) = r.sound_offered(true, Msg::OutputSound);
        assert!(on && turns.is_some() && note.is_none());
        assert!(r.options().output_sound);
        r.sound_refused = Some("Needs macOS 13 or newer.");
        let (on, turns, note) = r.sound_offered(true, Msg::OutputSound);
        assert!(!on && turns.is_none(), "off, and not to be turned on");
        assert_eq!(note, Some("Needs macOS 13 or newer."));
        assert!(!r.options().output_sound, "nor is it asked for, whatever the settings say");
    }

    #[test]
    fn a_gif_is_recorded_without_any_sound() {
        let mut r = recorder();
        (r.choices.output_sound, r.choices.microphone, r.sound_refused) = (true, true, None);
        assert!(r.options().output_sound && r.options().microphone);
        r.choices.gif = true;
        assert!(!r.options().output_sound && !r.options().microphone);
    }

    #[test]
    fn every_command_that_takes_nothing_can_be_run() {
        let all = commands();
        for info in all.commands().filter(|i| i.args.is_empty()) {
            assert!(all.resolve(&neo_desktop::control::Invocation::new(&info.name)).is_ok(), "{}", info.name);
        }
    }

    #[test]
    fn a_command_sets_the_mode_by_name() {
        let run = |mode: serde_json::Value| commands().resolve(&neo_desktop::control::Invocation { name: "recorder.mode".into(), args: vec![mode] });
        assert!(matches!(run(json!("window")), Ok(Msg::Mode(Mode::Window))));
        assert!(matches!(run(json!("area")), Ok(Msg::Mode(Mode::Area))));
        assert!(run(json!("everything")).is_err(), "only the three modes");
        let mut h = running(recorder());
        send(&mut h, run(json!("window")).unwrap());
        assert_eq!(with(&h, |r| r.mode), Mode::Window);
    }

    #[test]
    fn a_typed_command_refuses_a_bad_argument() {
        use neo_desktop::control::{Effect, Invocation};
        let all = commands();
        let refused = |name: &str, arg: serde_json::Value| all.resolve(&Invocation { name: name.into(), args: vec![arg] }).err();
        let why = refused("recorder.choose-window", json!("the big one")).expect("a window's number is a whole number");
        assert!(why.contains("(n) should be a whole number"), "{why}");
        let why = refused("recorder.gif", json!("sometimes")).expect("on or off");
        assert!(why.contains("should be true or false"), "{why}");
        for info in all.commands() {
            assert!(info.params.is_some() && info.effect.is_some(), "{} has types and says what it does", info.name);
        }
        assert_eq!(all.info("recorder.screenshot").and_then(|i| i.effect), Some(Effect::Change));
    }

    /// Runs a query as `neo run` does: the message to send, and its answer to wait for.
    fn ask(h: &H, name: &str) -> (Msg, neo_desktop::control::Answer) {
        let (m, answer) = h.app().handle().shared.control.with(|c| c.commands().resolve_asking(&neo_desktop::control::Invocation::new(name))).unwrap();
        (m, answer.expect("a query"))
    }

    #[test]
    fn a_screenshot_asked_for_by_name_answers_with_where_it_was_saved() {
        let mut h = running(recorder());
        let (m, answer) = ask(&h, "recorder.screenshot");
        send(&mut h, m);
        assert!(matches!(phase(&h), Phase::Shooting(_)));
        send(&mut h, Msg::Finished(Ok(Saved { path: "/tmp/Neo Screenshot.png".into(), bytes: 10, length: Duration::ZERO })));
        assert_eq!(answer.wait().unwrap(), json!({ "path": "/tmp/Neo Screenshot.png", "bytes": 10, "copied": false }));
        // One that can't be taken says why.
        send(&mut h, Msg::Reset);
        send(&mut h, Msg::Mode(Mode::Window));
        let (m, answer) = ask(&h, "recorder.screenshot");
        send(&mut h, m);
        assert!(answer.wait().unwrap_err().contains("Choose a window"));
    }

    #[test]
    fn a_recording_stopped_by_name_answers_with_where_it_was_saved() {
        let mut h = running(recorder());
        let (m, answer) = ask(&h, "recorder.stop");
        send(&mut h, m);
        assert_eq!(answer.wait().unwrap_err(), "nothing is being recorded");
        // Asked while it is being saved, it answers once it is.
        change(&h, |r| r.phase = Phase::Saving);
        let (m, answer) = ask(&h, "recorder.stop");
        send(&mut h, m);
        send(&mut h, Msg::Finished(Ok(Saved { path: "/tmp/film.mp4".into(), bytes: 99, length: Duration::from_secs(3) })));
        assert_eq!(answer.wait().unwrap(), json!({ "path": "/tmp/film.mp4", "seconds": 3.0, "bytes": 99 }));
    }

    #[test]
    fn targets_follow_the_mode() {
        let mut h = running(recorder());
        assert_eq!(with(&h, |r| r.target()), Ok(Target::Screen));
        send(&mut h, Msg::Mode(Mode::Window));
        change(&h, |r| r.windows = recorder().windows);
        assert!(with(&h, |r| r.target()).is_err(), "a window must be chosen first");
        send(&mut h, Msg::Select(7));
        assert!(matches!(with(&h, |r| r.target()), Ok(Target::Window(w)) if w.id == 7));
        send(&mut h, Msg::Mode(Mode::Area));
        send(&mut h, Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        // The outline is left out.
        assert_eq!(with(&h, |r| r.target()), Ok(Target::Area(Rect::new(103.0, 53.0, 594.0, 394.0))));
        send(&mut h, Msg::Geometry(geometry(Rect::new(0.0, 0.0, 36.0, 80.0))));
        assert!(with(&h, |r| r.target()).is_err(), "a sliver is refused");
    }

    #[test]
    fn the_window_changes_shape_with_the_state() {
        let mut h = running(recorder());
        let idle = state(&h);
        assert!(idle.visible && !idle.always_on_top && !idle.bare && !idle.hidden_from_capture);
        assert_eq!(idle.size, Some(POPUP));
        send(&mut h, Msg::Mode(Mode::Area));
        assert!(state(&h).bare && state(&h).always_on_top, "the area frame floats over what it frames");
        assert_eq!(state(&h).size, Some(FRAME));
        change(&h, |r| r.phase = Phase::Saving);
        assert!(!state(&h).bare);
    }

    #[test]
    fn recording_shows_a_bar_clear_of_the_picture() {
        let mut h = running(recorder());
        send(&mut h, Msg::Mode(Mode::Area));
        send(&mut h, Msg::Geometry(geometry(Rect::new(300.0, 200.0, 600.0, 400.0))));
        send(&mut h, Msg::Record);
        let s = state(&h);
        assert!(s.visible && s.bare && s.hidden_from_capture && s.always_on_top);
        assert_eq!(s.size, Some(BAR));
        // Centred under the area, just below its bottom edge.
        assert_eq!(s.position, Some(Point::new(450.0, 607.0)));
        // An area at the bottom of the screen pushes the bar above it.
        change(&h, |r| r.subject = Some(Rect::new(300.0, 500.0, 600.0, 470.0)));
        assert_eq!(with(&h, |r| r.bar_origin()), Point::new(450.0, 430.0));
        // Full screen: bottom centre.
        change(&h, |r| r.subject = None);
        assert_eq!(with(&h, |r| r.bar_origin()), Point::new(606.0, 826.0));
        // The bar's own geometry must not replace the framed area.
        send(&mut h, Msg::Geometry(geometry(Rect::new(450.0, 607.0, 300.0, 60.0))));
        assert_eq!(with(&h, |r| r.frame), Rect::new(300.0, 200.0, 600.0, 400.0));
        assert_eq!(with(&h, |r| r.home), Some(Point::new(300.0, 200.0)), "the window returns here afterwards");
    }

    #[test]
    fn the_shortcut_shows_hides_and_cancels() {
        let mut h = running(recorder());
        send(&mut h, Msg::Hotkey);
        assert!(!state(&h).visible, "pressed while showing: hide");
        send(&mut h, Msg::Hotkey);
        let s = state(&h);
        assert!(s.visible && !s.bare && with(&h, |r| r.mode) == Mode::Screen, "pressed while hidden: show the window, set to the whole screen");
        // Whatever was chosen last time, the shortcut starts from the screen.
        send(&mut h, Msg::Mode(Mode::Area));
        send(&mut h, Msg::Hotkey);
        send(&mut h, Msg::Hotkey);
        assert_eq!(with(&h, |r| (r.mode, r.intent)), (Mode::Screen, Intent::Record));
        send(&mut h, Msg::Record);
        assert!(matches!(phase(&h), Phase::Starting(Target::Screen)));
        send(&mut h, Msg::Hotkey);
        assert_eq!(phase(&h), Phase::Idle, "pressed before capture began: cancel");
        assert!(matches!(with(&h, |r| r.on_close()), Msg::Quit), "with no shortcut, closing quits");
        // And closing the window says so.
        assert!(!h.close(), "the recorder decides, not the window");
        assert!(h.should_exit());
    }

    #[test]
    fn the_outline_resizes_and_the_inside_moves() {
        let b = Rect::new(0.0, 0.0, 400.0, 300.0);
        assert_eq!(Viewfinder::edge_at(b, Point::new(3.0, 4.0)), Some(ResizeEdge::NorthWest));
        assert_eq!(Viewfinder::edge_at(b, Point::new(390.0, 292.0)), Some(ResizeEdge::SouthEast));
        assert_eq!(Viewfinder::edge_at(b, Point::new(200.0, 2.0)), Some(ResizeEdge::North));
        assert_eq!(Viewfinder::edge_at(b, Point::new(397.0, 150.0)), Some(ResizeEdge::East));
        assert_eq!(Viewfinder::edge_at(b, Point::new(200.0, 150.0)), None, "the middle drags the window");
    }

    #[test]
    fn the_tray_menu_drives_the_recorder() {
        let mut r = recorder();
        r.shown = false;
        let mut h = running(r);
        send(&mut h, Msg::Tray(TrayAction::Show));
        assert!(state(&h).visible);
        send(&mut h, Msg::Tray(TrayAction::ToggleRecording));
        assert!(matches!(phase(&h), Phase::Starting(Target::Screen)), "Start Recording begins with the current mode");
        assert!(with(&h, |r| r.tray_state.recording), "the tray shows the recording state");
        // With no window chosen, starting from the tray brings the window up to explain.
        let mut r = recorder();
        r.mode = Mode::Window;
        r.shown = false;
        let mut h = running(r);
        send(&mut h, Msg::Tray(TrayAction::ToggleRecording));
        assert!(matches!(phase(&h), Phase::Failed(_)) && state(&h).visible);
        send(&mut h, Msg::Tray(TrayAction::Quit));
        assert!(h.should_exit());
    }

    #[test]
    fn reads_the_startup_setting() {
        assert_eq!(settings::parse("# NeoCap settings.\nlaunch-at-startup = false\n"), Some(false));
        assert_eq!(settings::parse("launch-at-startup = true"), Some(true));
        assert_eq!(settings::parse(""), None, "never chosen: the default applies");
        assert!(!settings::installed(), "a test binary lives in Cargo's target folder");
    }

    #[test]
    fn choices_are_held_apart_from_the_recorder() {
        let mut h = running(recorder());
        let choices = h.app().handle().choices.clone();
        assert_eq!(choices.sample(), Choices::default());
        send(&mut h, Msg::Gif(true));
        send(&mut h, Msg::Microphone(true));
        assert!(choices.sample().gif && choices.sample().microphone);
        // The recorder works from the same choices, and choosing changes nothing else.
        assert_eq!(with(&h, |r| r.choices.clone()), choices.sample());
        assert_eq!(phase(&h), Phase::Idle);
        // The settings file saying otherwise wins, as it does when NeoCap starts.
        send(&mut h, Msg::FromFile(FileChoices { input: Some("yeti".into()), autostart: Some(true), ..Default::default() }));
        assert_eq!((choices.sample().input.as_deref(), choices.sample().autostart), (Some("yeti"), true));
        assert!(choices.sample().gif, "and leaves what it does not say alone");
    }

    #[test]
    fn the_recording_clock_is_a_behavior_of_time_still_while_paused() {
        let lap = Lap { recorded: 2.0, since: Some(10.0) };
        assert_eq!(lap.at(13.5), Duration::from_secs_f64(5.5));
        let paused = lap.paused(14.0);
        assert_eq!((paused.at(20.0), paused.since), (Duration::from_secs(6), None));
        assert_eq!(paused.resumed(30.0).at(31.0), Duration::from_secs(7));

        let h = running(recorder());
        let elapsed = h.app().handle().elapsed.clone();
        assert!(!elapsed.moving(frp::now()), "nothing is being recorded");
        let now = frp::now();
        change(&h, |r| r.lap = Lap { recorded: 61.0, since: Some(now) });
        assert!(elapsed.moving(now), "it goes on by itself while recording");
        assert!(elapsed.sample() >= Duration::from_secs(61));
        change(&h, |r| r.lap = r.lap.paused(now + 2.0));
        assert!(!elapsed.moving(now + 3.0), "and is still while paused");
        assert_eq!(elapsed.sample(), Duration::from_secs(63));
    }

    #[test]
    fn a_wait_starts_when_it_is_asked_for_and_happens_once() {
        let start = Sink::<()>::new();
        let mut keep = vec![];
        let count = after(&mut keep, &start.event(), Duration::from_millis(400)).fold(0, |n, ()| n + 1);
        let before = frp::timers();
        start.send(());
        let new: Vec<_> = frp::timers().into_iter().filter(|t| !before.contains(t)).collect();
        assert_eq!(new.len(), 1, "a timer of its own, started then");
        assert_eq!(new[0].1, Duration::from_millis(400));
        frp::fire_timer(new[0].0);
        assert_eq!(count.sample(), 1);
        // Once it has fired it is gone, and firing it again does nothing.
        frp::fire_timer(new[0].0);
        assert_eq!(count.sample(), 1);
        assert!(!frp::timers().contains(&new[0]));
        // Asked again before the wait is over, the wait starts again.
        start.send(());
        let first = frp::timers().into_iter().find(|t| !before.contains(t)).unwrap();
        start.send(());
        frp::fire_timer(first.0);
        assert_eq!(count.sample(), 1, "the first wait was given up");
    }

    #[test]
    fn a_failure_is_said_to_have_happened() {
        let mut h = running(recorder());
        let (tx, rx) = std::sync::mpsc::channel();
        h.app().handle().shared.control.with(|c| c.watch(tx));
        send(&mut h, Msg::Mode(Mode::Window));
        send(&mut h, Msg::Record);
        assert!(matches!(phase(&h), Phase::Failed(_)));
        let said: Vec<_> = rx.try_iter().collect();
        assert!(said.iter().any(|e| e.contains("recorder.failed") && e.contains("Choose a window")), "{said:?}");
        // A command a key named that could not run is shown, but is not the recorder's failure to tell.
        send(&mut h, Msg::Reset);
        send(&mut h, Msg::CommandFailed("no such command".into()));
        assert_eq!(phase(&h), Phase::Failed("no such command".into()));
        assert!(rx.try_iter().all(|e| !e.contains("no such command")));
    }

    #[test]
    fn the_screenshot_shortcut_goes_straight_to_dragging_out_an_area() {
        if !capture::can_pick() {
            return;
        }
        let mut r = recorder();
        r.shown = false;
        let mut h = running(r);
        send(&mut h, Msg::ScreenshotHotkey);
        assert_eq!(phase(&h), Phase::Picking);
        assert!(!state(&h).visible, "no window: just the mouse");
        // Letting go with an area dragged out gives a picture, like any screenshot.
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        send(&mut h, Msg::Picked(Some(Ok(saved.clone()))));
        assert_eq!(phase(&h), Phase::Done(saved));
        assert!(state(&h).visible);
        // Escape backs out, and nothing appears.
        let mut r = recorder();
        r.shown = false;
        let mut h = running(r);
        send(&mut h, Msg::ScreenshotHotkey);
        send(&mut h, Msg::Picked(None));
        assert_eq!(phase(&h), Phase::Idle);
        assert!(!state(&h).visible);
        // The system refusing is an error to show.
        let mut h = running(recorder());
        send(&mut h, Msg::ScreenshotHotkey);
        send(&mut h, Msg::Picked(Some(Err("no permission".into()))));
        assert_eq!(phase(&h), Phase::Failed("no permission".into()));
    }

    #[test]
    fn s_while_dragging_opens_the_window_for_other_choices() {
        if !capture::can_pick() {
            return;
        }
        for again in [Msg::PickMore, Msg::ScreenshotHotkey] {
            let mut r = recorder();
            r.shown = false;
            let mut h = running(r);
            send(&mut h, Msg::ScreenshotHotkey);
            send(&mut h, again);
            let s = state(&h);
            assert!(s.visible && !s.bare, "the whole window, not the frame");
            assert_eq!(with(&h, |r| (r.phase.clone(), r.mode, r.intent)), (Phase::Idle, Mode::Screen, Intent::Screenshot));
            // Enter there takes a screenshot, not a recording.
            let enter = KeyEvent { key: Key::Enter, pressed: true, repeat: false, modifiers: Default::default(), text: None };
            assert!(matches!(with(&h, |r| r.on_key(&enter)), Some(Msg::Screenshot)));
            // The crosshair that was taken down reports back later: ignored.
            send(&mut h, Msg::Picked(None));
            assert!(state(&h).visible && phase(&h) == Phase::Idle);
            // And pressing the shortcut from the window starts over with the mouse.
            send(&mut h, Msg::ScreenshotHotkey);
            assert_eq!(phase(&h), Phase::Picking);
        }
        // `S` at any other time does nothing.
        let mut h = running(recorder());
        send(&mut h, Msg::PickMore);
        assert_eq!(phase(&h), Phase::Idle);
    }

    #[test]
    fn a_screenshot_flashes_the_screen_then_says_where_it_went() {
        let mut r = recorder();
        r.shown = false;
        let mut h = running_with(r, Some(false), POPUP);
        send(&mut h, Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        let screen = with(&h, |r| r.screen);
        assert!(screen != Rect::ZERO);
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        send(&mut h, Msg::Finished(Ok(saved.clone())));
        assert_eq!(phase(&h), Phase::Flash(saved.clone()));
        let w = state(&h);
        assert!(w.visible && w.bare && w.always_on_top && w.passive, "over everything, without taking the keyboard");
        assert_eq!((w.position, w.size), (Some(Point::new(screen.x, screen.y)), Some(Size::new(screen.w, screen.h))), "the whole screen");
        assert!(w.hidden_from_capture, "and it must not show up in the next picture");
        let bright = with(&h, |r| r.flash_strength(Some(frp::now())));
        assert!(bright > 0.3, "starts strong: {bright}");
        // The fade is timed from the first frame after the window is up.
        assert_eq!(with(&h, |r| r.flash_from), None);
        h.frame(Duration::from_millis(16), 1.0);
        let from = with(&h, |r| r.flash_from).expect("the fade has begun");
        assert!(matches!(phase(&h), Phase::Flash(_)));
        assert!(h.wants_frame(), "frames are asked for while it fades");
        // Part-way through it has faded, and it is still a flash.
        h.frame(FLASH / 4, 1.0);
        assert!(matches!(phase(&h), Phase::Flash(_)));
        assert!(with(&h, |r| r.flash_strength(Some(from + FLASH.as_secs_f64() / 2.0))) < bright / 2.0);
        // When it is over, the news is given. With no NeoShell to show it,
        // NeoCap's own window does, and no more frames are asked for.
        h.frame(FLASH * 2, 1.0);
        assert_eq!(phase(&h), Phase::Done(saved));
        assert!(state(&h).visible && !state(&h).passive);
        h.frame(Duration::from_millis(16), 1.0);
        assert!(!h.wants_frame());
    }

    #[test]
    fn the_flash_draws_plain_white_and_nothing_else() {
        // Coming from an area screenshot, which is when the frame could be drawn by mistake.
        let mut r = recorder();
        r.mode = Mode::Area;
        let mut h = running_with(r, Some(false), Size::new(400.0, 300.0));
        send(&mut h, Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        send(&mut h, Msg::Finished(Ok(Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO })));
        assert!(matches!(phase(&h), Phase::Flash(_)));
        // Drawn without a frame stepped, the flash is held at its start.
        let px = h.render(1.0);
        let at = |x: usize, y: usize| {
            let i = (y * 400 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let middle = at(200, 150);
        assert_eq!(&middle[..3], [255, 255, 255], "white");
        assert!(middle[3] > 20 && middle[3] < 160, "see-through, so the screen shows under it: alpha {}", middle[3]);
        // The same everywhere: no frame around the edge, no handles, no controls.
        for (x, y) in [(0, 0), (399, 0), (0, 299), (399, 299), (200, 2), (2, 150), (200, 280)] {
            assert_eq!(at(x, y), middle, "at {x},{y}");
        }
    }

    #[test]
    fn with_motion_reduced_there_is_no_flash_and_recordings_never_flash() {
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        let mut h = running_with(recorder(), Some(true), POPUP);
        send(&mut h, Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        send(&mut h, Msg::Finished(Ok(saved.clone())));
        assert_eq!(phase(&h), Phase::Done(saved));
        // A recording has a length, and goes straight to its window.
        let mut h = running_with(recorder(), Some(false), POPUP);
        send(&mut h, Msg::Geometry(geometry(Rect::new(100.0, 50.0, 600.0, 400.0))));
        let film = Saved { path: "/tmp/film.mov".into(), bytes: 10, length: Duration::from_secs(3) };
        send(&mut h, Msg::Finished(Ok(film.clone())));
        assert_eq!(phase(&h), Phase::Done(film));
    }

    /// A recorder that draws its own selection, on a screen of known size.
    fn overlaying() -> H {
        let mut r = recorder();
        r.own_overlay = true;
        r.shown = false;
        let mut h = running_with(r, None, Size::new(800.0, 500.0));
        send(&mut h, Msg::Geometry(WindowGeometry { frame: Rect::new(100.0, 100.0, 400.0, 300.0), screen: Rect::new(0.0, 25.0, 800.0, 500.0), scale: 2.0 }));
        h
    }

    #[test]
    fn the_screen_is_taken_as_it_stood_and_the_picture_is_cut_from_that() {
        let dir = std::env::temp_dir().join(format!("neo-cap-frozen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The display as it stood: 800 by 525 points with its menu bar, two pixels to a point,
        // each pixel saying where it is.
        let (w, h) = (1600u32, 1050u32);
        let rgba: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x / 8) as u8, (y / 8) as u8, 9, 255])).collect();
        let file = dir.join("still.png");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(&file).unwrap()), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
        let still = capture::Still { file: file.clone(), width: w, height: h, rgba, corner: (0.0, 0.0) };
        std::fs::copy(&file, dir.join("still-again.png")).unwrap();

        let mut h = overlaying();
        change(&h, |r| {
            r.shots_dir = dir.join("shots");
            r.copy_shots = false;
        });
        send(&mut h, Msg::ScreenshotHotkey);
        // While the screen is being taken, nothing of NeoCap's is over it to be taken too.
        change(&h, |r| r.stilling = true);
        assert!(!state(&h).visible);
        send(&mut h, Msg::Still(Ok(still.clone())));
        assert!(state(&h).visible && with(&h, |r| r.still.is_some() && !r.stilling), "then it is shown in the screen's place");
        // Each thing in the still is drawn exactly over the thing itself: the overlay begins under
        // the menu bar, so its top row is the still's 25th point down, not its first.
        send(&mut h, Msg::PickDrag(Point::new(40.0, 10.0), Point::new(300.0, 200.0)));
        let px = h.render(1.0);
        let at = |x: usize, y: usize| [px[(y * 800 + x) * 4], px[(y * 800 + x) * 4 + 1], px[(y * 800 + x) * 4 + 2]];
        let near = |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| (*g as i32 - w as i32).abs() <= 2);
        assert!(near(at(100, 20), [25, 11, 9]), "inside the area, undimmed: the still at 100, 45 points: {:?}", at(100, 20));
        assert!(near(at(200, 100), [50, 31, 9]), "{:?}", at(200, 100));
        send(&mut h, Msg::PickCancel);
        assert!(!file.exists());
        std::fs::copy(dir.join("still-again.png"), &file).unwrap();
        send(&mut h, Msg::ScreenshotHotkey);
        send(&mut h, Msg::Still(Ok(still.clone())));
        // An area dragged out is cut from that picture: nothing is taken again.
        send(&mut h, Msg::PickDrag(Point::new(100.0, 50.0), Point::new(300.0, 200.0)));
        send(&mut h, Msg::PickDrop);
        let (Phase::Flash(_) | Phase::Done(_)) = phase(&h) else { panic!("saved at once, not waiting to shoot: {:?}", phase(&h)) };
        let saved: Vec<_> = std::fs::read_dir(dir.join("shots")).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(saved.len(), 1);
        let (pw, ph, pixels) = capture::read_png(&saved[0]).unwrap();
        assert_eq!((pw, ph), (400, 300), "200 by 150 points, at two pixels to a point");
        // The overlay begins 25 points down, under the menu bar, and the still does not:
        // what was dragged over is 25 points further down the still than down the overlay.
        assert_eq!((&pixels[..3], &pixels[pixels.len() - 4..pixels.len() - 1]), (&[25u8, 18, 9][..], &[74u8, 56, 9][..]), "from 200, 150 in the picture to 599, 449");
        assert!(!file.exists() && with(&h, |r| r.still.is_none()), "and the picture of the whole screen is let go");

        // Backed out of, it is let go too; and one that arrives after the choosing is over is not kept.
        for late in [false, true] {
            let again = dir.join(format!("again-{late}.png"));
            std::fs::copy(&saved[0], &again).unwrap();
            let still = capture::Still { file: again.clone(), ..still.clone() };
            let mut h = overlaying();
            send(&mut h, Msg::ScreenshotHotkey);
            if late {
                send(&mut h, Msg::PickCancel);
                send(&mut h, Msg::Still(Ok(still)));
            } else {
                send(&mut h, Msg::Still(Ok(still)));
                send(&mut h, Msg::PickCancel);
            }
            assert!(!again.exists() && with(&h, |r| r.still.is_none()) && phase(&h) == Phase::Idle, "late: {late}");
        }
        // If the screen could not be taken, the area is chosen over it as it moves, as it used to be.
        let mut h = overlaying();
        send(&mut h, Msg::ScreenshotHotkey);
        change(&h, |r| r.stilling = true);
        send(&mut h, Msg::Still(Err("no permission".into())));
        assert!(state(&h).visible && with(&h, |r| r.still.is_none()));
        send(&mut h, Msg::PickDrag(Point::new(100.0, 50.0), Point::new(300.0, 200.0)));
        send(&mut h, Msg::PickDrop);
        assert!(matches!(phase(&h), Phase::Shooting(_)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dragging_on_the_dimmed_screen_takes_a_picture_of_that_area() {
        let mut h = overlaying();
        send(&mut h, Msg::ScreenshotHotkey);
        assert_eq!(phase(&h), Phase::Picking);
        let s = state(&h);
        assert!(s.visible && s.bare && s.always_on_top && s.hidden_from_capture && !s.passive, "over everything, and taking the mouse");
        assert_eq!((s.position, s.size), (Some(Point::new(0.0, 25.0)), Some(Size::new(800.0, 500.0))), "the whole screen");
        // Dragged up and to the left: the area is the same either way, and
        // is in the screen's coordinates, not the overlay's.
        send(&mut h, Msg::PickDrag(Point::new(300.0, 200.0), Point::new(300.0, 200.0)));
        send(&mut h, Msg::PickDrag(Point::new(300.0, 200.0), Point::new(100.0, 50.0)));
        send(&mut h, Msg::PickDrop);
        assert_eq!(phase(&h), Phase::Shooting(Target::Area(Rect::new(100.0, 75.0, 200.0, 150.0))));
        assert!(!state(&h).visible, "the overlay is gone before the picture is taken");
        assert_eq!(with(&h, |r| r.frame), Rect::new(100.0, 100.0, 400.0, 300.0), "the overlay's size is not taken for the frame's");
        // The picture arrives like any other screenshot.
        let saved = Saved { path: "/tmp/shot.png".into(), bytes: 10, length: Duration::ZERO };
        send(&mut h, Msg::Finished(Ok(saved.clone())));
        assert!(matches!(phase(&h), Phase::Flash(_) | Phase::Done(_)));
    }

    #[test]
    fn the_area_is_counted_from_where_the_overlay_really_is() {
        // The system puts the overlay under the menu bar, 38 points down
        // from where it was asked to be, and says so.
        let mut h = overlaying();
        send(&mut h, Msg::ScreenshotHotkey);
        send(&mut h, Msg::Geometry(WindowGeometry { frame: Rect::new(0.0, 63.0, 800.0, 462.0), screen: Rect::new(0.0, 25.0, 800.0, 500.0), scale: 2.0 }));
        send(&mut h, Msg::PickDrag(Point::new(100.0, 50.0), Point::new(300.0, 200.0)));
        send(&mut h, Msg::PickDrop);
        assert_eq!(phase(&h), Phase::Shooting(Target::Area(Rect::new(100.0, 113.0, 200.0, 150.0))), "what was dragged over, not a strip above it");
        assert_eq!(with(&h, |r| r.frame), Rect::new(100.0, 100.0, 400.0, 300.0), "and the overlay's frame is still not taken for the window's");
        // The next time starts afresh, in case the screen has changed.
        send(&mut h, Msg::Finished(Err("no picture".into())));
        change(&h, |r| r.shown = false);
        send(&mut h, Msg::ScreenshotHotkey);
        assert_eq!(with(&h, |r| r.overlay_at), None);
    }

    #[test]
    fn the_dimmed_screen_can_be_backed_out_of() {
        // A click with no drag, Escape, and S for the window instead.
        let mut h = overlaying();
        send(&mut h, Msg::ScreenshotHotkey);
        send(&mut h, Msg::PickDrag(Point::new(50.0, 50.0), Point::new(51.0, 50.0)));
        send(&mut h, Msg::PickDrop);
        assert_eq!(phase(&h), Phase::Idle);
        assert!(!state(&h).visible && !with(&h, |r| r.overlay));

        send(&mut h, Msg::ScreenshotHotkey);
        let escape = KeyEvent { key: Key::Escape, pressed: true, repeat: false, modifiers: Default::default(), text: None };
        assert!(matches!(with(&h, |r| r.on_key(&escape)), Some(Msg::PickCancel)));
        send(&mut h, Msg::PickCancel);
        assert_eq!(phase(&h), Phase::Idle);
        assert!(!state(&h).visible);

        send(&mut h, Msg::ScreenshotHotkey);
        send(&mut h, Msg::PickDrag(Point::new(50.0, 50.0), Point::new(200.0, 200.0)));
        send(&mut h, Msg::PickMore);
        assert_eq!(with(&h, |r| (r.phase.clone(), r.mode, r.intent)), (Phase::Idle, Mode::Screen, Intent::Screenshot));
        let s = state(&h);
        assert!(s.visible && !s.bare && with(&h, |r| r.drag.is_none()), "the ordinary window, not the overlay");
        // A drop that arrives late does nothing.
        send(&mut h, Msg::PickDrop);
        assert_eq!(phase(&h), Phase::Idle);
        // Without a screen size to cover, the system's crosshair is used.
        let mut r = recorder();
        r.own_overlay = true;
        r.shown = false;
        let mut h = running(r);
        send(&mut h, Msg::ScreenshotHotkey);
        assert!(!with(&h, |r| r.overlay));
    }

    #[test]
    fn the_screen_is_dimmed_except_for_the_area_dragged_out() {
        let mut h = overlaying();
        send(&mut h, Msg::ScreenshotHotkey);
        let at = |px: &[u8], x: usize, y: usize| px[(y * 800 + x) * 4 + 3];
        let px = h.render(1.0);
        let dim = at(&px, 400, 250);
        assert!(dim > 60 && dim < 160, "dimmed, and still seen through: {dim}");
        assert_eq!(at(&px, 10, 10), dim, "all of it");
        // Press, drag and let go, as the mouse would.
        h.event(Event::PointerPressed { pos: Point::new(200.0, 100.0), button: PointerButton::Primary });
        h.move_to(Point::new(500.0, 300.0));
        assert_eq!(h.cursor(), CursorIcon::Crosshair);
        let px = h.render(1.0);
        assert_eq!(at(&px, 350, 200), 0, "nothing is drawn over the area chosen");
        for (x, y) in [(100, 200), (600, 200), (350, 50), (350, 400), (10, 10), (790, 490)] {
            assert_eq!(at(&px, x, y), dim, "({x}, {y}) is outside it, and stays dim");
        }
        h.event(Event::PointerReleased { pos: Point::new(500.0, 300.0), button: PointerButton::Primary });
        assert_eq!(phase(&h), Phase::Shooting(Target::Area(Rect::new(200.0, 125.0, 300.0, 200.0))));
    }

    #[test]
    fn the_shortcuts_leave_a_recording_alone() {
        let mut r = recorder();
        r.phase = Phase::Recording;
        let mut h = running(r);
        send(&mut h, Msg::ScreenshotHotkey);
        assert_eq!(phase(&h), Phase::Recording, "not while something is being recorded");
        // The recording shortcut still comes up ready to record the screen.
        let mut r = recorder();
        r.shown = false;
        let mut h = running(r);
        send(&mut h, Msg::Hotkey);
        let s = state(&h);
        assert!(s.visible && !s.bare && with(&h, |r| r.mode == Mode::Screen && r.intent == Intent::Record));
    }

    #[test]
    fn formats_elapsed_time() {
        assert_eq!(clock(Duration::from_secs(83)), "1:23");
        assert_eq!(clock(Duration::from_secs(3725)), "1:02:05");
    }

    #[test]
    fn a_window_is_chosen_exactly_from_the_command_line() {
        let window = |id, pid, app: &str, title: &str, w| WindowInfo { id, pid, app: app.into(), title: title.into(), frame: Rect::new(0.0, 0.0, w, 400.0) };
        let windows = [window(11, 500, "Code", "main.rs — mira", 900.0), window(12, 620, "mira", "mira", 800.0), window(13, 620, "mira", "Signals", 300.0), window(14, 700, "Safari", "Mira (given name) - Wikipedia", 1000.0)];
        let id = |c| choose(&windows, c).map(|w| w.id);
        assert_eq!(id(Choice::Id(13)), Ok(13));
        assert_eq!(id(Choice::Pid(620)), Ok(12), "a process's largest window");
        assert_eq!(id(Choice::App("MIRA")), Ok(12), "the app called that, not one with it in a title");
        // Only named: the app of exactly that name comes before anything that merely mentions it.
        assert_eq!(id(Choice::Named("mira")), Ok(12));
        assert_eq!((id(Choice::Named("signals")), id(Choice::Named("wikipedia")), id(Choice::Named("cod"))), (Ok(13), Ok(14), Ok(11)));
        for (none, why) in [(Choice::Id(99), "no window has the number 99"), (Choice::Pid(1), "process 1 has no window"), (Choice::App("mir"), "no app called mir"), (Choice::Named("zzz"), "no window matches zzz")] {
            assert!(choose(&windows, none).unwrap_err().contains(why), "{none:?}");
        }
    }

}
