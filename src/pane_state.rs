//! How NeoCap behaves as a pane: when it is out and where, its shortcuts,
//! what it lists and plays, and the background recording. What it looks
//! like is in `pane`.

use std::path::PathBuf;

use neo::frp::{self, Time};
use neo::{Key, KeyEvent, Point, Proxy, Rect, Size, WindowState};
use neo_desktop::capture_keys::{self, Action, Combo};

use crate::capture::{self, Options};
use crate::pane::{self, Page, Slide, Watching};
use crate::tray::TrayAction;
use crate::{FRAME, Mode, Msg, POPUP, Phase, Recorder, SHOW, clock, hotkeys, identify, inbox_file, library, settings};

/// How long losing the keyboard is put down to the displays being numbered.
const NUMBERING: Time = 3.0;

impl Recorder {
    /// Whether NeoCap is the frame around an area to be recorded.
    pub(crate) fn framing(&self) -> bool {
        (self.shown || !self.pane) && self.mode == Mode::Area && self.phase == Phase::Idle
    }

    /// Whether the pane is what NeoCap is showing.
    pub(crate) fn pane_up(&self) -> bool {
        self.pane && self.shown && !self.framing() && matches!(self.phase, Phase::Idle | Phase::Done(_) | Phase::Failed(_) | Phase::Saving)
    }

