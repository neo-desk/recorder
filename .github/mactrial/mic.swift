// When each tone is heard at the default input, by the device's own times. For three seconds.
import AVFoundation
let engine = AVAudioEngine(), input = engine.inputNode
var since = 0.0
input.installTap(onBus: 0, bufferSize: 512, format: input.outputFormat(forBus: 0)) { b, when in
    let t0 = AVAudioTime.seconds(forHostTime: when.hostTime), d = b.floatChannelData![0], r = b.format.sampleRate
    for i in 0..<Int(b.frameLength) where abs(d[i]) > 0.1 { let t = t0 + Double(i) / r; if t - since > 0.1 { print(String(format: "HAL mic at %.3f heard %.3f", t, CACurrentMediaTime())) }; since = t }
}
try! engine.start(); print("latency", input.presentationLatency, input.outputFormat(forBus: 0)); RunLoop.main.run(until: Date().addingTimeInterval(3)); fflush(stdout)
