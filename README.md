# NeoCap

Records the full screen, one window, or an area you frame by dragging and resizing a see-through outline. While recording, a small bar shows the time with Pause and Stop, and is left out of the recording where the system allows. Options for the microphone, for the computer's own sound and for saving a GIF. A dropdown beside each sound option chooses the device: which microphone, and which output (speakers, headphones) to record what is playing on. On Linux the devices are listed with `pactl`, which PulseAudio and PipeWire both answer; on Windows they are the sound system's own, by name; on macOS the microphones are AVFoundation's, by their unique IDs, and there is no output to choose, since macOS hands over everything it plays, whichever device plays it. A microphone other than the default is recorded by NeoCap itself on macOS, as the computer's sound is, since `screencapture` takes only the default. The choice is kept in `apps/neo-recorder.toml` as `audio-input` and `audio-output`, and a device that has been unplugged gives way to the system default. `--list-devices` prints the devices there are, with the names to choose them by. With both on, `ffmpeg` mixes them into one track; `wf-recorder` takes one, the microphone. `--sound` records the computer's sound from a script, as `--mic` does the microphone. On macOS that needs version 13 or newer, and no permission beyond Screen & System Audio Recording, which recording the screen needs anyway. ⌘⇧S (Ctrl+Shift+S) takes a screenshot of the same three kinds. It keeps an icon in the menu bar or system tray, and the installed app starts at login (a setting, on by default) so the shortcut is always ready. ⌘⇧R (Ctrl+Shift+R elsewhere) brings NeoCap up from anywhere, set to record the full screen, and stops a recording. Uses the system's `screencapture` on macOS (ScreenCaptureKit with the computer's sound, which `screencapture` leaves out), `wf-recorder` or `ffmpeg` on Linux and `ffmpeg` on Windows. The screenshot shortcut (⌘⇧S, or Ctrl+Shift+S) goes straight to the mouse: the screen dims, and the area you drag out is left clear so it stands out; let go to take it. Escape backs out. (On macOS and on Wayland; on X11 the selection is the system tool's own.) Pressing S while it is up opens NeoCap instead, for a window or the whole screen. After a screenshot the screen flashes and NeoShell shows a notification with the picture and a link to it in Files; without NeoShell, NeoCap says so itself. The screenshot shortcut takes the screen as it stands at that moment and shows that still in the screen's place while an area is dragged out, so what moves meanwhile is neither seen nor taken; the picture is cut from the still. From a script, `neo-recorder --screenshot --out FILE` (or `--hidden`) takes the picture, prints where it went and ends; `--pid N`, `--window-id N`, `--app NAME` or `--window TEXT` chooses a window, which is taken whole even with others over it, and `--list-windows` prints the windows there are.

## The pane

NeoCap slides in from the left edge of the display the pointer is on, over whatever is there, and slides out again on Escape, on a click beside it or on the same shortcut: ⌘⇧R on macOS, Ctrl+Shift+R on Windows and Linux. It has the recording choices, settings, and the recent recordings, which play in place. It is left out of recordings where the system allows.

- **macOS:** it comes over the menu bar, the Dock and full-screen apps, and gives the keyboard back to the app it came over.
- **Linux:** it leaves the desktop's own panels showing. Wayland lets no app choose where its window goes, so there NeoCap opens through XWayland, which nearly every desktop has; where there is none, it keeps its window. With two displays it may come out on the one the pointer is not on, since XWayland hears of the pointer only over its own windows. Nor does Wayland let an app listen for a shortcut while another has the keyboard. There, open NeoCap from its tray icon, or give the command `neo-recorder` a shortcut in the desktop's own keyboard settings: run again, it opens the one that is running.

`look` in `apps/neo-recorder.toml` chooses the window instead, on any of them. The shortcuts are chosen there too, or in NeoCap's settings:

```toml
look = "pane"                      # the default; or "window"

background-recording-minutes = 5   # instant replay: 0, the default, is off
record-computer-sound = true

[shortcuts]
open = "Ctrl+Shift+R"              # shows and hides NeoCap, and stops a recording
screenshot = "Ctrl+Shift+S"
save-replay = "Ctrl+Alt+S"          # keeps the last few minutes; "none" turns a shortcut off
```

With the pane come instant replay (the last few minutes of the screen are kept as it goes, to be saved after the fact), choosing the shortcuts, and a number shown on each display while one is picked. On Windows recordings use the graphics card's encoder where there is one, and can have the computer's sound, from whichever output is chosen.

Part of [Neo](https://github.com/neo-desk/toolkit), whose toolkit and shared parts it takes at the revision named in `Cargo.toml`.

```sh
cargo run                         # run it from here
cargo xtask install               # build it and add it to this computer's app launcher, following stable
cargo xtask install --from stable # or install the newest release (or --from nightly)
cargo xtask uninstall
cargo test
```

## Releases and updates

A tag `vX.Y.Z` matching the version in `Cargo.toml` releases that version on the **stable** channel; `main` is released every night it changes on the **nightly** channel, as the pre-release tagged `nightly` (`.github/workflows/release.yml`). An installed NeoCap looks at its channel when it starts, and installs anything newer to run from the next time it opens; while it runs, a notification says when something new is out. Its settings (⌘, or Ctrl+,) choose the channel, or Settings ▸ Updates does for every Neo app.
