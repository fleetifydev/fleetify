import AppKit
import SwiftUI

/// The icons in use, by the names of their files in `apps/gpui/assets/icons`.
enum Glyph: String {
    case activity
    case archive
    case arrowLeft = "arrow-left"
    case arrowRight = "arrow-right"
    case arrowUp = "arrow-up"
    case arrowUpRight = "arrow-up-right"
    case bookBookmark = "book-bookmark"
    case bookOpen = "book-open"
    case bookmark
    case bookmarkCheck = "bookmark-check"
    case bot
    case box
    case brain
    case bug
    case cable
    case chartColumn = "chart-column"
    case chartNoAxesColumn = "chart-no-axes-column"
    case check
    case chevronDown = "chevron-down"
    case chevronLeft = "chevron-left"
    case chevronRight = "chevron-right"
    case chevronUp = "chevron-up"
    case chevronsDownUp = "chevrons-down-up"
    case chevronsUpDown = "chevrons-up-down"
    case circle
    case circleCheck = "circle-check"
    case circleAlert = "circle-exclamation-point"
    case circleArrowDown = "circle-arrow-down"
    case circleDot = "circle-dot"
    case circleCheckBig = "circle-check-big"
    case circleHelp = "circle-question-mark"
    case circleStop = "circle-stop"
    case circleX = "circle-x"
    case clock
    case cloud
    case code
    case codeXml = "code-xml"
    case command
    case copy
    case cornerDownLeft = "corner-down-left"
    case cpu
    case crosshair
    case download
    case ellipsis
    case externalLink = "external-link"
    case eye
    case eyeOff = "eye-off"
    case file
    case fileBraces = "file-braces-corner"
    case fileCode = "file-code"
    case fileImage = "file-image"
    case filePen = "file-pen"
    case fileText = "file-text"
    case foldVertical = "arrows-to-axis-dashed-horizontal"
    case folder
    case folderGit = "folder-git-2"
    case fileDiff = "file-diff"
    case folderOpen = "folder-open"
    case funnel
    case gauge
    case gitBranch = "git-branch"
    case gitFork = "git-fork"
    case gitMerge = "git-merge"
    case gitPullRequestDraft = "git-pull-request-draft"
    case gitPullRequest = "git-pull-request"
    case github
    case globe
    case history = "rotate-ccw-clock"
    case hardDrive = "hard-drive"
    case hourglass
    case info
    case keyboard
    case keyRound = "key-round"
    case layoutDashboard = "layout-dashboard"
    case layoutGrid = "layout-grid"
    case layoutTemplate = "layout-template"
    case library
    case link
    case lightbulb
    case list
    case listChecks = "list-checks"
    case loaderCircle = "loader-circle"
    case lock
    case logIn = "log-in"
    case logOut = "log-out"
    case laptop
    case layers
    case linkHorizontal = "link-horizontal"
    case listTodo = "list-todo"
    case maximize = "maximize-2"
    case messageCircle = "message-circle"
    case messageSquare = "message-square"
    case minimize = "minimize-2"
    case messagesSquare = "messages-square"
    case mic
    case minus
    case monitor
    case moon
    case mousePointer = "mouse-pointer-2"
    case network
    case package
    case palette
    case panelLeft = "panel-left"
    case panelRight = "panel-right"
    case paperclip
    case pencil
    case pencilLine = "pencil-line"
    case pin
    case picture = "image"
    case pinOff = "pin-off"
    case play
    case plug
    case plus
    case refresh = "refresh-cw"
    case `repeat`
    case rotate = "rotate-cw"
    case scanEye = "scan-eye"
    case rotateBack = "rotate-ccw"
    case route
    case scissors
    case scrollText = "scroll-text"
    case search
    case send
    case server
    case settings
    case settings2 = "settings-2"
    case shieldAlert = "shield-exclamation-point"
    case share
    case shield
    case shieldCheck = "shield-check"
    case sparkles
    case square
    case squareMousePointer = "square-mouse-pointer"
    case star
    case store
    case stickyNote = "sticky-note"
    case sun
    case terminal
    case terminalFrame = "square-terminal"
    case timer
    case trash
    case triangleAlert = "triangle-exclamation-point"
    case type
    case undo = "undo-2"
    case upload
    case user
    case userRound = "user-round"
    case users
    case volume = "volume-2"
    case wand = "wand-sparkles"
    case webhook
    case workflow
    case wrench
    case x
    case zap
}

/// An icon in the colour of the text around it. `stroke` is the width of its
/// lines on the grid of 24 that it is drawn on.
struct Icon: View {
    private let name: String
    private let size: CGFloat
    private let stroke: CGFloat
    private let scale: CGFloat

    /// Something that grows and shrinks says by how much with `scale`: its
    /// drawing is then kept once for all of its sizes.
    init(_ glyph: Glyph, _ size: CGFloat, stroke: CGFloat = 2, scale: CGFloat = 1) {
        self.init(named: glyph.rawValue, size, stroke: stroke, scale: scale)
    }

    /// The icon that the core names, or a wrench where there is none by that name.
    init(named name: String, _ size: CGFloat, stroke: CGFloat = 2, scale: CGFloat = 1) {
        self.name = name
        self.size = size
        self.stroke = stroke
        self.scale = scale
    }

    var body: some View {
        Group {
            let known = Drawings.icon(name, size: size, stroke: stroke)
            if let image = known ?? Drawings.icon(Glyph.wrench.rawValue, size: size, stroke: stroke) {
                let picture = Image(nsImage: image).renderingMode(.template)
                if scale == 1 { picture } else { picture.resizable() }
            }
        }
        .frame(width: size * scale, height: size * scale)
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
