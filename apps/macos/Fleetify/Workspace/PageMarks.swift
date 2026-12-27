import AppKit
import FleetifyCore
import SwiftUI

/// What is drawn over a picture of a page (`workspace/views/browser-annotate.tsx`).
/// Places are parts of the picture, from 0 to 1: a mark stays where it is as the
/// view gets another size, and is as sharp as the picture where both are saved.
enum PageMark: Equatable {
    case pen([CGPoint])
    case box(CGRect)
    case words(String, at: CGPoint)
}

enum PageMarkTool {
    case pen, box, words
}

/// A page that is being marked up: its picture, and what was drawn on it.
struct MarkedPage {
    let picture: NSImage
    var marks: [PageMark] = []
    var writing: Writing?

    /// Words that aren't a mark yet.
    struct Writing: Equatable {
        let at: CGPoint
        var words = ""
    }

    /// What was written stays on the picture.
    mutating func keepWords() {
        let words = writing?.words.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if let writing, !words.isEmpty { marks.append(.words(words, at: writing.at)) }
        writing = nil
    }

    /// Both as one PNG, as large as the picture.
    @MainActor
    func png() -> Data? {
        let read = picture.tiffRepresentation.flatMap { NSBitmapImageRep(data: $0) }
        guard let read, let page = read.cgImage,
            let bits = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: page.width, pixelsHigh: page.height, bitsPerSample: 8,
                samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
                bitsPerPixel: 0),
            let context = NSGraphicsContext(bitmapImageRep: bits)?.cgContext
        else { return nil }
        let size = CGSize(width: page.width, height: page.height)
        context.draw(page, in: CGRect(origin: .zero, size: size))
        // The marks count from the top.
        context.translateBy(x: 0, y: size.height)
        context.scaleBy(x: 1, y: -1)
        PageInk.draw(marks, in: context, size: size)
        return bits.representation(using: .png, properties: [:])
    }
}

/// Draws marks into a context that counts from the top.
enum PageInk {
    static var color: NSColor { NSColor(srgbRed: 1, green: 0x3b / 255, blue: 0x30 / 255, alpha: 1) }

    static func draw(_ marks: [PageMark], in context: CGContext, size: CGSize) {
        let line = max(2, size.width * 3 / 800)
        context.setLineJoin(.round)
        context.setLineCap(.round)
        context.setStrokeColor(color.cgColor)
        context.setLineWidth(line)
        for mark in marks {
            switch mark {
            case .pen(let points):
                let points = points.map { CGPoint(x: $0.x * size.width, y: $0.y * size.height) }
                guard let first = points.first else { continue }
                context.beginPath()
                context.move(to: first)
                for point in points.dropFirst() { context.addLine(to: point) }
                context.strokePath()
            case .box(let place):
                let place = CGRect(
                    x: place.minX * size.width, y: place.minY * size.height, width: place.width * size.width,
                    height: place.height * size.height)
                let corner = min(max(4, line * 1.5), place.width / 2, place.height / 2)
                context.addPath(CGPath(roundedRect: place, cornerWidth: corner, cornerHeight: corner, transform: nil))
                context.strokePath()
            case .words(let words, let at):
                write(words, at: CGPoint(x: at.x * size.width, y: at.y * size.height), size, in: context)
            }
        }
    }

    /// With a white edge, so that they can be read on any page.
    private static func write(_ words: String, at place: CGPoint, _ size: CGSize, in context: CGContext) {
        let letters = max(12, size.width * 16 / 800)
        let font = NSFont.systemFont(ofSize: letters, weight: .semibold)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
        let edge: [NSAttributedString.Key: Any] = [
            .font: font, .strokeWidth: max(3, letters / 4) / letters * 100,
            .strokeColor: NSColor.white.withAlphaComponent(0.92),
        ]
        NSAttributedString(string: words, attributes: edge).draw(at: place)
        NSAttributedString(string: words, attributes: [.font: font, .foregroundColor: color]).draw(at: place)
        NSGraphicsContext.restoreGraphicsState()
    }
}

/// The picture of the page in place of the page, to draw on.
struct PageMarking: View {
    @Bindable var browser: BrowserModel
    let page: MarkedPage

    @State private var drawing: PageMark?
    @State private var began = CGPoint.zero
    @FocusState private var isWriting: Bool

    private var tool: PageMarkTool { browser.tool }

    var body: some View {
        GeometryReader { room in
            let size = room.size
            ZStack(alignment: .topLeading) {
                Image(nsImage: page.picture).resizable().frame(width: size.width, height: size.height)
                Canvas { context, size in
                    let marks = page.marks + (drawing.map { [$0] } ?? [])
                    context.withCGContext { PageInk.draw(marks, in: $0, size: size) }
                }
                .allowsHitTesting(false)
                if let place = page.writing?.at {
                    field.offset(x: place.x * size.width, y: place.y * size.height - 2)
                }
            }
            .contentShape(Rectangle())
            .gesture(draws(in: size))
            .onHover { isOn in
                if isOn { (tool == .words ? NSCursor.iBeam : .crosshair).push() } else { NSCursor.pop() }
            }
        }
        .onChange(of: tool) { browser.keepWords() }
        .accessibilityLabel("The page, to mark up")
    }

