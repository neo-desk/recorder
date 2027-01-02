//! The sound devices a recording can take sound from: microphones and other
//! inputs, and the outputs whose sound can be recorded as it plays.
//!
//! On Linux they are listed with `pactl`, which talks to PulseAudio or to
//! PipeWire's PulseAudio server alike, and the recorders reach them by the
//! same names. On Windows they are the sound system's own (WASAPI), by
//! their names there. On macOS the inputs are AVFoundation's, by their
//! unique IDs; what the Mac plays comes from ScreenCaptureKit, which takes
//! all of it, whichever device it plays on, so there is no output to choose.


/// Whether the output whose sound is recorded can be chosen here.
pub const CHOOSE_OUTPUT: bool = cfg!(not(target_os = "macos"));

/// Whether devices on `side` can be chosen here. On macOS a microphone
/// other than the default is recorded by NeoCap itself, which needs
/// version 13, as the computer's sound does.
pub fn chosen_here(side: Side) -> bool {
    match side {
        Side::Input => output_refused().is_none(),
        Side::Output => CHOOSE_OUTPUT,
    }
}

/// What the device menu says when there are none to choose from.
pub const NONE_FOUND: &str = if cfg!(all(unix, not(target_os = "macos"))) { "No devices found (this needs pactl)" } else { "No devices found" };

/// Why what the computer is playing cannot be recorded here, where it
/// cannot: macOS hands it over only from version 13 on. Said beside the
/// switch, which is there all the same, so that nobody has to wonder.
pub fn output_refused() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    return refused_by_macos(crate::mac_record::macos());
    #[cfg(not(target_os = "macos"))]
    None
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn refused_by_macos(version: u32) -> Option<&'static str> {
    (version < 13).then_some("Needs macOS 13 or newer.")
}

/// Which side of the sound system a device is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Microphones and line inputs.
    Input,
    /// Speakers and headphones, recorded as what they play.
    Output,
}

/// A device that can be chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// What the sound system calls it, and what is saved and passed on.
    pub name: String,
    /// What people call it, such as "Built-in Audio Analog Stereo".
    pub description: String,
}

/// The devices on one side, in the sound system's order. Empty where they
/// cannot be listed.
pub fn devices(side: Side) -> Vec<Device> {
    if !chosen_here(side) {
        return vec![];
    }
    #[cfg(windows)]
    return crate::sound::devices(side);
    #[cfg(target_os = "macos")]
    return crate::mac_record::microphones();
    #[cfg(all(unix, not(target_os = "macos")))]
    pulse_devices(side)
}

/// The devices PulseAudio (or PipeWire answering as it) has on one side.
#[cfg(all(unix, not(target_os = "macos")))]
fn pulse_devices(side: Side) -> Vec<Device> {
    let what = match side {
        Side::Input => "sources",
        Side::Output => "sinks",
    };
    // The plain-text form, which every version of pactl prints; JSON came later.
    match neo_desktop::command("pactl").env("LC_ALL", "C").args(["list", what]).output() {
        Ok(out) if out.status.success() => parse(&String::from_utf8_lossy(&out.stdout), side),
        _ => vec![],
    }
}

/// Reads `pactl list sources` or `pactl list sinks`. Each device is a block
/// headed `Source #N` or `Sink #N` with tab-indented `Name:` and
/// `Description:` lines. The sources include a "monitor" of each output,
/// which is the output's sound and is offered on the output side instead.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub fn parse(text: &str, side: Side) -> Vec<Device> {
    let head = match side {
        Side::Input => "Source #",
        Side::Output => "Sink #",
    };
    let mut found = Vec::new();
    let mut current: Option<(String, String, bool)> = None;
    let finish = |found: &mut Vec<Device>, current: Option<(String, String, bool)>| {
        if let Some((name, description, monitor)) = current
            && !name.is_empty()
            && !monitor
        {
            let description = if description.is_empty() { name.clone() } else { description };
            found.push(Device { name, description });
        }
    };
    for line in text.lines() {
        if line.starts_with(head) {
            finish(&mut found, current.take());
            current = Some((String::new(), String::new(), false));
            continue;
        }
        let Some((name, description, monitor)) = current.as_mut() else { continue };
        // Only the block's own lines, not the indented properties under them.
        let Some(field) = line.strip_prefix('\t').filter(|l| !l.starts_with('\t')) else { continue };
        if let Some(v) = field.strip_prefix("Name:") {
            *name = v.trim().to_string();
            *monitor |= side == Side::Input && name.ends_with(".monitor");
        } else if let Some(v) = field.strip_prefix("Description:") {
            *description = v.trim().to_string();
        } else if let Some(v) = field.strip_prefix("Monitor of Sink:") {
            *monitor |= side == Side::Input && v.trim() != "n/a";
        }
    }
    finish(&mut found, current);
    found
}

