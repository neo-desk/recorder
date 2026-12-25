//! NeoCap's pane: it slides in from the left of the screen, over everything,
//! with what records at the top, the recordings below, and a player beside
//! it for watching one of them.

use std::path::PathBuf;

use neo::frp::Time;
use neo::prelude::*;
use neo::{Color, Cx, CursorIcon, DrawCx, Event, EventCx, Image, Key, Limits, Point, PointerButton, Rect, Size, Status, Widget};
use neo_desktop::capture_keys::Action;
use neo_desktop::fs::human_size;
use neo_desktop::ui::notice;
use neo_video::{Player, Screen};

use crate::audio::{self, Side};
use crate::{Intent, Mode, Msg, Phase, Recorder, capture, clock, library, media, mode_switch};

/// How wide the pane is.
pub const PANE_W: f32 = 420.0;
/// What is left between the player and the pane and the screen's edges.
const GAP: f32 = 40.0;
/// The player's height beyond its picture: the title above and the controls below.
const CHROME: f32 = 112.0;
/// The player is no wider than this, however large the screen.
const WIDEST: f32 = 1280.0;
/// How dark the rest of the screen goes behind the pane.
const DIM: f32 = 0.45;
/// How far the arrow keys skip in the player, in seconds.
pub const SKIP: f64 = 5.0;

/// Part of the desktop in the units windows are placed in, from the
/// screen's own pixels.
pub fn logical(r: Rect, scale: f32) -> Rect {
    let by = scale.max(1.0);
    Rect::new(r.x / by, r.y / by, r.w / by, r.h / by)
}

/// How long the pane takes to slide in or out, in seconds.
pub const SLIDE: Time = 0.2;
/// How long the pane is held off the screen first, while its window is put
/// up: on Windows a window is some 150 ms from being asked for to being
/// seen, and without this the slide is half over by then.
pub const HOLD: Time = if cfg!(windows) { 0.12 } else { 0.0 };

/// What the pane is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    Settings,
}

/// The pane coming out or going away: how far out it is, as a function of
/// the network's time. Turned part way, it goes back from where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    from: f32,
    to: f32,
    since: Time,
    /// How long it stays put first.
    hold: Time,
}

impl Slide {
    /// Out, and still.
    pub const OUT: Slide = Slide { from: 1.0, to: 1.0, since: 0.0, hold: 0.0 };
    /// Off the screen, and still.
    pub const AWAY: Slide = Slide { from: 0.0, to: 0.0, since: 0.0, hold: 0.0 };

    /// How far out it is at `now`, from 0 to 1: fast at first, and easing to a stop.
    pub fn at(&self, now: Time) -> f32 {
        let gone = ((now - self.since - self.hold) / SLIDE).clamp(0.0, 1.0) as f32;
        self.from + (self.to - self.from) * (1.0 - (1.0 - gone).powi(3))
    }

    /// The same, set going at `now` toward all the way out (1) or away (0).
    pub fn turned(self, to: f32, now: Time, hold: Time) -> Slide {
        Slide { from: self.at(now), to, since: now, hold }
    }

    /// Nothing is moving, or will without being asked.
    pub fn still(&self) -> bool {
        self.from == self.to
    }

    pub fn leaving(&self) -> bool {
        self.to < self.from
    }

    /// Whether it has got to where it was going. (A timer set for just then may be a hair early.)
    pub fn over(&self, now: Time) -> bool {
        now - self.since >= self.hold + SLIDE - 0.002
    }
}

/// The recording being watched in the pane's player.
pub struct Watching {
    pub path: PathBuf,
    pub player: Option<Player>,
    pub frame: Option<Image>,
    /// Why it cannot be played.
    pub error: Option<String>,
    /// Copies of the player's clock, refreshed on every tick.
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
}

impl Watching {
    /// Opens `path` and plays it.
    pub fn open(path: PathBuf, volume: f32) -> Self {
        let mut watching = Self { path, player: None, frame: None, error: None, position: 0.0, duration: 0.0, playing: false };
        match Player::open(&watching.path) {
            Ok(mut player) => {
                player.set_volume(volume);
                player.set_playing(true);
                watching.player = Some(player);
            }
            Err(e) => watching.error = Some(e),
        }
        watching.sync();
        watching
    }

