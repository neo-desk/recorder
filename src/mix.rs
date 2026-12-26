//! Puts the sounds of a recording together: what the computer plays and
//! the microphone, each coming in pieces marked with when it was heard,
//! into one sound that keeps time with the picture.

use std::collections::VecDeque;

use crate::sound::Source;

/// Samples a second, on each side, of everything that goes in and comes out.
pub const RATE: u32 = 48_000;
/// Left and right, one after the other.
pub const CHANNELS: usize = 2;

/// How far a piece may be from the end of the one before it, in samples,
/// and still be taken to follow straight on: times are told a hair out.
const LOOSE: i64 = RATE as i64 / 1000;
/// And how far before it is taken to be a new start, after a silence.
/// Between the two the source's clock runs a little fast or slow, and it
/// is brought back a sample at a time, which cannot be heard.
const APART: i64 = RATE as i64 / 50;

/// How much sound is kept while it is not known when the picture begins, in seconds.
const EARLY: f64 = 5.0;

/// Adds the sounds together, each where its time says.
#[derive(Default)]
pub struct Mixer {
    /// When the picture began; nothing is given before that is known.
    began: Option<f64>,
    /// What came before it was known.
    early: Vec<(Source, f64, Vec<f32>)>,
    /// How many samples a side have been given out.
    given: i64,
    /// The sound from there on, as far as any has come.
    ahead: VecDeque<f32>,
    /// Where each source's next piece goes if it follows straight on: what
    /// the computer plays, then the microphone.
    next: [Option<i64>; 2],
}

impl Mixer {
    /// Takes in a piece of `source`, heard from `at` on, in seconds of the system's clock.
    pub fn hear(&mut self, source: Source, at: f64, samples: &[f32]) {
        let Some(began) = self.began else {
            self.early.push((source, at, samples.to_vec()));
            // The picture begins within moments, or the sound before it is
            // not wanted: no more than the last of it is kept.
            self.early.retain(|(_, heard, _)| *heard > at - EARLY);
            return;
        };
        let told = ((at - began) * RATE as f64).round() as i64;
        let next = &mut self.next[source as usize];
        let mut samples = samples;
        let mut twice: &[f32] = &[];
        let place = match *next {
            Some(next) if (told - next).abs() < APART => {
                if told - next > LOOSE {
                    twice = samples.get(..CHANNELS).unwrap_or_default();
                } else if next - told > LOOSE {
                    samples = samples.get(CHANNELS..).unwrap_or_default();
                }
                next
            }
            _ => told,
        };
        *next = Some(place + ((twice.len() + samples.len()) / CHANNELS) as i64);
        // Only what has not been given out yet can still be added to.
        let late = ((self.given - place).max(0) as usize).saturating_mul(CHANNELS);
        let from = (place - self.given).max(0) as usize * CHANNELS;
        let piece = twice.iter().chain(samples).skip(late);
        let len = (twice.len() + samples.len()).saturating_sub(late);
        if len > 0 && self.ahead.len() < from + len {
            self.ahead.resize(from + len, 0.0);
        }
        for (sum, sample) in self.ahead.range_mut(from.min(self.ahead.len())..).zip(piece) {
            *sum += sample;
        }
    }

    /// Until when `source` has been heard, once it has been.
    pub fn come(&self, source: Source) -> Option<f64> {
        Some(self.began? + self.next[source as usize]? as f64 / RATE as f64)
    }

    /// Says when the picture began, which is where the sound begins too.
    pub fn begin(&mut self, at: f64) {
        self.began = Some(at);
        for (source, at, samples) in std::mem::take(&mut self.early) {
            self.hear(source, at, &samples);
        }
    }

