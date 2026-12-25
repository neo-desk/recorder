import AppKit
let a = CommandLine.arguments
func key(_ code: CGKeyCode, _ f: CGEventFlags) { for down in [true, false] { let e = CGEvent(keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: code, keyDown: down)!; e.flags = f; e.post(tap: .cghidEventTap); usleep(40000) } }
func mouse(_ t: CGEventType, _ p: CGPoint) { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap); usleep(60000) }
func rect(_ s: NSScreen) -> String { "frame \(s.frame) visible \(s.visibleFrame) scale \(s.backingScaleFactor)" }
switch a[1] {
case "open": key(15, [.maskCommand, .maskShift])
case "esc": key(53, [])
case "new": key(45, [.maskCommand])
case "save": key(1, [.maskCommand, .maskAlternate])
case "h": key(4, [.maskShift])
case "type": key(0, [])
case "click": let p = CGPoint(x: Double(a[2])!, y: Double(a[3])!); mouse(.mouseMoved, p); usleep(250000); mouse(.leftMouseDown, p); mouse(.leftMouseUp, p)
case "move": mouse(.mouseMoved, CGPoint(x: Double(a[2])!, y: Double(a[3])!))
case "screens": for s in NSScreen.screens { print(rect(s)) }; print("trusted to post events:", AXIsProcessTrusted(), "to record:", CGPreflightScreenCaptureAccess())
case "say":
  let pid = Int32(a[2])!
  var o = "front=\(NSWorkspace.shared.frontmostApplication?.localizedName ?? "none")"
  for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]] where (w["kCGWindowOwnerPID"] as! Int32) == pid { let b = w["kCGWindowBounds"] as! [String: Any]; o += " [\(w["kCGWindowName"] ?? "") \(b["X"]!),\(b["Y"]!) \(b["Width"]!)x\(b["Height"]!) level \(w["kCGWindowLayer"]!)]" }
  print(o)
case "slide": // ms y: how far out the pane is, many times a second
  typealias Grab = @convention(c) (CGDirectDisplayID, CGRect) -> Unmanaged<CGImage>?
  let grab = unsafeBitCast(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGDisplayCreateImageForRect"), to: Grab.self)
  let y = Double(a[3])!; let t0 = Date(); var last = -1, n = 0, o = ""
  while Date().timeIntervalSince(t0) * 1000 < Double(a[2])! {
    let ms = Int(Date().timeIntervalSince(t0) * 1000)
    guard let im = grab(CGMainDisplayID(), CGRect(x: 0, y: y, width: 440, height: 1))?.takeRetainedValue(), let d = im.dataProvider?.data, let b = CFDataGetBytePtr(d) else { o = "no picture"; break }
    let step = im.bitsPerPixel / 8, per = max(1, im.width / 440); var w = 0
    while w < 440 && b[w * per * step] > 200 { w += 1 }
    n += 1; if w != last { o += "\(ms)ms:\(w) "; last = w }
  }
  print(o, "(\(n) looks)")
case "full": // the front window goes full screen
  key(3, [.maskCommand, .maskControl])
default: break }