    /// Takes the player's newest picture and its clock.
    pub fn sync(&mut self) {
        let Some(player) = &mut self.player else { return };
        if let neo_video::Status::Failed(why) = player.status() {
            self.error = Some(why);
            self.player = None;
            self.playing = false;
            return;
        }
        if let Some(next) = player.frame(self.frame.as_ref()) {
            self.frame = Some(next);
        }
        self.position = player.position();
        self.duration = player.duration().unwrap_or(0.0);
        self.playing = player.playing();
    }

    pub fn toggle(&mut self) {
        let Some(player) = &mut self.player else { return };
        let play = !player.playing();
        // Played from the end, it starts again from the beginning.
        if play && player.duration().is_some_and(|d| player.position() >= d - 0.05) {
            player.seek(0.0);
        }
        player.set_playing(play);
    }

    pub fn seek(&mut self, to: f64) {
        if let Some(player) = &mut self.player {
            player.seek(to.max(0.0));
        }
    }

    /// Width over height of the picture, as it is shown.
    fn aspect(&self) -> f32 {
        let turned = self.player.as_ref().is_some_and(|p| p.turns() % 2 == 1);
        self.frame.as_ref().map_or(16.0 / 9.0, |f| {
            let (w, h) = (f.width().max(1) as f32, f.height().max(1) as f32);
            if turned { h / w } else { w / h }
        })
    }
}

/// Where the player goes on a screen of `size`, for a picture of `aspect`.
fn player_place(size: Size, aspect: f32) -> Rect {
    let room = Rect::new(PANE_W + GAP, GAP, (size.w - PANE_W - GAP * 2.0).max(240.0), (size.h - GAP * 2.0).max(CHROME + 100.0));
    let w = room.w.min(WIDEST).min((room.h - CHROME) * aspect).max(240.0);
    let h = w / aspect + CHROME;
    Rect::new((room.x + (room.w - w) * 0.5).round(), (room.y + (room.h - h) * 0.5).round(), w.round(), h.round())
}

/// The whole of the screen while the pane is up: dimmed, with the pane on
/// the left and the player, if a recording is being watched, beside it.
/// The window does not move as the pane slides, so that nothing strays on
/// to a display to the left.
struct Overlay {
    /// The pane, and then the player if there is one.
    children: Vec<Element<Msg>>,
    /// How far out the pane is, from 0 to 1.
    out: f32,
    /// The shape of the video being watched.
    aspect: f32,
    /// A shortcut is being chosen: every key press is it.
    choosing: bool,
    /// Where the pane and the player were put.
    pane: Rect,
    player: Option<Rect>,
}

impl Widget<Msg> for Overlay {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn children_mut(&mut self) -> &mut [Element<Msg>] {
        &mut self.children
    }

    fn layout(&mut self, cx: &mut Cx, limits: Limits) -> Size {
        let size = limits.max;
        self.pane = Rect::new(0.0, 0.0, PANE_W.min(size.w), size.h);
        self.player = (self.children.len() > 1).then(|| player_place(size, self.aspect));
        let places = [Some(self.pane), self.player];
        for (child, place) in self.children.iter_mut().zip(places) {
            if let Some(place) = place {
                child.layout(cx, Limits::tight(Size::new(place.w, place.h)));
                child.set_position(Point::new(place.x, place.y));
            }
        }
        size
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        let palette = cx.theme().palette();
        // Solid whatever the glass setting: the window behind it is clear.
        let (surface, line) = (palette.surface.with_alpha(1.0), palette.line);
        cx.scene.fill(b, 0.0, Color::BLACK.with_alpha(DIM * self.out), None);
        if let (Some(at), Some(player)) = (self.player, self.children.get(1)) {
            cx.scene.push_layer();
            cx.scene.fill(Rect::new(b.x + at.x, b.y + at.y, at.w, at.h), 14.0, surface, Some((1.0, line)));
            player.draw(cx);
        }
        cx.scene.push_layer();
        cx.scene.push_offset(Point::new((self.out - 1.0) * self.pane.w, 0.0));
        cx.scene.fill(Rect::new(b.x, b.y, self.pane.w, b.h), 0.0, surface, None);
        cx.scene.fill(Rect::new(b.x + self.pane.w - 1.0, b.y, 1.0, b.h), 0.0, line, None);
        if let Some(pane) = self.children.first() {
            pane.draw(cx);
        }
        cx.scene.pop_offset();
    }