    /// Everything from where the last one ended until `until`.
    pub fn take(&mut self, until: f64) -> Vec<f32> {
        let Some(began) = self.began else { return vec![] };
        let end = ((until - began) * RATE as f64).round() as i64;
        let len = (end - self.given).max(0) as usize * CHANNELS;
        self.given = self.given.max(end);
        let come = len.min(self.ahead.len());
        let mut sound: Vec<f32> = self.ahead.drain(..come).map(|s| s.clamp(-1.0, 1.0)).collect();
        sound.resize(len, 0.0);
        sound
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `frames` of one steady level, the same on both sides.
    fn level(level: f32, frames: usize) -> Vec<f32> {
        vec![level; frames * CHANNELS]
    }

    /// The left side's level at `seconds` into `sound`.
    fn at(sound: &[f32], seconds: f64) -> f32 {
        sound[(seconds * RATE as f64).round() as usize * CHANNELS]
    }

    const SECOND: usize = RATE as usize;

    #[test]
    fn a_sound_is_where_its_time_says_with_silence_around_it() {
        let mut mixer = Mixer::default();
        mixer.begin(100.0);
        mixer.hear(Source::Computer, 101.0, &level(0.5, SECOND));
        let sound = mixer.take(103.0);
        assert_eq!(sound.len(), 3 * SECOND * CHANNELS, "as long as was asked for");
        assert_eq!([at(&sound, 0.99), at(&sound, 1.01), at(&sound, 1.99), at(&sound, 2.01)], [0.0, 0.5, 0.5, 0.0]);
    }

    #[test]
    fn with_nothing_heard_there_is_silence_as_long_as_the_picture() {
        let mut mixer = Mixer::default();
        mixer.begin(5.0);
        assert_eq!(mixer.take(6.5), level(0.0, SECOND * 3 / 2));
    }

    #[test]
    fn two_sounds_are_added_together_as_loud_as_each_was() {
        let mut mixer = Mixer::default();
        mixer.begin(0.0);
        mixer.hear(Source::Computer, 0.0, &level(0.25, SECOND));
        mixer.hear(Source::Microphone, 0.5, &level(0.5, SECOND));
        let sound = mixer.take(2.0);
        assert_eq!([at(&sound, 0.4), at(&sound, 0.6), at(&sound, 1.2), at(&sound, 1.6)], [0.25, 0.75, 0.5, 0.0]);
    }

    #[test]
    fn two_loud_sounds_stay_within_what_can_be_played() {
        let mut mixer = Mixer::default();
        mixer.begin(0.0);
        mixer.hear(Source::Computer, 0.0, &level(-0.9, 480));
        mixer.hear(Source::Microphone, 0.0, &level(-0.9, 480));
        assert_eq!(mixer.take(0.01), level(-1.0, 480));
    }

    #[test]
    fn what_was_heard_before_the_picture_began_is_left_out() {
        let mut mixer = Mixer::default();
        // Both come before it is known when the picture begins.
        mixer.hear(Source::Computer, 9.0, &level(0.1, SECOND / 2));
        mixer.hear(Source::Computer, 9.5, &level(0.2, SECOND));
        assert!(mixer.take(10.5).is_empty(), "nothing to give before it has begun");
        mixer.begin(10.0);
        let sound = mixer.take(11.0);
        assert_eq!(sound.len(), SECOND * CHANNELS);
        assert_eq!([at(&sound, 0.0), at(&sound, 0.49), at(&sound, 0.51)], [0.2, 0.2, 0.0]);
    }

    #[test]
    fn while_no_picture_comes_the_sound_does_not_pile_up() {
        let mut mixer = Mixer::default();
        for i in 0..6000 {
            mixer.hear(Source::Computer, i as f64 * 0.01, &level(0.5, 480));
        }
        assert!(mixer.early.len() <= 501, "{}", mixer.early.len());
        mixer.begin(58.0);
        assert_eq!(mixer.take(60.0), level(0.5, SECOND * 2), "and what is wanted of it is there");
    }

    #[test]
    fn it_knows_how_far_each_sound_has_come() {
        let mut mixer = Mixer::default();
        mixer.begin(10.0);
        assert_eq!(mixer.come(Source::Computer), None);
        mixer.hear(Source::Computer, 10.5, &level(0.5, SECOND));
        mixer.hear(Source::Microphone, 10.0, &level(0.5, SECOND / 2));
        assert_eq!((mixer.come(Source::Computer), mixer.come(Source::Microphone)), (Some(11.5), Some(10.5)));
    }

    #[test]
    fn taken_a_little_at_a_time_it_is_the_same_sound() {
        let ramp: Vec<f32> = (0..SECOND).flat_map(|i| [i as f32 / SECOND as f32; CHANNELS]).collect();
        let mut mixer = Mixer::default();
        mixer.begin(0.0);
        let mut sound = vec![];
        for (i, piece) in ramp.chunks(480 * CHANNELS).enumerate() {
            mixer.hear(Source::Computer, i as f64 * 0.01, piece);
            sound.extend(mixer.take(i as f64 * 0.01 + 0.005));
        }
        sound.extend(mixer.take(1.0));
        assert_eq!(sound, ramp);
    }

    #[test]
    fn times_a_hair_out_leave_no_gap_and_no_overlap() {
        // Whole pieces, whose times are told to the nearest millisecond.
        let mut mixer = Mixer::default();
        mixer.begin(0.0);
        for i in 0..90 {
            let exact = i as f64 * 512.0 / RATE as f64;
            mixer.hear(Source::Microphone, (exact * 1000.0).round() / 1000.0, &level(0.5, 512));
        }
        assert_eq!(mixer.take(0.95), level(0.5, SECOND * 95 / 100));
    }

    #[test]
    fn a_microphone_whose_clock_runs_fast_or_slow_is_kept_in_time() {
        // A tenth of a percent out, for a minute: 60 ms, if it were let be.
        for pace in [0.999, 1.001] {
            let mut mixer = Mixer::default();
            mixer.begin(0.0);
            let piece = 480;
            let mut mark = 0.0;
            for i in 0..6000 {
                let time = i as f64 * piece as f64 / RATE as f64 * pace;
                // One loud piece near the end, to see where it lands.
                let loud = i == 5900;
                if loud {
                    mark = time;
                }
                mixer.hear(Source::Microphone, time, &level(if loud { 1.0 } else { 0.25 }, piece));
            }
            let sound = mixer.take(59.5);
            assert!(sound.iter().all(|s| *s >= 0.25), "never a gap");
            let first = sound.iter().position(|s| *s == 1.0).expect("the loud piece") / CHANNELS;
            assert!((first as f64 / RATE as f64 - mark).abs() < 0.003, "at {pace}: {first} is not {mark}");
        }
    }

    #[test]
    fn a_sound_that_stops_and_starts_again_later_starts_again_where_it_should() {
        let mut mixer = Mixer::default();
        mixer.begin(0.0);
        mixer.hear(Source::Computer, 0.0, &level(0.5, SECOND));
        mixer.hear(Source::Computer, 3.0, &level(0.5, SECOND));
        let sound = mixer.take(4.0);
        assert_eq!([at(&sound, 0.99), at(&sound, 1.01), at(&sound, 2.99), at(&sound, 3.01)], [0.5, 0.0, 0.0, 0.5]);
    }

    #[test]
    fn what_comes_too_late_is_left_out_and_the_rest_keeps_its_place() {
        let mut mixer = Mixer::default();
        mixer.begin(0.0);
        assert_eq!(mixer.take(1.0).len(), SECOND * CHANNELS);
        mixer.hear(Source::Computer, 0.5, &level(0.5, SECOND));
        let sound = mixer.take(2.0);
        assert_eq!([at(&sound, 0.0), at(&sound, 0.49), at(&sound, 0.51)], [0.5, 0.5, 0.0]);
    }
}
