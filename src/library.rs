//! What NeoCap has recorded lately, for its pane: the files, what to call
//! them, and a small picture of each.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::NaiveDateTime;

/// How many are listed: more than are looked back through.
pub const MOST: usize = 30;
/// The size thumbnails are made, twice what they are shown at.
pub const THUMB: (u32, u32) = (320, 180);

/// A recording on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified: SystemTime,
}

/// What is learned of a recording by looking inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// [`THUMB`] pixels of RGBA, from near its start.
    pub picture: Vec<u8>,
    pub seconds: f64,
}

/// NeoCap's recordings in `dir`, newest first.
pub fn recent(dir: &Path) -> Vec<Clip> {
    let mut clips: Vec<Clip> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let ours = name.starts_with("Neo Recording ") || name.starts_with("Neo Replay ");
            if !ours || !neo_desktop::fs::has_extension(&path, &["mp4", "mov", "gif"]) {
                return None;
            }
            let meta = entry.metadata().ok().filter(|m| m.is_file() && m.len() > 0)?;
            Some(Clip { bytes: meta.len(), modified: meta.modified().ok()?, path })
        })
        .collect();
    clips.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| b.path.cmp(&a.path)));
    clips.truncate(MOST);
    clips
}

/// What a recording is called in the list: what sort it is, and when it was
/// made, said against `now`.
pub fn title(path: &Path, now: NaiveDateTime) -> (String, String) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let named = |prefix: &str, what: &str| {
        let rest = stem.strip_prefix(prefix)?;
        // `2026-11-28 at 19.17.47`, then perhaps `, display 2`.
        let (date, after) = rest.split_once(" at ")?;
        let (time, more) = after.split_once(", ").map_or((after, None), |(t, m)| (t, Some(m)));
        let when = NaiveDateTime::parse_from_str(&format!("{date} {time}"), "%Y-%m-%d %H.%M.%S").ok()?;
        let day = match (now.date() - when.date()).num_days() {
            0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            _ => when.format("%-d %b").to_string(),
        };
        let what = more.map_or_else(|| what.to_owned(), |m| format!("{what}, {m}"));
        Some((what, format!("{day} {}", when.format("%H:%M"))))
    };
    named("Neo Replay ", "Instant replay").or_else(|| named("Neo Recording ", "Recording")).unwrap_or((stem.clone(), String::new()))
}

/// Looks inside a recording. `None` where it cannot be read, as while it is
/// still being written.
pub fn look(path: &Path) -> Option<Look> {
    // The system reads its own kinds of movie; a GIF is for ffmpeg.
    #[cfg(target_os = "macos")]
    if let Some((picture, seconds)) = crate::media::look(path, THUMB.0, THUMB.1) {
        return Some(Look { picture, seconds });
    }
    let out = neo_desktop::command(neo_desktop::fs::tool("ffprobe")).args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(path).output().ok()?;
    let seconds: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    let (w, h) = THUMB;
    let fit = format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black");
    // A second in, past whatever was on the screen as recording began.
    let at = format!("{:.3}", (seconds / 2.0).clamp(0.0, 1.0));
    let out = neo_desktop::command(neo_desktop::fs::tool("ffmpeg"))
        .args(["-loglevel", "error", "-ss", &at, "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-frames:v", "1", "-vf", &fit, "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .output()
        .ok()?;
    (out.stdout.len() == w as usize * h as usize * 4).then_some(Look { picture: out.stdout, seconds })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_neocaps_recordings_are_listed_newest_first() {
        let dir = std::env::temp_dir().join(format!("neo-cap-library-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["Neo Recording 2026-11-01 at 10.00.00.mp4", "holiday.mp4", "Neo Replay 2026-11-02 at 10.00.00.mp4", "Neo Replay 2026-11-02 at 10.00.00.parts.txt", "Neo Screenshot 2026-11-03 at 10.00.00.png"].iter().enumerate() {
            let file = dir.join(name);
            std::fs::write(&file, b"x").unwrap();
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + i as u64);
            std::fs::File::options().write(true).open(&file).unwrap().set_modified(at).unwrap();
        }
        std::fs::write(dir.join("Neo Replay 2026-11-04 at 10.00.00.mp4"), b"").unwrap();
        let names: Vec<String> = recent(&dir).iter().map(|c| c.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Neo Replay 2026-11-02 at 10.00.00.mp4", "Neo Recording 2026-11-01 at 10.00.00.mp4"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_recording_is_called_by_what_it_is_and_when() {
        let now = NaiveDateTime::parse_from_str("2026-11-28 20:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        let said = |name: &str| title(Path::new(name), now);
        assert_eq!(said("Neo Replay 2026-11-28 at 19.17.47.mp4"), ("Instant replay".into(), "Today 19:17".into()));
        assert_eq!(said("Neo Recording 2026-11-27 at 08.05.00.mp4"), ("Recording".into(), "Yesterday 08:05".into()));
        assert_eq!(said("Neo Replay 2026-11-03 at 01.02.03, display 2.mp4"), ("Instant replay, display 2".into(), "3 Nov 01:02".into()));
        assert_eq!(said("Neo Recording of the dragon.mp4"), ("Neo Recording of the dragon".into(), String::new()));
    }

    #[test]
    fn a_picture_is_taken_from_a_recording() {
        let path = std::env::temp_dir().join(format!("neo-cap-look-{}.mp4", std::process::id()));
        let made = neo_desktop::command(neo_desktop::fs::tool("ffmpeg")).args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=3:size=400x400:rate=12", "-pix_fmt", "yuv420p"]).arg(&path).status().is_ok_and(|s| s.success());
        if !made {
            return;
        }
        #[cfg(target_os = "macos")]
        assert!(crate::media::look(&path, THUMB.0, THUMB.1).is_some(), "without ffmpeg");
        let seen = look(&path).expect("a picture of it");
        assert!((seen.seconds - 3.0).abs() < 0.3, "{}", seen.seconds);
        // A square picture has black at its sides, and itself in the middle.
        let at = |x: u32, y: u32| &seen.picture[((y * THUMB.0 + x) * 4) as usize..][..3];
        assert!(at(2, 90).iter().all(|c| *c < 8), "{:?}", at(2, 90));
        assert!(at(160, 90).iter().any(|c| *c > 40), "{:?}", at(160, 90));
        std::fs::write(&path, b"half written").unwrap();
        assert!(look(&path).is_none());
        let _ = std::fs::remove_file(path);
    }
}