    private func draws(in size: CGSize) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { drag in
                let now = part(drag.location, of: size)
                switch tool {
                case .pen:
                    if case .pen(let points) = drawing { drawing = .pen(points + [now]) } else { drawing = .pen([now]) }
                case .box:
                    if drawing == nil { began = now }
                    drawing = .box(
                        CGRect(
                            x: min(began.x, now.x), y: min(began.y, now.y), width: abs(now.x - began.x),
                            height: abs(now.y - began.y)))
                case .words: break
                }
            }
            .onEnded { drag in
                if tool == .words { browser.write(at: part(drag.location, of: size)) }
                let isSeen =
                    switch drawing {
                    case .pen(let points): points.count > 1
                    case .box(let place): place.width > 0.004 && place.height > 0.004
                    case .words, nil: false
                    }
                if isSeen, let drawing { browser.add(drawing) }
                drawing = nil
            }
    }

    private func part(_ point: CGPoint, of size: CGSize) -> CGPoint {
        CGPoint(
            x: min(max(point.x / max(size.width, 1), 0), 1), y: min(max(point.y / max(size.height, 1), 0), 1))
    }

    private var field: some View {
        let red = Color(nsColor: PageInk.color)
        let hint = Text(verbatim: "Type, then press Return").foregroundStyle(red.opacity(0.5))
        return TextField("", text: $browser.words, prompt: hint)
            .textFieldStyle(.plain)
            .font(.system(size: 15, weight: .semibold))
            .foregroundStyle(red)
            .tint(red)
            .focused($isWriting)
            .accessibilityLabel("Text on the page")
            .onSubmit { browser.keepWords() }
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .frame(width: 190)
            .background(box(6).fill(.white.opacity(0.92)))
            .overlay(box(6).strokeBorder(red, lineWidth: 1.5).allowsHitTesting(false))
            .shadow(color: .black.opacity(0.35), radius: 9, y: 6)
            .onAppear { isWriting = true }
    }
}

/// What the user can do while they pick from the page, or mark it up.
struct PageTools: View {
    let app: AppModel
    let browser: BrowserModel

    @Environment(\.look) private var look

    var body: some View {
        // Closer together where there is little room, and then with fewer words.
        ViewThatFits(in: .horizontal) {
            tools(8)
            tools(3)
        }
        .frame(height: 40)
        .float(look)
        .comesIn(Motion.Easing.settle.animation(0.18), from: CGSize(width: 0, height: 3), scale: 0.985)
        .padding(.top, 8)
        .padding(.bottom, 10)
    }

    private func tools(_ gap: CGFloat) -> some View {
        let marked = browser.marked
        return HStack(spacing: gap) {
            tool("Select an element", .mousePointer, isOn: marked == nil) { browser.pickAgain() }
            tool("Draw", .pencil, isOn: marked != nil && browser.tool == .pen) { browser.mark(with: .pen) }
            tool("Box", .square, isOn: marked != nil && browser.tool == .box) { browser.mark(with: .box) }
            tool("Text", .type, isOn: marked != nil && browser.tool == .words) { browser.mark(with: .words) }
            if let marked {
                look.ink(0.14).frame(width: 1, height: 18).padding(.horizontal, 2)
                tool("Undo", .undo, isOn: false) { browser.undoMark() }
                    .disabled(marked.marks.isEmpty)
                button("Save", hint: "Save to Downloads", isPrimary: false) { browser.saveMarked() }
                button("Add to chat", hint: "Add to chat", isPrimary: true) { app.addMarkedToChat(from: browser) }
            } else {
                let mode = browser.settings.picks
                let copied = pagePickModes().first { $0.mode == mode }?.name.lowercased() ?? ""
                Line(
                    mode == .ask ? "Click an element to add it to the chat" : "Each click copies \(copied)", 12.5
                )
                .foregroundStyle(look.med)
            }
            let leave = marked == nil ? "Stop selecting" : "Discard"
            Press(leave, radius: 8, hint: leave) {
                browser.turnPicking()
            } content: { isHovered in
                Icon(.x, 14)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 28, height: 28)
                    .background(box(8).fill(look.ink(isHovered ? 0.08 : 0)))
            }
        }
        .padding(.leading, 8)
        .padding(.trailing, 6)
    }

    private func tool(
        _ name: String, _ icon: Glyph, isOn: Bool, _ action: @escaping @MainActor () -> Void
    ) -> some View {
        MarkTool(name: name, icon: icon, isOn: isOn, action: action)
    }

    private func button(
        _ name: String, hint: String, isPrimary: Bool, _ action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 8, hint: hint, action: action) { isHovered in
            Line(name, 12.5, .medium)
                .foregroundStyle(isPrimary ? look.theme.color.surface.card : look.high)
                .padding(.horizontal, 10)
                .frame(height: 28)
                .background(box(8).fill(isPrimary ? look.high : look.ink(isHovered ? 0.13 : 0.08)))
        }
        .fixedSize()
    }
}

private struct MarkTool: View {
    let name: String
    let icon: Glyph
    let isOn: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let blue = rgb(0x4c8dff)
        Press(name, radius: 8, hint: name, action: action) { isHovered in
            let isLit = isHovered && isEnabled
            Icon(icon, 15)
                .foregroundStyle(isOn ? blue : isLit ? look.high : look.dim)
                .frame(width: 28, height: 28)
                .background(box(8).fill(isOn ? blue.opacity(0.18) : look.ink(isLit ? 0.08 : 0)))
        }
        .opacity(isEnabled ? 1 : 0.35)
    }
}