    fn event(&mut self, cx: &mut EventCx<Msg>, event: &Event) -> Status {
        if let Event::Key(k) = event {
            if self.choosing {
                cx.emit(Msg::Captured(k.clone()));
                return Status::Captured;
            }
            // The player's keys, before a button that has the keyboard takes them.
            if self.player.is_some() && k.pressed && !k.modifiers.ctrl && !k.modifiers.alt && !k.modifiers.logo {
                let said = match &k.key {
                    Key::Space => Some(Msg::Toggle),
                    Key::Left => Some(Msg::Skip(-SKIP)),
                    Key::Right => Some(Msg::Skip(SKIP)),
                    Key::Character(c) if c == "m" => Some(Msg::Mute),
                    _ => None,
                };
                if let Some(message) = said {
                    cx.emit(message);
                    return Status::Captured;
                }
            }
        }
        let status = Element::event_children(&mut self.children, cx, event);
        if let Event::PointerPressed { pos, button } = event {
            let b = cx.bounds();
            let within = |r: Rect| Rect::new(b.x + r.x, b.y + r.y, r.w, r.h).contains(*pos);
            // A click on the dimmed screen puts away what is on top of it.
            if status == Status::Ignored && *button == PointerButton::Primary && !within(self.pane) && !self.player.is_some_and(within) {
                cx.emit(Msg::Outside);
            }
            return Status::Captured;
        }
        if let Event::PointerMoved { pos } = event
            && status == Status::Ignored
            && !cx.bounds().contains(*pos)
        {
            cx.set_cursor(CursorIcon::Default);
        }
        status
    }
}

/// A switch with what it is for beside it.
fn switch(title: &str, note: String, on: bool, f: fn(bool) -> Msg) -> Element<Msg> {
    let mut label = column().spacing(1.0).width(Length::Fill).push(text(title));
    if !note.is_empty() {
        label = label.push(text(note).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill));
    }
    row().spacing(12.0).align(Align::Center).width(Length::Fill).push(label).push(toggle(on, f)).into()
}

fn heading(title: &str) -> Element<Msg> {
    text(title).role(TextRole::Strong).into()
}

fn small_button(label: &str, message: Msg) -> Button<Msg> {
    Button::new(text(label).role(TextRole::Caption)).kind(ButtonKind::Ghost).padding([10.0, 5.0]).on_press(message)
}

fn minutes(n: u32) -> String {
    if n == 1 { "minute".to_owned() } else { format!("{n} minutes") }
}

impl Recorder {
    /// The pane and what is beside it.
    pub(crate) fn pane_view(&self, out: f32) -> Element<Msg> {
        let pane = match self.page {
            Page::Main => self.main_page(),
            Page::Settings => self.settings_page(),
        };
        let mut children = vec![pane];
        let mut aspect = 16.0 / 9.0;
        if let Some(watching) = &self.watching {
            aspect = watching.aspect();
            children.push(self.player_view(watching));
        }
        let overlay = Element::new(Overlay { children, out, aspect, choosing: self.rebinding.is_some(), pane: Rect::ZERO, player: None });
        // The same shape with a menu of devices or without, so that nothing in the pane starts afresh.
        let mut layers = stack().width(Length::Fill).height(Length::Fill).push(overlay);
        if let Some(menu) = self.device_menu() {
            layers = layers.push(menu);
        }
        layers.into()
    }

