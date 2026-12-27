// Presses keys and the mouse as a user would, for pictures.sh:
//
//   hand key <letter or key code> [cmd] [shift]
//   hand type <text>
//   hand click|double|right|over <x> <y>
//   hand drag <x> <y> <to x> <to y>
//   hand hold <x> <y> <to x> <to y>   the same, without letting go
//   hand let <x> <y>
//   hand scroll <x> <y> <points, down when positive>
//   hand window <app>    waits for a window of the app; fails when none comes
//   hand front <app>     asks for the app to be in front; fails unless it then is
import AppKit
import CoreGraphics
import Foundation

let given = Array(CommandLine.arguments.dropFirst())
let source = CGEventSource(stateID: .hidSystemState)
let numbers = given.dropFirst().compactMap(Double.init)

func rest(_ seconds: Double) { Thread.sleep(forTimeInterval: seconds) }

func mouse(_ type: CGEventType, _ at: CGPoint, _ button: CGMouseButton = .left, count: Int64 = 1) {
    let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: at, mouseButton: button)
    event?.setIntegerValueField(.mouseEventClickState, value: count)
    event?.post(tap: .cghidEventTap)
    rest(0.05)
}

func point(_ nth: Int) -> CGPoint { CGPoint(x: numbers[nth], y: numbers[nth + 1]) }

switch given.first {
case "key":
    let codes: [String: CGKeyCode] = ["1": 18, "2": 19, "3": 20, "4": 21, "a": 0, "b": 11, "c": 8, "n": 45, ",": 43, "escape": 53,
                                      "d": 2, "f": 3, "h": 4, ".": 47, ";": 41, "p": 35, "down": 125, "return": 36]
    guard let code = codes[given[1]] ?? CGKeyCode(given[1]) else { exit(2) }
    for isDown in [true, false] {
        let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: isDown)
        var held: CGEventFlags = []
        if given.contains("cmd") { held.insert(.maskCommand) }
        if given.contains("shift") { held.insert(.maskShift) }
        event?.flags = held
        event?.post(tap: .cghidEventTap)
        rest(0.05)
    }
case "type":
    for letter in given[1] {
        for isDown in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: isDown)
            let units = Array(String(letter).utf16)
            event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            event?.flags = []
            event?.post(tap: .cghidEventTap)
            rest(0.02)
        }
    }
case "over": mouse(.mouseMoved, point(0))
case "click", "double":
    mouse(.mouseMoved, point(0))
    for count in 1...(given[0] == "double" ? 2 : 1) {
        mouse(.leftMouseDown, point(0), count: Int64(count))
        mouse(.leftMouseUp, point(0), count: Int64(count))
    }
case "right":
    mouse(.mouseMoved, point(0), .right)
    mouse(.rightMouseDown, point(0), .right)
    mouse(.rightMouseUp, point(0), .right)
// "hold" is a drag that goes on: "let" ends it where it is.
case "drag", "hold":
    let (from, to) = (point(0), point(2))
    mouse(.mouseMoved, from)
    mouse(.leftMouseDown, from)
    for step in 1...10 {
        let part = Double(step) / 10
        mouse(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * part, y: from.y + (to.y - from.y) * part))
    }
    if given.first == "drag" { mouse(.leftMouseUp, to) }
case "let": mouse(.leftMouseUp, point(0))
case "scroll":
    mouse(.mouseMoved, point(0))
    var left = numbers[2]
    while abs(left) >= 1 {
        let step = min(max(left, -40), 40)
        let event = CGEvent(
            scrollWheelEvent2Source: source, units: .pixel, wheelCount: 1, wheel1: Int32(-step), wheel2: 0, wheel3: 0
        )
        event?.post(tap: .cghidEventTap)
        left -= step
        rest(0.02)
    }
case "window":
    let isThere = {
        let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        return all.contains {
            $0[kCGWindowOwnerName as String] as? String == given[1] && $0[kCGWindowLayer as String] as? Int == 0
        }
    }
    for _ in 0..<60 where !isThere() { rest(0.25) }
    exit(isThere() ? 0 : 1)
case "front":
    let inFront = NSWorkspace.shared.frontmostApplication
    if inFront?.localizedName == given[1] { exit(0) }
    print("In front: \(inFront?.localizedName ?? "nothing")")
    let app = NSWorkspace.shared.runningApplications.first { $0.localizedName == given[1] }
    // Only the one in front may hand that over, so the system is asked to open
    // what already runs.
    if let bundle = app?.bundleURL {
        let open = try? Process.run(URL(fileURLWithPath: "/usr/bin/open"), arguments: [bundle.path])
        open?.waitUntilExit()
        rest(1)
    }
    exit(app?.isActive == true ? 0 : 1)
default: exit(2)
}
