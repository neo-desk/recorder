//! A sound as ffmpeg can be handed it with the time each piece was heard:
//! a live Matroska stream with nothing in it but plain samples. Bare
//! samples carry no time, and ffmpeg would take the first of them to have
//! been heard at the moment the picture began.

/// How many of Matroska's ticks are in a second, a tick being a tenth of a
/// millisecond here.
const TICKS: f64 = 10_000.0;

/// An element: what it is, how long it is, and what it holds.
fn element(id: &[u8], holds: &[u8]) -> Vec<u8> {
    [id, &(holds.len() as u64 | 1 << 56).to_be_bytes(), holds].concat()
}

/// An element that holds a whole number.
fn number(id: &[u8], n: u64) -> Vec<u8> {
    element(id, &n.to_be_bytes())
}

/// What comes first, before any piece: that there is one sound, and how it comes.
pub fn header(rate: u32, channels: u16) -> Vec<u8> {
    let kind = [number(&[0x42, 0x86], 1), number(&[0x42, 0xf7], 1), number(&[0x42, 0xf2], 4), number(&[0x42, 0xf3], 8), element(&[0x42, 0x82], b"matroska"), number(&[0x42, 0x87], 4), number(&[0x42, 0x85], 2)].concat();
    // Everything after belongs to one segment, as long as it turns out to be.
    let segment = [&[0x18, 0x53, 0x80, 0x67, 0x01][..], &[0xff; 7]].concat();
    let about = [number(&[0x2a, 0xd7, 0xb1], (1e9 / TICKS) as u64), element(&[0x4d, 0x80], b"NeoCap"), element(&[0x57, 0x41], b"NeoCap")].concat();
    let sound = [element(&[0xb5], &(rate as f64).to_be_bytes()), number(&[0x9f], channels as u64), number(&[0x62, 0x64], 32)].concat();
    let track = [number(&[0xd7], 1), number(&[0x73, 0xc5], 1), number(&[0x83], 2), element(&[0x86], b"A_PCM/FLOAT/IEEE"), element(&[0xe1], &sound)].concat();
    [element(&[0x1a, 0x45, 0xdf, 0xa3], &kind), segment, element(&[0x15, 0x49, 0xa9, 0x66], &about), element(&[0x16, 0x54, 0xae, 0x6b], &element(&[0xae], &track))].concat()
}

/// One piece, the first of whose samples was heard at `at` seconds.
pub fn piece(at: f64, samples: &[f32]) -> Vec<u8> {
    let mut block = vec![0x81, 0, 0, 0x80]; // The first track, at the piece's own time.
    block.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    element(&[0x1f, 0x43, 0xb6, 0x75], &[number(&[0xe7], (at.max(0.0) * TICKS).round() as u64), element(&[0xa3], &block)].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_reads_the_sound_and_when_it_was_heard() {
        let Ok(there) = std::process::Command::new("ffmpeg").arg("-version").output() else { return };
        assert!(there.status.success());
        let dir = std::env::temp_dir().join(format!("neo-cap-matroska-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, raw) = (dir.join("sound.mkv"), dir.join("sound.raw"));
        // Heard from five days after the computer was started, in pieces of a tenth of a second.
        let since = 432_000.125;
        let heard: Vec<f32> = (0..48_000).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5, i as f32 / 48_000.0]).collect();
        let mut stream = header(48_000, 2);
        for (i, samples) in heard.chunks(9_600).enumerate() {
            stream.extend(piece(since + i as f64 * 0.1, samples));
        }
        std::fs::write(&path, stream).unwrap();
        let read = std::process::Command::new("ffmpeg").args(["-hide_banner", "-y", "-f", "matroska", "-i"]).arg(&path).args(["-f", "f32le"]).arg(&raw).output().unwrap();
        let said = String::from_utf8_lossy(&read.stderr);
        assert!(read.status.success(), "{said}");
        assert!(said.contains("start: 432000.125000"), "it begins when it was heard: {said}");
        assert!(said.contains("48000 Hz") && said.contains("stereo"), "{said}");
        let bytes = std::fs::read(&raw).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let back: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        assert!(back == heard, "every sample, as it was: {} of {}", back.len(), heard.len());
    }
}
