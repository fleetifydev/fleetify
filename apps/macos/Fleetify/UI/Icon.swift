import AppKit
import SwiftUI

/// The icons in use, by the names of their files in `apps/gpui/assets/icons`.
enum Glyph: String {
    case arrowUpRight = "arrow-up-right"
    case bookOpen = "book-open"
    case bookmark
    case bookmarkCheck = "bookmark-check"
    case bot
    case chartColumn = "chart-column"
    case chartNoAxesColumn = "chart-no-axes-column"
    case check
    case chevronDown = "chevron-down"
    case chevronLeft = "chevron-left"
    case chevronRight = "chevron-right"
    case chevronsUpDown = "chevrons-up-down"
    case circleAlert = "circle-exclamation-point"
    case circleHelp = "circle-question-mark"
    case codeXml = "code-xml"
    case copy
    case download
    case ellipsis
    case externalLink = "external-link"
    case fileText = "file-text"
    case gauge
    case globe
    case library
    case link
    case logOut = "log-out"
    case messageCircle = "message-circle"
    case messageSquare = "message-square"
    case messagesSquare = "messages-square"
    case monitor
    case moon
    case network
    case panelLeft = "panel-left"
    case pin
    case picture = "image"
    case pinOff = "pin-off"
    case plus
    case `repeat`
    case scissors
    case search
    case server
    case settings
    case sparkles
    case store
    case sun
    case triangleAlert = "triangle-exclamation-point"
    case userRound = "user-round"
    case workflow
    case wrench
}

/// An icon in the colour of the text around it. `stroke` is the width of its
/// lines on the grid of 24 that it is drawn on.
struct Icon: View {
    private let name: String
    private let size: CGFloat
    private let stroke: CGFloat

    init(_ glyph: Glyph, _ size: CGFloat, stroke: CGFloat = 2) {
        self.init(named: glyph.rawValue, size, stroke: stroke)
    }

    /// The icon that the core names, or a wrench where there is none by that name.
    init(named name: String, _ size: CGFloat, stroke: CGFloat = 2) {
        self.name = name
        self.size = size
        self.stroke = stroke
    }

    var body: some View {
        Group {
            let known = Drawings.icon(name, size: size, stroke: stroke)
            if let image = known ?? Drawings.icon(Glyph.wrench.rawValue, size: size, stroke: stroke) {
                Image(nsImage: image).renderingMode(.template)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// The app's own pictures, which it shares with the app for Windows and Linux.
/// Each is read once.
@MainActor
enum Drawings {
    private struct Key: Hashable {
        let file: String
        let size: CGFloat
        let stroke: CGFloat
    }

    /// `nil` for a file that can't be drawn, which is then not tried again.
    private static var drawn: [Key: NSImage?] = [:]

    static func icon(_ name: String, size: CGFloat, stroke: CGFloat) -> NSImage? {
        let file = "icons/\(name).svg"
        return image(Key(file: file, size: size, stroke: stroke)) { data in
            guard stroke != 2 else { return data }
            let drawing = String(decoding: data, as: UTF8.self)
            let width = "stroke-width=\"\(stroke)\""
            return Data(drawing.replacingOccurrences(of: "stroke-width=\"2\"", with: width).utf8)
        }
    }

    static func logo(_ file: String, size: CGFloat) -> NSImage? {
        image(Key(file: "logos/\(file)", size: size, stroke: 0)) { $0 }
    }

    private static func image(_ key: Key, _ change: (Data) -> Data) -> NSImage? {
        if let known = drawn[key] { return known }
        let file = Bundle.main.resourceURL?.appendingPathComponent(key.file)
        let image = file.flatMap { try? Data(contentsOf: $0) }.flatMap { NSImage(data: change($0)) }
        if let image, image.size.width > 0 {
            // As wide as asked for, in its own proportions.
            let height = key.size * image.size.height / image.size.width
            image.size = NSSize(width: key.size, height: height)
        } else {
            NSLog("couldn't draw \(key.file)")
        }
        drawn[key] = .some(image)
        return image
    }
}
