// A window that turns white as a 1000 Hz tone begins, a fifth of a second every second.
import AppKit
import AVFoundation
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(contentRect: NSRect(x: 300, y: 200, width: 500, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
window.title = "Beeper"; window.backgroundColor = .black; window.orderFrontRegardless()
let engine = AVAudioEngine(), player = AVAudioPlayerNode()
let format = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 2)!
engine.attach(player); engine.connect(player, to: engine.mainMixerNode, format: format)
let tone = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 9600)!; tone.frameLength = 9600
for c in 0..<2 { for i in 0..<9600 { tone.floatChannelData![c][i] = 0.5 * sinf(2 * .pi * 1000 * Float(i) / 48000) } }
do { try engine.start() } catch { print("engine: \(error)") }
player.play()
let start = CACurrentMediaTime() + 1
for i in 0..<600 { player.scheduleBuffer(tone, at: AVAudioTime(hostTime: AVAudioTime.hostTime(forSeconds: start + Double(i)))) }
Timer.scheduledTimer(withTimeInterval: 0.004, repeats: true) { _ in
    let t = CACurrentMediaTime() - start
    let white = t >= 0 && t.truncatingRemainder(dividingBy: 1) < 0.2
    let want: NSColor = white ? .white : .black
    if window.backgroundColor != want { window.backgroundColor = want; window.displayIfNeeded(); CATransaction.flush() }
}
try? "\(start)".write(toFile: "/tmp/beats.txt", atomically: true, encoding: .utf8)
app.run()
