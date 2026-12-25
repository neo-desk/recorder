//! NeoCap as a pane. The recorder's other tests are in `main`, and are of
//! the window it can be instead.

use std::time::Duration;

use neo::frp::{self, Time};
use neo::{Event, Key, KeyEvent, Modifiers, Point, PointerButton, Rect, Size, WindowGeometry, WindowState};
use neo_desktop::Desktop;
use neo_desktop::capture_keys::{Action, Combo};

use crate::capture::{Saved, Target};
use crate::displays::Place;
use crate::pane::{self, Page, SLIDE, Slide};
use crate::tray::TrayAction;
use crate::{BAR, FRAME, Intent, Mode, Msg, NeoCap, Phase, Recorder, hotkeys, settings};

type H = neo::testing::ReactiveHarness<NeoCap>;

const SCREEN: Size = Size { w: 1280.0, h: 800.0 };

/// NeoCap as a pane, doing its work in place, with no motion.
fn paned() -> Recorder {
    let mut r = Recorder::new(false);
    r.inline = true;
    r.pane = true;
    r
}

fn running(r: Recorder) -> H {
    let mut desktop = Desktop::load();
    desktop.appearance.reduce_motion = true;
    neo::testing::reactive(NeoCap { desktop, recorder: r }, SCREEN).expect("a GPU adapter is required for these tests")
}

fn hidden() -> H {
    let mut r = paned();
    r.shown = false;
    running(r)
}