/// What the recorder is given to record a device: an input by its name, an
/// output by its monitor. `None` is the system's default.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub fn source(side: Side, device: Option<&str>) -> String {
    match (side, device) {
        (Side::Input, Some(name)) => name.to_string(),
        (Side::Input, None) => "default".to_string(),
        (Side::Output, Some(name)) => format!("{name}.monitor"),
        // PulseAudio's (and PipeWire's) name for whatever plays by default.
        (Side::Output, None) => "@DEFAULT_MONITOR@".to_string(),
    }
}

/// The device to use from those there are: the one chosen while it is
/// still connected, else the system's default.
pub fn resolve<'a>(chosen: Option<&'a str>, devices: &[Device]) -> Option<&'a str> {
    chosen.filter(|c| devices.iter().any(|d| d.name == *c))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: &str = "Source #48
\tState: SUSPENDED
\tName: alsa_output.pci-0000_00_1f.3.analog-stereo.monitor
\tDescription: Monitor of Built-in Audio Analog Stereo
\tDriver: PipeWire
\tMonitor of Sink: alsa_output.pci-0000_00_1f.3.analog-stereo
\tProperties:
\t\tdevice.description = \"Built-in Audio\"

Source #49
\tState: RUNNING
\tName: alsa_input.usb-Blue_Yeti-00.analog-stereo
\tDescription: Yeti Stereo Microphone Analog Stereo
\tMonitor of Sink: n/a
\tProperties:
\t\tName: not this one

Source #50
\tName: bluez_input.headset
\tMonitor of Sink: n/a
";

    const SINKS: &str = "Sink #47
\tState: RUNNING
\tName: alsa_output.pci-0000_00_1f.3.analog-stereo
\tDescription: Built-in Audio Analog Stereo
\tMonitor Source: alsa_output.pci-0000_00_1f.3.analog-stereo.monitor
";

    #[test]
    fn inputs_leave_out_the_monitors_of_outputs() {
        assert_eq!(
            parse(SOURCES, Side::Input),
            vec![
                Device { name: "alsa_input.usb-Blue_Yeti-00.analog-stereo".into(), description: "Yeti Stereo Microphone Analog Stereo".into() },
                // No description: its name stands in.
                Device { name: "bluez_input.headset".into(), description: "bluez_input.headset".into() },
            ]
        );
    }

    #[test]
    fn outputs_are_the_sinks() {
        assert_eq!(parse(SINKS, Side::Output), vec![Device { name: "alsa_output.pci-0000_00_1f.3.analog-stereo".into(), description: "Built-in Audio Analog Stereo".into() }]);
        assert!(parse(SOURCES, Side::Output).is_empty());
    }

    #[test]
    fn outputs_are_recorded_through_their_monitors() {
        assert_eq!(source(Side::Output, Some("speakers")), "speakers.monitor");
        assert_eq!(source(Side::Output, None), "@DEFAULT_MONITOR@");
        assert_eq!(source(Side::Input, Some("mic")), "mic");
        assert_eq!(source(Side::Input, None), "default");
    }

    #[test]
    fn a_mac_too_old_to_give_its_sound_says_so() {
        assert_eq!(refused_by_macos(12), Some("Needs macOS 13 or newer."));
        assert_eq!((refused_by_macos(13), refused_by_macos(26)), (None, None));
    }

    #[test]
    fn a_device_that_is_gone_falls_back_to_the_default() {
        let there = [Device { name: "mic".into(), description: "Mic".into() }];
        assert_eq!(resolve(Some("mic"), &there), Some("mic"));
        assert_eq!(resolve(Some("unplugged"), &there), None);
        assert_eq!(resolve(None, &there), None);
    }
}