    /// The window while there is a pane, for all but the overlays every
    /// NeoCap has: the recording bar, the area frame, or the pane.
    pub(crate) fn pane_state(&self) -> WindowState {
        if self.busy() {
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(crate::BAR), position: Some(self.bar_origin()), hidden_from_capture: !self.include_bar, passive: false };
        }
        if self.framing() {
            return WindowState { visible: true, always_on_top: true, bare: true, size: Some(FRAME), position: self.framed_at, hidden_from_capture: false, passive: false };
        }
        // The window is the whole display, clear but for what is drawn, and
        // is kept so while out of sight, ready to be shown. Recordings do
        // not have it in them.
        let covered = self.covered();
        WindowState {
            visible: self.pane_up(),
            always_on_top: true,
            bare: true,
            size: Some(covered.map_or(POPUP, |r| Size::new(r.w, r.h))),
            position: covered.map(|r| Point::new(r.x, r.y)),
            hidden_from_capture: !self.include_bar,
            passive: false,
        }
    }

    /// Whether the pane slides, and is not simply there or gone: not with
    /// motion reduced, nor with no event loop to move it.
    fn slides(&self) -> bool {
        self.proxy.is_some() && !self.env.reduce_motion
    }

    /// The display the pane covers, in logical pixels.
    fn covered(&self) -> Option<Rect> {
        let by = self.scale.max(1.0);
        self.place.map(|p| Rect::new(p.x / by, p.y / by, p.w / by, p.h / by)).or((self.screen != Rect::ZERO).then_some(self.screen))
    }

    /// A point on the display NeoCap is on, in physical pixels.
    pub(crate) fn here(&self) -> Option<(i32, i32)> {
        let by = self.scale.max(1.0);
        (self.screen != Rect::ZERO).then(|| (((self.screen.x + self.screen.w / 2.0) * by) as i32, ((self.screen.y + self.screen.h / 2.0) * by) as i32))
    }

    /// Shows NeoCap. A pane on its way out turns back from where it is.
    pub(crate) fn open(&mut self) {
        self.shown = true;
        if self.slide.leaving() {
            self.slide = self.slide.turned(1.0, frp::now(), 0.0);
        }
    }

    /// Slides the pane away, or puts away whatever else is shown.
    pub(crate) fn put_away(&mut self) {
        if !self.pane_up() || !self.slides() {
            self.shown = false;
        } else if !self.slide.leaving() {
            self.watching = None;
            self.slide = self.slide.turned(0.0, frp::now(), 0.0);
        }
    }

    /// Takes up what follows from the pane or the frame having come or gone.
    pub(crate) fn settle(&mut self) {
        if !self.pane {
            return;
        }
        if self.framing() {
            if self.framed_at.is_none() {
                // Where it was last, else in the middle of the screen.
                let s = self.screen;
                self.framed_at = self.home.or((s != Rect::ZERO).then(|| Point::new((s.x + (s.w - FRAME.w) * 0.5).round(), (s.y + (s.h - FRAME.h) * 0.5).round())));
            }
        } else if self.framed_at.take().is_some() && self.frame != Rect::ZERO {
            self.home = Some(Point::new(self.frame.x, self.frame.y));
        }
        let up = self.pane_up();
        if up == std::mem::replace(&mut self.up, up) {
            return;
        }
        self.slide = if up && self.slides() { Slide::AWAY.turned(1.0, frp::now(), pane::HOLD) } else { Slide::OUT };
        if up {
            // Where the pointer is, as the system's own overlays come out.
            if self.proxy.is_some() {
                self.place = pane::display_under_pointer();
            }
            self.refresh_library();
        } else {
            // Nothing goes on playing out of sight.
            self.watching = None;
            self.page = Page::Main;
            self.key_note = None;
            self.device_menu = None;
            if self.rebinding.take().is_some() {
                self.register_keys();
            }
        }
    }

    /// Listens for another copy, opened while this one runs, asking it to
    /// show itself.
    pub(crate) fn hear_other_copies(&self, proxy: Proxy<Msg>) {
        if let Ok(inbox) = neo_desktop::notify::Inbox::open_at(inbox_file()) {
            std::thread::spawn(move || {
                while let Ok(note) = inbox.recv() {
                    if note.title == SHOW {
                        proxy.send(Msg::Tray(TrayAction::Show));
                    }
                }
            });
        }
    }

    /// Lists the recordings there are, and looks into those not yet seen.
    pub(crate) fn refresh_library(&mut self) {
        self.clips = library::recent(&self.dir);
        let Some(proxy) = self.proxy.clone() else { return };
        let wanted: Vec<(PathBuf, u64)> = self
            .clips
            .iter()
            .filter(|c| !self.looking.contains(&c.path) && self.looks.get(&c.path).is_none_or(|(bytes, _)| *bytes != c.bytes))
            .map(|c| (c.path.clone(), c.bytes))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.looking.extend(wanted.iter().map(|(path, _)| path.clone()));
        std::thread::spawn(move || {
            for (path, bytes) in wanted {
                let look = library::look(&path);
                proxy.send(Msg::Looked(path, bytes, look));
            }
        });
    }

    /// What the shortcut for `action` is called, if it has one.
    pub(crate) fn key_name(&self, action: Action) -> Option<String> {
        self.keys[action.index()].as_ref().map(Combo::shown)
    }

    /// Binds the shortcuts as they now are. While one is being chosen none
    /// is bound, so that whatever is pressed reaches the pane.
    pub(crate) fn register_keys(&mut self) {
        let Some(manager) = &self.hotkeys else { return };
        for (_, key) in self.bound.drain(..) {
            let _ = manager.unregister(key);
        }
        if self.rebinding.is_some() {
            return;
        }
        self.taken.clear();
        for action in Action::ALL {
            // Only the pane has the background recording's.
            if action == Action::SaveReplay && !self.pane {
                continue;
            }
            let Some(key) = self.keys[action.index()].as_ref().and_then(hotkeys::bound) else { continue };
            // Each on its own, so that if something else has one the others are still had.
            match manager.register(key) {
                Ok(()) => self.bound.push((action, key)),
                Err(_) => self.taken.push(action),
            }
        }
    }

    /// Gives `action` the keys chosen, unless another program has them.
    fn set_keys(&mut self, action: Action, keys: Option<Combo>) {
        let old = std::mem::replace(&mut self.keys[action.index()], keys.clone());
        self.rebinding = None;
        self.key_note = None;
        self.register_keys();
        if let Some(new) = &keys
            && self.taken.contains(&action)
        {
            self.key_note = Some(format!("Another program has {}. Choose other keys.", new.shown()));
            self.keys[action.index()] = old;
            self.register_keys();
            return;
        }
        // Tests must not write over the user's settings.
        if !cfg!(test)
            && let Err(e) = capture_keys::save(action, keys.as_ref())
        {
            self.key_note = Some(format!("The keys work now, but could not be saved: {e}"));
        }
        self.replay_note = None;
    }

    /// A key pressed while a shortcut is being chosen.
    fn choose_key(&mut self, k: &KeyEvent) {
        let Some(action) = self.rebinding else { return };
        if !k.pressed || k.repeat {
            return;
        }
        let m = k.modifiers;
        let alone = !(m.ctrl || m.alt || m.shift || m.logo);
        match k.key {
            Key::Escape if alone => {
                self.rebinding = None;
                self.key_note = None;
                self.register_keys();
            }
            Key::Delete | Key::Backspace if alone => self.set_keys(action, None),
            _ => {
                // A modifier on its own is the beginning of something.
                let Some(keys) = hotkeys::pressed(k) else { return };
                if !hotkeys::fit_for_anywhere(&keys) {
                    self.key_note = Some("Hold Ctrl, Alt or Win with it, or use a function key.".into());
                } else if let Some(other) = Action::ALL.into_iter().find(|a| *a != action && self.keys[a.index()].as_ref() == Some(&keys)) {
                    self.key_note = Some(format!("Those are already the keys to: {}.", other.label().to_lowercase()));
                } else {
                    self.set_keys(action, Some(keys));
                }
            }
        }
    }

    /// Begins the background recording as it is now asked for, or begins it
    /// again; or ends it, with no minutes asked for. Only the app that sits
    /// in the tray keeps one, not a copy started to take one picture.
    fn keep_replay(&mut self) {
        self.replay = None;
        self.replay_note = None;
        self.replaying = self.choices.replay;
        let asked = self.replaying;
        if asked.minutes == 0 || !self.pane || !self.register_hotkey || !capture::can_replay() {
            return;
        }
        self.displays = capture::displays();
        // The one chosen, if it is still there; all of them; or the one NeoCap is on.
        let which: Vec<u32> = match asked.on {
            -1 => self.displays.iter().map(|d| d.0).collect(),
            n if n > 0 && self.displays.iter().any(|d| d.0 == n as u32 - 1) => vec![n as u32 - 1],
            _ => vec![],
        };
        let options = Options { microphone: asked.microphone, input: self.choices.input.clone(), output_sound: asked.output_sound, output: self.choices.output.clone(), scale: self.scale, ..Default::default() };
        match capture::Replay::start(asked.minutes, &which, self.here(), &options) {
            Ok(replay) => self.replay = Some(replay),
            Err(e) => self.replay_note = Some(e),
        }
    }

    /// Begins the background recording once the app is up; and begins it
    /// again if it has ended, as it does when the screen is locked or a
    /// display is unplugged, or if it is not what is now asked for.
    pub(crate) fn check_replay(&mut self) {
        let going = match &mut self.replay {
            Some(replay) => replay.running() && self.choices.replay.minutes > 0,
            None => self.choices.replay.minutes == 0,
        };
        if !going || self.replaying != self.choices.replay {
            self.keep_replay();
        }
    }

    fn save_replay(&mut self) {
        let Some(replay) = &self.replay else {
            // Asked for by a key, with the pane out of sight: said where it will be seen.
            let why = "Background recording is off, so there is nothing to save. It is turned on in NeoCap's pane.";
            self.replay_note = Some(why.into());
            if !cfg!(test) {
                neo_desktop::notify::Notification::new("Nothing to save", why).send();
            }
            return;
        };
        let kept = replay.pieces();
        let several = kept.len() > 1;
        let when = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S").to_string();
        self.replay_note = Some("Saving…".into());
        // Each display's as a movie of its own.
        for (display, pieces, about, sounds) in kept {
            let name = if several { format!("Neo Replay {when}, display {}.mp4", display + 1) } else { format!("Neo Replay {when}.mp4") };
            let path = self.dir.join(name);
            let save = move || capture::save_replay(&pieces, about, &sounds, &path);
            match self.proxy.clone() {
                Some(proxy) => drop(std::thread::spawn(move || proxy.send(Msg::ReplaySaved(save())))),
                None => self.apply_to_pane(Msg::ReplaySaved(save())),
            }
        }
    }

    fn replay_saved(&mut self, saved: Result<capture::Saved, String>) {
        match saved {
            Ok(saved) => {
                let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.say("replay-saved", serde_json::json!({ "path": saved.path.display().to_string(), "seconds": saved.length.as_secs_f64(), "bytes": saved.bytes }));
                self.replay_note = Some(format!("Saved the last {} as {name}.", clock(saved.length)));
                if self.up {
                    self.refresh_library();
                }
                // Said by NeoShell, as a recording is; whatever else NeoCap is doing goes on.
                if !cfg!(test) {
                    neo_desktop::notify::Notification::new("Replay saved", name).reveal(&saved.path).open(&saved.path).send();
                }
            }
            Err(e) => {
                if !cfg!(test) {
                    neo_desktop::notify::Notification::new("The replay could not be saved", e.clone()).send();
                }
                self.replay_note = Some(e);
            }
        }
    }

    /// The player's volume as it should now be.
    fn apply_volume(&mut self) {
        let volume = if self.muted { 0.0 } else { self.volume };
        if let Some(player) = self.watching.as_mut().and_then(|w| w.player.as_mut()) {
            player.set_volume(volume);
        }
    }

    /// Does something with the player, if there is one, and looks at it again.
    fn with_player(&mut self, act: impl FnOnce(&mut Watching)) {
        if let Some(watching) = &mut self.watching {
            act(watching);
            watching.sync();
        }
    }

    /// The messages that are the pane's own.
    pub(crate) fn apply_to_pane(&mut self, m: Msg) {
        match m {
            // The choices have taken these in already.
            Msg::ReplayMinutes(minutes) => {
                settings::keep(|f| f.set(&["background-recording-minutes"], minutes as f64));
                self.check_replay();
            }
            Msg::ReplayOn(display) => {
                settings::keep(|f| f.set(&["background-recording-display"], display as f64));
                self.check_replay();
                self.quiet_until = Some(frp::now() + NUMBERING);
                // Each display chosen says which it is: its number, on it, for a moment.
                let by = self.scale.max(1.0);
                let chosen: Vec<(u32, Rect)> = self
                    .displays
                    .iter()
                    .filter(|d| display == -1 || d.0 as i32 + 1 == display)
                    .map(|(n, (x, y, w, h))| (n + 1, Rect::new(*x as f32 / by, *y as f32 / by, *w as f32 / by, *h as f32 / by)))
                    .collect();
                if !cfg!(test) {
                    identify::show(&chosen);
                }
            }
            Msg::ReplayOutputSound(_) | Msg::ReplayMicrophone(_) => {
                let asked = self.choices.replay;
                settings::keep(|f| {
                    f.set(&["background-recording-computer-sound"], asked.output_sound);
                    f.set(&["background-recording-microphone"], asked.microphone);
                });
                self.check_replay();
            }
            Msg::ReplayCheck => self.check_replay(),
            Msg::SaveReplay => self.save_replay(),
            Msg::ReplaySaved(saved) => self.replay_saved(saved),
            Msg::Pressed(id) => {
                if id == Self::more_key().id() {
                    self.apply(Msg::PickMore);
                } else if let Some(action) = self.bound.iter().find(|(_, key)| key.id() == id).map(|(action, _)| *action) {
                    self.apply(match action {
                        Action::Open => Msg::Hotkey,
                        Action::Screenshot => Msg::ScreenshotHotkey,
                        Action::SaveReplay => Msg::SaveReplay,
                    });
                }
            }
            Msg::Show(page) => {
                self.page = page;
                self.key_note = None;
                if self.rebinding.take().is_some() {
                    self.register_keys();
                }
            }
            Msg::Rebind(action) => {
                self.rebinding = action;
                self.key_note = None;
                self.register_keys();
            }
            Msg::Captured(k) => self.choose_key(&k),
            Msg::ResetKeys => {
                self.rebinding = None;
                // Each cleared first, so none is refused for what another still has.
                self.keys = [None, None, None];
                self.register_keys();
                for action in Action::ALL {
                    self.set_keys(action, Some(action.default_keys()));
                }
            }
            // Word of a slide that has since turned is stale.
            Msg::Slid if self.slide.over(frp::now()) => {
                if self.slide.leaving() {
                    self.shown = false;
                }
                self.slide = Slide::OUT;
            }
            Msg::Focus(focused) => {
                let had = std::mem::replace(&mut self.has_focus, focused);
                // Gone to something else: the pane gets out of its way.
                if had && !focused && self.up && self.quiet_until.is_none_or(|until| frp::now() >= until) {
                    self.shown = false;
                }
            }
            // A click on the dimmed screen puts away what is on top.
            Msg::Outside => {
                if self.watching.take().is_none() {
                    self.put_away();
                }
            }
            Msg::Library => self.refresh_library(),
            Msg::Looked(path, bytes, look) => {
                self.looking.remove(&path);
                let seen = look.map(|l| (neo::Image::new(library::THUMB.0, library::THUMB.1, l.picture), l.seconds));
                self.looks.insert(path, (bytes, seen));
            }
            Msg::Watch(path) => {
                if self.watching.as_ref().is_none_or(|w| w.path != path) {
                    // One at a time: the last stops before the next begins.
                    self.watching = None;
                    self.watching = Some(Watching::open(path, if self.muted { 0.0 } else { self.volume }));
                }
            }
            // The programs playing a recording would otherwise carry on.
            Msg::Unwatch | Msg::Exiting => self.watching = None,
            Msg::Toggle => self.with_player(Watching::toggle),
            Msg::Seek(to) => self.with_player(|w| w.seek(to as f64)),
            Msg::Skip(by) => self.with_player(|w| w.seek((w.position + by).min(w.duration))),
            Msg::Volume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                self.muted = false;
                self.apply_volume();
            }
            Msg::Mute => {
                self.muted = !self.muted;
                self.apply_volume();
            }
            Msg::PlayerTick => self.with_player(|_| {}),
            Msg::ShowFile(path) => {
                if !cfg!(test) {
                    let _ = neo_desktop::fs::reveal(&path);
                }
            }
            Msg::OpenFolder => {
                if !cfg!(test) {
                    let _ = neo_desktop::fs::reveal(&self.dir);
                }
            }
            _ => {}
        }
    }
}