fn send(h: &mut H, m: Msg) {
    h.app_mut().send(m);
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

fn geometry(frame: Rect) -> Msg {
    Msg::Geometry(WindowGeometry { frame, screen: Rect::new(0.0, 0.0, 1512.0, 982.0), scale: 2.0 })
}

fn press(key: Key, ctrl: bool, alt: bool) -> KeyEvent {
    KeyEvent { key, pressed: true, repeat: false, modifiers: Modifiers { ctrl, alt, shift: false, logo: false }, text: None }
}

fn on_key(h: &H, k: &KeyEvent) -> Option<Msg> {
    with(h, |r| r.on_key(k))
}

#[test]
fn a_pane_is_what_every_system_has_unless_the_settings_say_otherwise() {
    assert!(settings::look(None));
    assert!(settings::look(Some("curtains")), "what is not understood changes nothing");
    assert!(settings::look(Some("pane")) && !settings::look(Some("window")));
}

#[test]
fn the_window_is_the_whole_display_then_the_frame_then_the_bar() {
    let mut h = running(paned());
    send(&mut h, geometry(Rect::new(100.0, 50.0, 600.0, 400.0)));
    let pane = state(&h);
    assert!(pane.visible && pane.bare && pane.always_on_top && pane.hidden_from_capture, "over everything and in no recording");
    assert_eq!((pane.position, pane.size), (Some(Point::new(0.0, 0.0)), Some(Size::new(1512.0, 982.0))));
    assert_eq!(with(&h, |r| r.frame), Rect::ZERO, "the pane's window is not the area to record");
    send(&mut h, Msg::Mode(Mode::Area));
    let frame = state(&h);
    assert!(frame.bare && frame.always_on_top && !frame.hidden_from_capture);
    assert_eq!((frame.size, frame.position), (Some(FRAME), Some(Point::new(376.0, 231.0))), "in the middle of the screen");
    // Dragged elsewhere, it is not pulled back; and it comes up there again.
    send(&mut h, geometry(Rect::new(40.0, 30.0, 760.0, 520.0)));
    assert_eq!(state(&h).position, frame.position, "the window is not moved while it is being dragged");
    send(&mut h, Msg::Mode(Mode::Screen));
    assert_eq!(state(&h).size, Some(Size::new(1512.0, 982.0)), "and back to the pane");
    send(&mut h, Msg::Mode(Mode::Area));
    assert_eq!(state(&h).position, Some(Point::new(40.0, 30.0)));
    send(&mut h, Msg::Record);
    let bar = state(&h);
    assert!(bar.visible && bar.hidden_from_capture);
    assert_eq!(bar.size, Some(BAR));
}

#[test]
fn it_covers_the_display_the_pointer_is_on() {
    let mut h = running(paned());
    send(&mut h, Msg::Geometry(WindowGeometry { frame: Rect::ZERO, screen: Rect::new(0.0, 0.0, 1280.0, 720.0), scale: 1.5 }));
    // A second display to the left of the first, in the system's pixels.
    change(&h, |r| r.place = Some(Place::Pixels(Rect::new(-1920.0, 0.0, 1920.0, 1080.0))));
    let s = state(&h);
    assert_eq!((s.position, s.size), (Some(Point::new(-1280.0, 0.0)), Some(Size::new(1280.0, 720.0))));
    // macOS counts in points, whatever the display's scale.
    change(&h, |r| r.place = Some(Place::Points(Rect::new(-1440.0, 0.0, 1440.0, 900.0))));
    let s = state(&h);
    assert_eq!((s.position, s.size), (Some(Point::new(-1440.0, 0.0)), Some(Size::new(1440.0, 900.0))));
}

#[test]
fn a_slide_is_a_function_of_time_and_turns_back_from_where_it_is() {
    let out = Slide::AWAY.turned(1.0, 10.0, 0.1);
    assert_eq!(out.at(10.05), 0.0, "held off the screen while the window is put up");
    let half = out.at(10.1 + SLIDE / 2.0);
    assert!(half > 0.5 && half < 1.0, "eased, so most of the way by half time: {half}");
    assert!(!out.over(10.1) && out.over(10.1 + SLIDE) && out.at(20.0) == 1.0);
    // Sent away half way out, it goes from there, with no jump.
    let now: Time = 10.1 + SLIDE / 2.0;
    let away = out.turned(0.0, now, 0.0);
    assert!(away.leaving() && (away.at(now) - half).abs() < 1e-6);
    assert!(away.at(now + SLIDE / 2.0) < half && away.at(now + SLIDE) == 0.0);
    assert!(Slide::OUT.still() && Slide::OUT.at(0.0) == 1.0 && !Slide::OUT.leaving());
}

#[test]
fn the_shortcut_pressed_while_it_is_going_brings_it_back() {
    let mut h = running(paned());
    // Not to be over while the test looks, however slow the computer.
    let now = frp::now();
    change(&h, |r| r.slide = Slide::OUT.turned(0.0, now, 60.0));
    send(&mut h, Msg::Slid);
    assert!(state(&h).visible, "the window stays until the pane is gone");
    send(&mut h, Msg::Hotkey);
    assert!(with(&h, |r| r.shown && !r.slide.leaving()), "it has turned back");
    // The wait begun when it was leaving ends, and does not put it away.
    send(&mut h, Msg::Slid);
    assert!(state(&h).visible);
    // Left to go, it goes.
    change(&h, |r| r.slide = Slide::OUT.turned(0.0, now - SLIDE, 0.0));
    send(&mut h, Msg::Slid);
    assert!(!state(&h).visible && with(&h, |r| r.slide.still()));
}

#[test]
fn frames_are_drawn_only_while_it_slides() {
    let mut h = running(paned());
    let _ = h.render(1.0);
    assert!(!h.wants_frame(), "out and still");
    let now = frp::now();
    change(&h, |r| r.slide = Slide::AWAY.turned(1.0, now, 60.0));
    let step = Duration::from_millis(1);
    let first = h.frame(step, 1.0);
    assert!(h.wants_frame(), "sliding");
    let solid = |px: &[u8], x: usize| px[(400 * SCREEN.w as usize + x) * 4 + 3] == 255;
    assert!(!solid(&first, 410), "not there at once");
    change(&h, |r| r.slide = Slide::OUT);
    assert!(solid(&h.frame(step, 1.0), 410) && !h.wants_frame());
}

#[test]
fn the_shortcut_shows_hides_and_cancels() {
    let mut h = running(paned());
    send(&mut h, Msg::Hotkey);
    assert!(!state(&h).visible, "pressed while showing: put away");
    send(&mut h, Msg::Hotkey);
    assert!(state(&h).visible && with(&h, |r| r.pane_up() && r.mode == Mode::Screen));
    // Whatever was chosen last time, it starts from the screen.
    send(&mut h, Msg::Mode(Mode::Area));
    send(&mut h, Msg::Hotkey);
    send(&mut h, Msg::Hotkey);
    assert_eq!(with(&h, |r| (r.mode, r.intent)), (Mode::Screen, Intent::Record));
    send(&mut h, Msg::Record);
    assert!(matches!(with(&h, |r| r.phase.clone()), Phase::Starting(Target::Screen)));
    send(&mut h, Msg::Hotkey);
    assert_eq!(with(&h, |r| r.phase.clone()), Phase::Idle, "pressed before capture began: cancel");
}

#[test]
fn it_goes_when_something_else_is_turned_to() {
    let lose = |h: &mut H| {
        send(h, Msg::Focus(true));
        send(h, Msg::Focus(false));
    };
    let mut h = running(paned());
    lose(&mut h);
    assert!(!state(&h).visible);
    // Never having had the keyboard, it is not lost.
    let mut h = running(paned());
    send(&mut h, Msg::Focus(false));
    assert!(state(&h).visible);
    // The frame stays whatever is turned to.
    let mut h = running(paned());
    send(&mut h, Msg::Mode(Mode::Area));
    lose(&mut h);
    assert!(state(&h).visible);
    // And so does the pane while the displays are being numbered.
    let mut h = running(paned());
    change(&h, |r| r.quiet_until = Some(frp::now() + 30.0));
    lose(&mut h);
    assert!(state(&h).visible);
    // The window, on other systems, goes behind like any other.
    let mut r = Recorder::new(false);
    r.inline = true;
    let mut h = running(r);
    h.set_window_focused(true);
    h.set_window_focused(false);
    assert!(state(&h).visible);
}

#[test]
fn clicking_the_dimmed_screen_closes_what_is_on_top() {
    let mut h = running(paned());
    let px = h.render(1.0);
    let alpha = |x: usize, y: usize| px[(y * SCREEN.w as usize + x) * 4 + 3];
    assert_eq!(alpha(10, 400), 255, "the pane is solid");
    assert!(alpha(900, 400) > 60 && alpha(900, 400) < 180, "and the rest is dimmed: {}", alpha(900, 400));
    // A click inside the pane, on nothing in particular, is not one beside it.
    h.click(Point::new(410.0, 5.0));
    assert!(with(&h, |r| r.shown));
    h.click(Point::new(900.0, 400.0));
    assert!(!with(&h, |r| r.shown));
}

#[test]
fn a_shortcut_pressed_does_what_it_is_bound_to() {
    let mut h = hidden();
    let id = |a: Action| hotkeys::bound(&a.default_keys()).unwrap().id();
    change(&h, |r| r.bound = Action::ALL.into_iter().map(|a| (a, hotkeys::bound(&a.default_keys()).unwrap())).collect());
    // Saving the last minutes shows nothing, whatever there is to save.
    send(&mut h, Msg::Pressed(id(Action::SaveReplay)));
    assert!(with(&h, |r| r.replay_note.as_deref().is_some_and(|n| n.contains("nothing to save"))) && !state(&h).visible);
    send(&mut h, Msg::Pressed(id(Action::Open)));
    assert!(with(&h, |r| r.pane_up()));
    send(&mut h, Msg::Pressed(id(Action::Open)));
    assert!(!with(&h, |r| r.shown));
    // A number that is nobody's does nothing.
    send(&mut h, Msg::Pressed(1));
    assert!(with(&h, |r| !r.shown && r.phase == Phase::Idle));
}

#[test]
fn shortcuts_are_chosen_by_pressing_them() {
    let mut h = running(paned());
    let note = |h: &H| with(h, |r| r.key_note.clone().unwrap_or_default());
    let choosing = |h: &H| with(h, |r| r.rebinding.is_some());
    let keys = |h: &H, a: Action| with(h, |r| r.keys[a.index()].as_ref().map(Combo::written));
    send(&mut h, Msg::Show(Page::Settings));
    send(&mut h, Msg::Rebind(Some(Action::SaveReplay)));
    // Ctrl on its own is only the beginning; a letter alone is typing.
    send(&mut h, Msg::Captured(press(Key::Other, true, false)));
    assert!(choosing(&h) && note(&h).is_empty());
    send(&mut h, Msg::Captured(press(Key::Character("k".into()), false, false)));
    assert!(choosing(&h) && note(&h).contains("Hold"), "{}", note(&h));
    // The keys of another action are not given to two.
    let open = Action::Open.default_keys();
    send(&mut h, Msg::Captured(KeyEvent { modifiers: Modifiers { ctrl: open.ctrl, alt: open.alt, shift: open.shift, logo: open.logo }, ..press(Key::Character("r".into()), false, false) }));
    assert!(choosing(&h) && note(&h).contains("already"), "{}", note(&h));
    send(&mut h, Msg::Captured(press(Key::F(10), false, true)));
    assert_eq!(keys(&h, Action::SaveReplay), Some("Alt+F10".into()));
    assert!(!choosing(&h) && note(&h).is_empty());
    // Esc keeps what there was, and the page stays; Delete turns it off.
    send(&mut h, Msg::Rebind(Some(Action::SaveReplay)));
    send(&mut h, Msg::Captured(press(Key::Escape, false, false)));
    assert!(!choosing(&h) && keys(&h, Action::SaveReplay).is_some() && with(&h, |r| r.page) == Page::Settings);
    send(&mut h, Msg::Rebind(Some(Action::SaveReplay)));
    send(&mut h, Msg::Captured(press(Key::Delete, false, false)));
    assert_eq!(keys(&h, Action::SaveReplay), None);
    send(&mut h, Msg::ResetKeys);
    assert_eq!(with(&h, |r| r.keys.clone()), Action::ALL.map(|a| Some(a.default_keys())));
    // Put away part way through choosing, nothing is left waiting for keys.
    send(&mut h, Msg::Rebind(Some(Action::Open)));
    send(&mut h, Msg::Hide);
    assert!(!choosing(&h) && with(&h, |r| r.page) == Page::Main);
}

#[test]
fn while_choosing_the_keys_go_to_the_choice_and_not_to_the_pane() {
    let mut h = running(paned());
    send(&mut h, Msg::Show(Page::Settings));
    send(&mut h, Msg::Rebind(Some(Action::Screenshot)));
    let _ = h.render(1.0);
    // Esc would close the settings, and here only leaves off choosing.
    h.key(Key::Escape, Default::default());
    assert!(with(&h, |r| r.rebinding.is_none() && r.page == Page::Settings && r.shown));
    h.key(Key::Escape, Default::default());
    assert_eq!(with(&h, |r| r.page), Page::Main, "and then it does");
    send(&mut h, Msg::Show(Page::Settings));
    send(&mut h, Msg::Rebind(Some(Action::Screenshot)));
    let _ = h.render(1.0);
    h.key(Key::F(8), Default::default());
    assert_eq!(with(&h, |r| r.keys[Action::Screenshot.index()].as_ref().map(Combo::written)), Some("F8".into()));
}

#[test]
fn the_background_recording_has_sounds_of_its_own() {
    let mut r = paned();
    r.choices.replay.output_sound = true;
    let mut h = running(r);
    let heard = |h: &H| with(h, |r| (r.choices.output_sound, r.choices.microphone, r.choices.replay.output_sound, r.choices.replay.microphone));
    send(&mut h, Msg::Microphone(true));
    assert_eq!(heard(&h), (false, true, true, false), "a recording's microphone is not the background recording's");
    send(&mut h, Msg::ReplayMicrophone(true));
    send(&mut h, Msg::ReplayOutputSound(false));
    send(&mut h, Msg::Microphone(false));
    assert_eq!(heard(&h), (false, false, false, true), "and the other way about");
}

// Not on macOS, whose player learns how long a recording is as the app's
// event loop runs, and here there is none.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_recording_is_watched_in_the_pane_and_put_away_with_it() {
    let dir = std::env::temp_dir().join(format!("neo-cap-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Neo Replay 2026-11-28 at 19.17.47.mp4");
    // No sound in it: a test makes no noise.
    let made = neo_desktop::command(neo_desktop::fs::tool("ffmpeg")).args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=8:size=320x180:rate=24", "-pix_fmt", "yuv420p"]).arg(&path).status().is_ok_and(|s| s.success());
    if !made {
        return;
    }
    let mut r = paned();
    r.dir = dir.clone();
    r.shown = false;
    let mut h = running(r);
    send(&mut h, Msg::Hotkey);
    assert_eq!(with(&h, |r| r.clips.iter().map(|c| c.path.clone()).collect::<Vec<_>>()), std::slice::from_ref(&path), "listed as the pane comes out");
    send(&mut h, Msg::Watch(path.clone()));
    with(&h, |r| {
        let w = r.watching.as_ref().expect("a player");
        assert!(w.playing && w.error.is_none() && (w.duration - 8.0).abs() < 0.5, "{} {:?}", w.duration, w.error);
    });
    send(&mut h, Msg::Skip(pane::SKIP));
    assert!(with(&h, |r| r.watching.as_ref().unwrap().position >= pane::SKIP));
    send(&mut h, Msg::Toggle);
    assert!(!with(&h, |r| r.watching.as_ref().unwrap().playing));
    // Esc puts the player away first, then the pane.
    assert!(matches!(on_key(&h, &press(Key::Escape, false, false)), Some(Msg::Unwatch)));
    send(&mut h, Msg::Outside);
    assert!(with(&h, |r| r.watching.is_none() && r.shown), "a click beside it does the same");
    send(&mut h, Msg::Watch(path));
    send(&mut h, Msg::Hotkey);
    assert!(with(&h, |r| r.watching.is_none() && !r.shown), "nothing plays on out of sight");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stopping_a_recording_brings_nothing_up_over_the_screen_unless_it_failed() {
    let mut h = hidden();
    change(&h, |r| r.phase = Phase::Saving);
    send(&mut h, Msg::Finished(Err("the disk is full".into())));
    assert!(state(&h).visible && matches!(with(&h, |r| r.phase.clone()), Phase::Failed(_)), "a failure is shown");
    // With the pane already out, a recording saved joins its list and it stays.
    let mut h = running(paned());
    change(&h, |r| r.phase = Phase::Saving);
    send(&mut h, Msg::Finished(Ok(Saved { path: "/tmp/film.mp4".into(), bytes: 10, length: Duration::from_secs(3) })));
    assert!(state(&h).visible && with(&h, |r| r.phase.clone()) == Phase::Idle);
}

#[test]
fn the_tray_brings_it_out_and_says_what_is_kept() {
    let mut h = hidden();
    assert_eq!(with(&h, |r| r.tray_now().replay), Some(0), "nothing kept yet, and somewhere to say so");
    send(&mut h, Msg::Tray(TrayAction::Show));
    assert!(with(&h, |r| r.pane_up()));
    assert_eq!(Recorder::new(false).tray_now().replay, None, "nowhere to turn it on without the pane");
}

#[test]
fn it_is_put_away_only_where_something_can_bring_it_back() {
    let mut r = paned();
    assert!(!r.can_hide(), "no tray and no shortcut");
    // Another program has the shortcut that opens NeoCap, and not the rest.
    r.bound.push((Action::Screenshot, hotkeys::bound(&Action::Screenshot.default_keys()).unwrap()));
    assert!(!r.can_hide());
    r.bound.push((Action::Open, hotkeys::bound(&Action::Open.default_keys()).unwrap()));
    assert!(r.can_hide());
}

#[test]
fn two_replays_saved_in_one_second_have_names_of_their_own() {
    let dir = std::env::temp_dir().join(format!("neo-cap-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let first = crate::pane_state::untaken(&dir, "Neo Replay");
    assert_eq!(first, dir.join("Neo Replay.mp4"));
    std::fs::write(&first, "").unwrap();
    assert_eq!(crate::pane_state::untaken(&dir, "Neo Replay"), dir.join("Neo Replay (2).mp4"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_replay_that_will_not_begin_is_tried_less_and_less_often() {
    let waits: Vec<Time> = (0..8).map(Recorder::patience).collect();
    assert_eq!(waits, [0.0, 5.0, 10.0, 20.0, 40.0, 60.0, 60.0, 60.0]);
}

/// Once the app is up it has windows of its own that belong to other
/// threads, and asking those for their titles used to wait for ever:
/// choosing Window froze the app on Windows.
#[test]
fn the_windows_are_listed_again_once_the_app_is_up() {
    let mut h = running(paned());
    let _ = h.render(1.0);
    send(&mut h, Msg::Mode(Mode::Window));
    let _ = h.render(1.0);
    send(&mut h, Msg::Refresh);
    assert!(with(&h, |r| r.windows.iter().all(|w| w.pid != std::process::id())), "its own windows are never among them");
}

#[test]
fn a_menu_of_devices_opens_over_the_pane() {
    let mut h = running(paned());
    let _ = h.render(1.0);
    let field = Rect::new(200.0, 340.0, 180.0, 36.0);
    send(&mut h, Msg::Devices(crate::audio::Side::Input, field));
    let _ = h.render(1.0);
    // A click elsewhere closes the menu, and not the pane.
    h.event(Event::PointerPressed { pos: Point::new(900.0, 700.0), button: PointerButton::Primary });
    assert!(with(&h, |r| r.device_menu.is_none() && r.shown));
    // Put away with the pane, it does not come out with it again.
    send(&mut h, Msg::Devices(crate::audio::Side::Input, field));
    send(&mut h, Msg::Hide);
    send(&mut h, Msg::Hotkey);
    assert!(with(&h, |r| r.device_menu.is_none() && r.pane_up()));
    assert_eq!(pane::PANE_W, 420.0);
}

#[test]
fn the_replays_shortcut_is_left_to_other_apps_while_nothing_is_kept() {
    let mut r = paned();
    r.choices.replay.minutes = 0;
    assert_eq!(r.listens_for(Action::SaveReplay), cfg!(windows));
    assert!(r.listens_for(Action::Open) && r.listens_for(Action::Screenshot));
    r.choices.replay.minutes = 5;
    assert_eq!(r.listens_for(Action::SaveReplay), crate::capture::can_replay());
    r.pane = false;
    assert!(!r.listens_for(Action::SaveReplay));
}