    fn main_page(&self) -> Element<Msg> {
        let header = row()
            .spacing(8.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(icon(icons::VIDEO).size(20.0).tone(Tone::Accent))
            .push(text("NeoCap").role(TextRole::Title))
            .push(Space::fill_x())
            .push(icon_button(icons::SETTINGS, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Show(Page::Settings)))
            .push(icon_button(icons::X, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Hide));
        let mut col = column().spacing(12.0).width(Length::Fill).height(Length::Fill).padding(18.0).push(header);
        if !self.permitted {
            col = col.push(
                container(row().spacing(10.0).align(Align::Center).width(Length::Fill).push(container(notice(Tone::Warn, "This app is not allowed to record the screen yet.")).width(Length::Fill)).push(button("Allow…").on_press(Msg::AskPermission)))
                    .surface(Surface::Well)
                    .padding([14.0, 10.0])
                    .width(Length::Fill),
            );
        }
        if let Some(news) = self.news() {
            col = col.push(news);
        }
        col = col.push(container(mode_switch(self.mode)).width(Length::Fill).align_x(Align::Center));
        if self.mode == Mode::Window {
            col = col.push(container(self.window_list()).surface(Surface::Well).width(Length::Fill).height(150.0));
        }
        let ready = self.mode != Mode::Window || self.selected.is_some_and(|id| self.windows.iter().any(|w| w.id == id));
        let act = |glyph, label: &str, chosen: bool, message: Msg| -> Element<Msg> {
            let content = row().spacing(8.0).align(Align::Center).push(icon(glyph).size(16.0)).push(text(label).role(TextRole::Strong));
            let mut b = Button::new(content).width(Length::Fill).align_x(Align::Center).padding([12.0, 10.0]).on_press_maybe(ready.then_some(message));
            if chosen {
                b = b.kind(ButtonKind::Accent);
            }
            b.into()
        };
        col = col.push(row().spacing(10.0).width(Length::Fill).push(act(icons::VIDEO, "Record", self.intent == Intent::Record, Msg::Record)).push(act(icons::CAMERA, "Screenshot", self.intent == Intent::Screenshot, Msg::Screenshot)));
        if capture::MICROPHONE {
            col = col.push(self.sound_switch("Record microphone", self.choices.microphone, Msg::Microphone, Side::Input));
        }
        if audio::OUTPUT {
            col = col.push(self.sound_switch("Record computer sound", self.choices.output_sound, Msg::OutputSound, Side::Output));
        }
        if capture::can_replay() {
            col = col.push(self.replay_card());
        }
        col = col.push(row().align(Align::Center).width(Length::Fill).push(heading("Recent recordings")).push(Space::fill_x()).push(small_button("Open folder", Msg::OpenFolder)));
        col = col.push(self.recordings());
        let hint = self.hint();
        if !hint.is_empty() {
            col = col.push(text(hint).role(TextRole::Caption).tone(Tone::Faint).width(Length::Fill));
        }
        col.into()
    }

    /// A sound to record, with the device it is taken from where one can be chosen.
    fn sound_switch(&self, title: &str, on: bool, f: fn(bool) -> Msg, side: Side) -> Element<Msg> {
        let gif = self.choices.gif;
        let mut label = column().spacing(1.0).width(Length::Fill).push(text(title));
        if gif {
            label = label.push(text("GIFs have no sound.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill));
        }
        let mut line = row().spacing(12.0).align(Align::Center).width(Length::Fill).push(label);
        if audio::CHOOSE {
            line = line.push(self.device_field(side));
        }
        line.push(toggle(on && !gif, f)).into()
    }

    /// What has just happened, when NeoShell has not been there to say it.
    fn news(&self) -> Option<Element<Msg>> {
        let card = |content: Element<Msg>| -> Element<Msg> { container(content).surface(Surface::Well).padding([14.0, 10.0]).width(Length::Fill).into() };
        match &self.phase {
            Phase::Saving => Some(card(text(if self.choices.gif { "Saving… Making a GIF of a long recording takes a while." } else { "Saving…" }).width(Length::Fill).into())),
            Phase::Done(saved) => {
                let name = saved.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                // A screenshot has no length.
                let picture = saved.length.is_zero();
                let detail = match &self.copied {
                    Some(Ok(())) => format!("{} · copied to the clipboard", human_size(saved.bytes)),
                    Some(Err(e)) => format!("{} · not copied to the clipboard: {e}", human_size(saved.bytes)),
                    None if picture => human_size(saved.bytes),
                    None => format!("{} · {}", clock(saved.length), human_size(saved.bytes)),
                };
                let actions = row()
                    .spacing(8.0)
                    .push(small_button(if picture { "Open" } else { "Play" }, if picture { Msg::Open } else { Msg::Watch(saved.path.clone()) }))
                    .push(small_button("Show in folder", Msg::Reveal))
                    .push(small_button("Done", Msg::Reset));
                Some(card(column().spacing(6.0).width(Length::Fill).push(text(name).role(TextRole::Strong).width(Length::Fill)).push(text(detail).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).push(actions).into()))
            }
            Phase::Failed(e) => Some(card(row().spacing(10.0).align(Align::Center).width(Length::Fill).push(container(notice(Tone::Warn, e.clone())).width(Length::Fill)).push(small_button("OK", Msg::Reset)).into())),
            _ => None,
        }
    }

    fn replay_card(&self) -> Element<Msg> {
        let key = self.key_name(Action::SaveReplay);
        let taken = self.taken.contains(&Action::SaveReplay);
        let note = match (&self.replay_note, self.choices.replay.minutes) {
            (Some(note), _) => note.clone(),
            (None, 0) => "Keeps the last few minutes of the screen, to save when something has just happened.".into(),
            (None, _) if self.replay.is_none() => "Starting…".into(),
            (None, n) => match &key {
                Some(key) if taken => format!("The last {} is kept ready. Another program has {key}: choose other keys in Settings.", minutes(n)),
                Some(key) => format!("The last {} is kept ready. {key} saves it, from anywhere.", minutes(n)),
                None => format!("The last {} is kept ready. Give it a shortcut in Settings to save it from anywhere.", minutes(n)),
            },
        };
        let chosen = capture::REPLAY_MINUTES.iter().position(|m| *m == self.choices.replay.minutes).map_or(0, |i| i + 1);
        let choose = segmented(["Off", "1 min", "5", "10", "20"], Some(chosen), |i| Msg::ReplayMinutes(if i == 0 { 0 } else { capture::REPLAY_MINUTES[(i - 1).min(3)] }));
        let mut line = row().spacing(10.0).align(Align::Center).width(Length::Fill).push(choose).push(Space::fill_x());
        if self.replay.is_some() {
            line = line.push(Button::new(text("Save now").role(TextRole::Caption)).kind(ButtonKind::Accent).padding([10.0, 5.0]).on_press(Msg::SaveReplay));
        }
        let card = column().spacing(8.0).width(Length::Fill).push(heading("Instant replay")).push(text(note).role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill)).push(line);
        container(card).surface(Surface::Well).padding([14.0, 12.0]).width(Length::Fill).into()
    }

    /// The recordings there are, newest first.
    fn recordings(&self) -> Element<Msg> {
        if self.clips.is_empty() {
            let col = column().spacing(8.0).align(Align::Center).push(icon(icons::FILM).size(30.0).tone(Tone::Faint)).push(text("Nothing recorded yet.").role(TextRole::Caption).tone(Tone::Muted));
            return container(col).width(Length::Fill).height(Length::Fill).center().into();
        }
        let now = chrono::Local::now().naive_local();
        let mut list = column().spacing(2.0).width(Length::Fill).padding([0.0, 10.0, 0.0, 0.0]);
        for clip in &self.clips {
            let look = self.looks.get(&clip.path).and_then(|(_, look)| look.as_ref());
            let (what, when) = library::title(&clip.path, now);
            let size = human_size(clip.bytes);
            let detail = look.map_or_else(|| size.clone(), |(_, seconds)| format!("{} · {size}", clock(std::time::Duration::from_secs_f64(seconds.max(0.0)))));
            let thumb: Element<Msg> = match look {
                Some((image, _)) => picture(image).width(128.0).height(72.0).into(),
                None => container(icon(icons::FILM).size(22.0).tone(Tone::Faint)).width(128.0).height(72.0).center().surface(Surface::Well).into(),
            };
            let mut label = column().spacing(2.0).width(Length::Fill).push(text(what).role(TextRole::Strong).no_wrap());
            if !when.is_empty() {
                label = label.push(text(when).role(TextRole::Caption).tone(Tone::Muted).no_wrap());
            }
            label = label.push(text(detail).role(TextRole::Caption).tone(Tone::Faint).no_wrap());
            let content = row().spacing(12.0).align(Align::Center).width(Length::Fill).push(thumb).push(label);
            let watched = self.watching.as_ref().is_some_and(|w| w.path == clip.path);
            list = list.push(Button::new(content).kind(ButtonKind::Ghost).selected(watched).padding([8.0, 6.0]).width(Length::Fill).align_x(Align::Start).on_press(Msg::Watch(clip.path.clone())));
        }
        scrollable(list).height(Length::Fill).into()
    }

    /// The shortcuts in a line, for the foot of the pane.
    fn hint(&self) -> String {
        if let Some(e) = &self.hotkey_error {
            return format!("Shortcuts are unavailable: {e}");
        }
        let mut said: Vec<String> = vec![];
        if self.hotkeys.is_some() {
            if let Some(key) = self.key_name(Action::Open) {
                said.push(format!("{key} opens and closes this, and stops a recording."));
            }
            if let Some(key) = self.key_name(Action::Screenshot) {
                said.push(if capture::can_pick() { format!("{key} takes a screenshot of an area you drag out.") } else { format!("{key} takes a screenshot.") });
            }
        }
        said.extend(capture::how_recorded());
        said.join(" ")
    }

    fn settings_page(&self) -> Element<Msg> {
        let header = row()
            .spacing(8.0)
            .align(Align::Center)
            .width(Length::Fill)
            .push(icon_button(icons::ARROW_LEFT, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Show(Page::Main)))
            .push(text("Settings").role(TextRole::Title))
            .push(Space::fill_x())
            .push(icon_button(icons::X, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Hide));
        let mut col = column().spacing(12.0).width(Length::Fill).padding([0.0, 14.0, 0.0, 0.0]).push(heading("Keyboard shortcuts"));
        for action in Action::ALL {
            let choosing = self.rebinding == Some(action);
            let keys = if choosing { "Press keys…".to_owned() } else { self.key_name(action).unwrap_or_else(|| "Off".into()) };
            let chip = Button::new(text(keys).mono().role(TextRole::Strong).no_wrap()).selected(choosing).padding([10.0, 6.0]).on_press(Msg::Rebind((!choosing).then_some(action)));
            let mut label = column().spacing(1.0).width(Length::Fill).push(text(action.label()).width(Length::Fill));
            if self.taken.contains(&action) {
                label = label.push(text("Another program has these keys.").role(TextRole::Caption).tone(Tone::Warn));
            }
            col = col.push(row().spacing(12.0).align(Align::Center).width(Length::Fill).push(label).push(chip));
        }
        if let Some(why) = &self.key_note {
            col = col.push(container(notice(Tone::Warn, why.clone())).width(Length::Fill));
        }
        col = col
            .push(text("Click one, then press the new keys. Esc keeps the old ones and Delete turns it off. They work from anywhere while NeoCap is running.").role(TextRole::Caption).tone(Tone::Muted).width(Length::Fill))
            .push(small_button("Use the usual keys", Msg::ResetKeys))
            .push(Divider::horizontal());
        if capture::can_replay() {
            col = col.push(heading("Instant replay"));
            // Which display, where there is more than one: one of them, or each as a movie of its own.
            if self.displays.len() > 1 {
                let many = self.displays.len();
                let names: Vec<String> = (1..=many).map(|n| format!("Display {n}")).chain(std::iter::once(if many == 2 { "Both".to_owned() } else { "All".to_owned() })).collect();
                // Never chosen: the one being kept, which is the one NeoCap is on.
                let chosen = match self.choices.replay.on {
                    -1 => Some(many),
                    n if n > 0 => Some((n as usize - 1).min(many - 1)),
                    _ => None,
                };
                col = col.push(segmented(names, chosen, move |i| Msg::ReplayOn(if i >= many { -1 } else { i as i32 + 1 })));
            }
            // Its own sounds, apart from a recording's.
            if audio::OUTPUT {
                col = col.push(switch("Keeps computer sound", String::new(), self.choices.replay.output_sound, Msg::ReplayOutputSound));
            }
            if capture::MICROPHONE {
                col = col.push(switch("Keeps the microphone", String::new(), self.choices.replay.microphone, Msg::ReplayMicrophone));
            }
            col = col.push(Divider::horizontal());
        }
        col = col.push(heading("Recording")).push(switch("Save as GIF", format!("{} frames a second, up to {} pixels wide.", media::GIF_FPS, media::GIF_MAX_WIDTH), self.choices.gif, Msg::Gif));
        if cfg!(target_os = "macos") {
            col = col.push(switch("Show mouse clicks", String::new(), self.choices.show_clicks, Msg::ShowClicks));
        }
        col = col.push(Divider::horizontal()).push(heading("General")).push(switch("Launch at startup", "Starts in the tray, so the shortcuts are always ready.".into(), self.choices.autostart, Msg::Autostart));
        if let Some(e) = &self.autostart_error {
            col = col.push(container(notice(Tone::Warn, e.clone())).width(Length::Fill));
        }
        column().spacing(14.0).width(Length::Fill).height(Length::Fill).padding(18.0).push(header).push(scrollable(col).height(Length::Fill)).into()
    }

    fn player_view(&self, watching: &Watching) -> Element<Msg> {
        let now = chrono::Local::now().naive_local();
        let (what, when) = library::title(&watching.path, now);
        let name = watching.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let title = if when.is_empty() { what } else { format!("{what} · {when}") };
        let header = row()
            .spacing(8.0)
            .align(Align::Center)
            .width(Length::Fill)
            .padding([14.0, 8.0])
            .push(column().spacing(1.0).width(Length::Fill).push(text(title).role(TextRole::Strong).no_wrap()).push(text(name).role(TextRole::Caption).tone(Tone::Muted).no_wrap()))
            .push(small_button("Show in folder", Msg::ShowFile(watching.path.clone())))
            .push(icon_button(icons::X, 34.0).kind(ButtonKind::Ghost).on_press(Msg::Unwatch));
        let body: Element<Msg> = match (&watching.error, &watching.player) {
            (None, Some(player)) => Element::new(Screen::new(watching.frame.clone(), player.turns(), Msg::Toggle)),
            (error, _) => container(text(error.clone().unwrap_or_default()).tone(Tone::Muted).align(Align::Center)).width(Length::Fill).height(Length::Fill).center().into(),
        };
        let ready = watching.player.is_some();
        let silent = self.muted || self.volume <= 0.0;
        let at = |seconds: f64| clock(std::time::Duration::from_secs_f64(seconds.max(0.0)));
        let controls = row()
            .spacing(10.0)
            .align(Align::Center)
            .width(Length::Fill)
            .padding([14.0, 8.0])
            .push(icon_button(if watching.playing { icons::PAUSE } else { icons::PLAY }, 38.0).kind(ButtonKind::Accent).on_press_maybe(ready.then_some(Msg::Toggle)))
            .push(text(at(watching.position)).mono().role(TextRole::Caption).align(Align::End).width(44.0))
            .push(slider(0.0..=(watching.duration.max(0.1) as f32), watching.position as f32, Msg::Seek))
            .push(text(at(watching.duration)).mono().role(TextRole::Caption).tone(Tone::Muted).width(44.0))
            .push(icon_button(if silent { icons::VOLUME_X } else if self.volume < 0.5 { icons::VOLUME_1 } else { icons::VOLUME_2 }, 34.0).kind(ButtonKind::Ghost).on_press_maybe(ready.then_some(Msg::Mute)))
            .push(container(slider(0.0..=1.0, if self.muted { 0.0 } else { self.volume }, Msg::Volume)).width(90.0));
        column().width(Length::Fill).height(Length::Fill).push(header).push(body).push(controls).into()
    }
}

/// The display the pointer is on, in physical pixels: where the pane comes
/// out. `None` where the system does not say, and then it is the display
/// NeoCap's window is on.
#[cfg(windows)]
pub fn display_under_pointer() -> Option<Rect> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    // SAFETY: both structures are written in full by the calls that are
    // given them, and are read only when those say they succeeded.
    unsafe {
        let mut at = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut at) == 0 {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return None;
        }
        let r = info.rcMonitor;
        Some(Rect::new(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32))
    }
}

#[cfg(not(windows))]
pub fn display_under_pointer() -> Option<Rect> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_fits_beside_the_pane() {
        let screen = Size::new(1920.0, 1080.0);
        let at = player_place(screen, 16.0 / 9.0);
        assert!(at.x >= PANE_W + GAP && at.right() <= screen.w - GAP + 1.0, "{at:?}");
        assert!(at.y >= GAP - 1.0 && at.bottom() <= screen.h - GAP + 1.0, "{at:?}");
        assert!((at.w / (at.h - CHROME) - 16.0 / 9.0).abs() < 0.02, "the picture keeps its shape: {at:?}");
        // A tall recording, of a display stood on end, is bounded by the height.
        let tall = player_place(screen, 9.0 / 16.0);
        assert!(tall.h <= screen.h - GAP * 2.0 + 1.0 && tall.w < at.w, "{tall:?}");
    }
}
