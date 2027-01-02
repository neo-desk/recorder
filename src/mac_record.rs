//! Recording on macOS with the computer's own sound.
//!
//! The system's `screencapture`, which does the recording otherwise, cannot
//! take what the computer is playing. With that wanted, NeoCap takes the
//! picture and the sound itself, from ScreenCaptureKit, which has the sound
//! from macOS 13 on, under the same permission as the picture. The
//! microphone is mixed in, and all of it written to one movie. So is any
//! microphone but the default one, which is all `screencapture` can take. The part
//! that speaks to the system is in `mac_record.m`.

use std::ffi::{CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::capture::{Options, Target};
use crate::mix::{CHANNELS, Mixer, RATE};
use crate::sound::Source;

type HeardFn = extern "C" fn(context: *mut c_void, at: f64, samples: *const f32, frames: c_int);
type FoundFn = extern "C" fn(context: *mut c_void, id: *const c_char, name: *const c_char);

#[repr(C)]
struct Subject {
    window: u32,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    clicks: c_int,
    with_us: c_int,
    with_sound: c_int,
}

unsafe extern "C" {
    fn neo_macos() -> c_int;
    fn neo_now() -> f64;
    fn neo_sound_open(heard: HeardFn, context: *mut c_void, patience: f64, err: *mut c_char, errlen: c_int) -> *mut c_void;
    fn neo_sound_ended(sound: *mut c_void) -> c_int;
    fn neo_sound_close(sound: *mut c_void);
    fn neo_microphone_open(heard: HeardFn, context: *mut c_void, device: *const c_char, err: *mut c_char, errlen: c_int) -> *mut c_void;
    fn neo_microphones(found: FoundFn, context: *mut c_void);
    fn neo_microphone_wrong(microphone: *mut c_void, err: *mut c_char, errlen: c_int) -> c_int;
    fn neo_microphone_close(microphone: *mut c_void);
    fn neo_movie_open(what: *const Subject, path: *const c_char, patience: f64, err: *mut c_char, errlen: c_int) -> *mut c_void;
    fn neo_movie_began(movie: *mut c_void) -> f64;
    fn neo_movie_ended(movie: *mut c_void, err: *mut c_char, errlen: c_int) -> c_int;
    fn neo_movie_sound(movie: *mut c_void, from: i64, samples: *const f32, frames: c_int) -> c_int;
    fn neo_movie_stop(movie: *mut c_void, until: f64);
    fn neo_movie_close(movie: *mut c_void, until: f64, err: *mut c_char, errlen: c_int) -> c_int;
}

/// The version of macOS: 13, 26 and so on.
pub fn macos() -> u32 {
    // SAFETY: a question with no arguments.
    unsafe { neo_macos() as u32 }
}

/// Now, by the clock every picture and sound is timed by, in seconds.
pub fn now() -> f64 {
    // SAFETY: as in `macos`.
    unsafe { neo_now() }
}

/// The microphones and other inputs there are, by AVFoundation's unique
/// ID for each, which stays the same from one time to the next.
pub fn microphones() -> Vec<crate::audio::Device> {
    extern "C" fn found(context: *mut c_void, id: *const c_char, name: *const c_char) {
        // SAFETY: `context` is the list below, for the length of the call;
        // the strings are the system's, whole, for as long as this runs.
        let (list, id, name) = unsafe { (&mut *context.cast::<Vec<crate::audio::Device>>(), std::ffi::CStr::from_ptr(id), std::ffi::CStr::from_ptr(name)) };
        let name_of = |s: &std::ffi::CStr| s.to_string_lossy().into_owned();
        list.push(crate::audio::Device { name: name_of(id), description: name_of(name) });
    }
    let mut list: Vec<crate::audio::Device> = vec![];
    // SAFETY: `found` is called only during the call, with `list`.
    unsafe { neo_microphones(found, (&raw mut list).cast()) };
    list
}

/// Calls `f` with somewhere to say what went wrong, and returns that if it
/// gives nothing back.
fn opened(f: impl FnOnce(*mut c_char, c_int) -> *mut c_void) -> Result<*mut c_void, String> {
    let mut err = [0u8; 512];
    let handle = f(err.as_mut_ptr().cast(), err.len() as c_int);
    if handle.is_null() { Err(said(&err)) } else { Ok(handle) }
}

fn said(err: &[u8]) -> String {
    let end = err.iter().position(|b| *b == 0).unwrap_or(err.len());
    String::from_utf8_lossy(&err[..end]).into_owned()
}

/// A piece of sound, and when it was heard.
type Piece = (Source, f64, Vec<f32>);

/// Where the pieces of one source go, for as long as it is open.
struct Ear {
    source: Source,
    to: Sender<Piece>,
}

extern "C" fn heard(context: *mut c_void, at: f64, samples: *const f32, frames: c_int) {
    // SAFETY: `context` is the Ear that is kept until the source is closed,
    // after which this is not called; `samples` holds `frames` for each side.
    let (ear, samples) = unsafe { (&*context.cast::<Ear>(), std::slice::from_raw_parts(samples, frames as usize * CHANNELS)) };
    let _ = ear.to.send((ear.source, at, samples.to_vec()));
}

/// A source being listened to for as long as this is kept.
struct Listening {
    handle: *mut c_void,
    ear: Box<Ear>,
}

// SAFETY: the handle is an object that may be used from any one thread at a time.
unsafe impl Send for Listening {}

impl Listening {
    /// Begins listening to `source`; the microphone is `input`, by its
    /// unique ID, or the default one.
    fn open(source: Source, input: Option<&str>, to: Sender<Piece>, patience: f64) -> Result<Self, String> {
        let ear = Box::new(Ear { source, to });
        let context = (&raw const *ear).cast_mut().cast::<c_void>();
        let device = input.and_then(|id| CString::new(id).ok());
        let device = device.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        // SAFETY: `ear` is kept until after the source is closed; `device`
        // lives through the call, or is null.
        let handle = opened(|err, len| unsafe {
            match source {
                Source::Computer => neo_sound_open(heard, context, patience, err, len),
                Source::Microphone => neo_microphone_open(heard, context, device, err, len),
            }
        })
        .map_err(|e| match source {
            Source::Computer => format!("The computer's sound could not be recorded: {e}. {}", crate::capture::permission_hint()),
            Source::Microphone => e,
        })?;
        Ok(Self { handle, ear })
    }

    fn ended(&self) -> bool {
        // SAFETY: the handle is open, and of the kind asked.
        self.ear.source == Source::Computer && unsafe { neo_sound_ended(self.handle) } != 0
    }

    /// Why the microphone is not heard after all, if the user, asked, said
    /// no, or it could not be begun when they said yes.
    fn wrong(&self) -> Option<String> {
        let mut err = [0u8; 512];
        // SAFETY: the handle is open, and of the kind asked.
        (self.ear.source == Source::Microphone && unsafe { neo_microphone_wrong(self.handle, err.as_mut_ptr().cast(), err.len() as c_int) } != 0).then(|| said(&err))
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        // SAFETY: closed once, here; `ear` goes after this.
        unsafe {
            match self.ear.source {
                Source::Computer => neo_sound_close(self.handle),
                Source::Microphone => neo_microphone_close(self.handle),
            }
        }
    }
}

/// The sounds wanted, together in one that keeps time with the clock.
pub struct Sounds {
    listening: Vec<Listening>,
    /// The microphone chosen, by its unique ID, for listening again.
    input: Option<String>,
    to: Sender<Piece>,
    from: Receiver<Piece>,
    mixer: Mixer,
    /// When one that had stopped was last begun again.
    tried: Instant,
}

/// How long a sound may be in coming, in seconds: it is waited for this
/// long, so that what is late is still in its place, and no longer.
const LATE: f64 = 0.4;

impl Sounds {
    /// Begins listening to each of `sources`. Takes a moment, or as long as
    /// the user takes to answer if the system asks them first, so call it
    /// off the main thread.
    /// The system is given `patience`, in seconds, to begin.
    /// The microphone is `input`, by its unique ID, or the default one.
    pub fn open(sources: &[Source], input: Option<&str>, patience: f64) -> Result<Self, String> {
        let (to, from) = channel();
        let listening = sources.iter().map(|s| Listening::open(*s, input, to.clone(), patience)).collect::<Result<_, _>>()?;
        Ok(Self { listening, input: input.map(str::to_owned), to, from, mixer: Mixer::default(), tried: Instant::now() })
    }

    /// Says from when on it is wanted: from when the picture began.
    pub fn begin(&mut self, at: f64) {
        self.mixer.begin(at);
    }

    /// Puts in its place whatever has been heard.
    fn take_in(&mut self) {
        for (source, at, samples) in self.from.try_iter() {
            self.mixer.hear(source, at, &samples);
        }
    }

    /// Everything since the last time, as far as every sound has come, or
    /// all but the last moments where one has not.
    pub fn take(&mut self) -> Vec<f32> {
        // The computer's sound stops with the display it was asked for on,
        // when that is unplugged, or asleep: it is asked for again.
        if self.tried.elapsed() > Duration::from_secs(2) {
            self.tried = Instant::now();
            for i in 0..self.listening.len() {
                if self.listening[i].ended()
                    && let Ok(again) = Listening::open(self.listening[i].ear.source, self.input.as_deref(), self.to.clone(), 1.0)
                {
                    self.listening[i] = again;
                }
            }
        }
        self.take_in();
        let now = now();
        let come = self.listening.iter().map(|l| self.mixer.come(l.ear.source).unwrap_or(0.0)).fold(now, f64::min);
        self.mixer.take(come.max(now - LATE))
    }

    /// The rest, up to `until`, listening no more, and what went wrong with it.
    fn finish(mut self, until: f64) -> (Vec<f32>, Option<String>) {
        let still = until + LATE - now();
        if still > 0.0 && !self.listening.is_empty() {
            std::thread::sleep(Duration::from_secs_f64(still.min(LATE)));
        }
        let wrong = self.listening.iter().find_map(Listening::wrong);
        self.listening.clear();
        self.take_in();
        (self.mixer.take(until), wrong)
    }
}

/// How a recording stands.
enum Stage {
    Starting,
    Going,
    Over(Result<(), String>),
}

struct Shared {
    stage: Mutex<Stage>,
    changed: Condvar,
    /// When it is to end, once it has been told to.
    until: Mutex<Option<f64>>,
}

impl Shared {
    fn set(&self, stage: Stage) {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner()) = stage;
        self.changed.notify_all();
    }

    fn told_to_end(&self) -> Option<f64> {
        *self.until.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until `f` gives something of the stage, for `limit` at most.
    fn wait_for<T>(&self, limit: Duration, f: impl Fn(&Stage) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + limit;
        let mut stage = self.stage.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(found) = f(&stage) {
                return Some(found);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            stage = self.changed.wait_timeout(stage, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// A recording NeoCap makes itself, on a thread of its own.
pub struct Recording(Arc<Shared>);

impl Recording {
    /// Begins recording `target` to a movie at `path`. Returns when it has
    /// begun, or if the system is still asking the user, before then.
    pub fn start(target: &Target, options: &Options, path: &Path) -> Result<Self, String> {
        let part = match target {
            Target::Area(r) => (r.x as f64, r.y as f64, r.w as f64, r.h as f64),
            _ => (0.0, 0.0, 0.0, 0.0),
        };
        let mut sources = vec![];
        if options.output_sound {
            sources.push(Source::Computer);
        }
        if options.microphone {
            sources.push(Source::Microphone);
        }
        let what = Subject {
            window: if let Target::Window(w) = target { w.id as u32 } else { 0 },
            x: part.0,
            y: part.1,
            w: part.2,
            h: part.3,
            clicks: options.show_clicks.into(),
            with_us: options.show_us.into(),
            with_sound: (!sources.is_empty()).into(),
        };
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| "the path has a zero byte in it".to_string())?;
        let shared = Arc::new(Shared { stage: Mutex::new(Stage::Starting), changed: Condvar::new(), until: Mutex::new(None) });
        let ours = shared.clone();
        let input = options.input.clone();
        std::thread::spawn(move || {
            let result = record(&what, &path, &sources, input.as_deref(), &ours);
            ours.set(Stage::Over(result));
        });
        match shared.wait_for(Duration::from_secs(3), |s| match s {
            Stage::Starting => None,
            Stage::Going | Stage::Over(Ok(())) => Some(Ok(())),
            Stage::Over(Err(e)) => Some(Err(e.clone())),
        }) {
            Some(Err(e)) => Err(e),
            _ => Ok(Self(shared)),
        }
    }

    /// Whether it is over, told to end or not.
    pub fn ended(&self) -> bool {
        matches!(*self.0.stage.lock().unwrap_or_else(|e| e.into_inner()), Stage::Over(_))
    }

    /// Tells it to end as of now. Returns at once.
    pub fn interrupt(&self) {
        self.0.until.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(now);
    }

    /// Waits for it to finish its file, having told it to end.
    pub fn wait(self) -> Result<(), String> {
        self.0.wait_for(Duration::from_secs(20), |s| if let Stage::Over(result) = s { Some(result.clone()) } else { None }).unwrap_or_else(|| Err("macOS did not finish the recording.".into()))
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        // Never left going when nobody has it any more.
        self.interrupt();
    }
}

/// How long the system is given to begin, in seconds: it may be asking the
/// user first.
const PATIENCE: f64 = 30.0;
/// And to send the first picture, once it has.
const FIRST_PICTURE: Duration = Duration::from_secs(10);

/// The whole of a recording, from beginning to end.
fn record(what: &Subject, path: &CString, sources: &[Source], input: Option<&str>, shared: &Shared) -> Result<(), String> {
    // Listening first: nothing is missing from the first picture on.
    let mut sounds = Sounds::open(sources, input, PATIENCE)?;
    // SAFETY: `what` and `path` live through the call.
    let movie = opened(|err, len| unsafe { neo_movie_open(what, path.as_ptr(), PATIENCE, err, len) }).map_err(|e| format!("The screen could not be recorded: {e}. {}", crate::capture::permission_hint()))?;
    shared.set(Stage::Going);
    let started = Instant::now();
    let mut begun = false;
    // How many samples a side the movie has.
    let mut written: i64 = 0;
    let mut write = |samples: Vec<f32>| {
        let frames = samples.len() / CHANNELS;
        if frames > 0 && what.with_sound != 0 {
            // SAFETY: the movie is open, and `samples` lives through the call.
            unsafe { neo_movie_sound(movie, written, samples.as_ptr(), frames as c_int) };
            written += frames as i64;
        }
    };
    let mut begin = |sounds: &mut Sounds| {
        // SAFETY: the movie is open.
        let at = unsafe { neo_movie_began(movie) };
        if !begun && at >= 0.0 {
            sounds.begin(at);
            begun = true;
        }
        begun
    };
    let mut err = [0u8; 512];
    // Why it ended, if it was not told to.
    let mut why = None;
    let until = loop {
        let begun = begin(&mut sounds);
        write(sounds.take());
        if let Some(until) = shared.told_to_end() {
            break until;
        }
        // SAFETY: the movie is open.
        match unsafe { neo_movie_ended(movie, err.as_mut_ptr().cast(), err.len() as c_int) } {
            0 => {}
            // By the system's own button for it: as good as NeoCap's.
            2 => break now(),
            _ => {
                why = Some(format!("The recording ended by itself: {}.", said(&err)));
                break now();
            }
        }
        if !begun && started.elapsed() > FIRST_PICTURE {
            break now();
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // SAFETY: the movie is open until it is closed, once, at the end.
    unsafe { neo_movie_stop(movie, until) };
    begin(&mut sounds);
    let (rest, unheard) = sounds.finish(until);
    write(rest);
    // A little more than there is: the encoder keeps its last moments to
    // itself, and a sound shorter than its picture would be out of step
    // where parts are joined. What is beyond the end is not in the movie.
    write(vec![0.0; RATE as usize / 5 * CHANNELS]);
    // SAFETY: as above.
    if unsafe { neo_movie_close(movie, until, err.as_mut_ptr().cast(), err.len() as c_int) } != 0 {
        return Err(format!("The recording could not be saved: {}.", said(&err)));
    }
    why.or(unheard).map_or(Ok(()), Err)
}
