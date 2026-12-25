import AppKit
let a = CommandLine.arguments
func key(_ code: CGKeyCode, _ f: CGEventFlags) { for down in [true, false] { let e = CGEvent(keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: code, keyDown: down)!; e.flags = f; e.post(tap: .cghidEventTap); usleep(40000) } }
func mouse(_ t: CGEventType, _ p: CGPoint) { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap); usleep(60000) }
func rect(_ s: NSScreen) -> String { "frame \(s.frame) visible \(s.visibleFrame) scale \(s.backingScaleFactor)" }
switch a[1] {
case "open": key(15, [.maskCommand, .maskShift])
case "esc": key(53, [])
case "type": key(0, [])
case "click": let p = CGPoint(x: Double(a[2])!, y: Double(a[3])!); mouse(.mouseMoved, p); usleep(250000); mouse(.leftMouseDown, p); mouse(.leftMouseUp, p)
case "move": mouse(.mouseMoved, CGPoint(x: Double(a[2])!, y: Double(a[3])!))
case "screens": for s in NSScreen.screens { print(rect(s)) }; print("trusted to post events:", AXIsProcessTrusted(), "to record:", CGPreflightScreenCaptureAccess())
case "say":
  let pid = Int32(a[2])!
  var o = "front=\(NSWorkspace.shared.frontmostApplication?.localizedName ?? "none")"
  for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]] where (w["kCGWindowOwnerPID"] as! Int32) == pid { let b = w["kCGWindowBounds"] as! [String: Any]; o += " [\(w["kCGWindowName"] ?? "") \(b["X"]!),\(b["Y"]!) \(b["Width"]!)x\(b["Height"]!) level \(w["kCGWindowLayer"]!)]" }
  print(o)
case "burst": // dir name ms: how wide the pane is, over time, by where its window's picture is
  let t0 = Date(); var n = 0
  while Date().timeIntervalSince(t0) * 1000 < Double(a[4])! { let ms = Int(Date().timeIntervalSince(t0) * 1000); let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture"); p.arguments = ["-x", String(format: "%@/%@-%04dms.png", a[2], a[3], ms)]; try! p.run(); if n % 1 == 0 { p.waitUntilExit() }; n += 1 }
  print("\(a[3]): \(n) pictures")
default: break }
