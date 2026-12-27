import AppKit
import FleetifyCore
import SwiftUI

/// The text of a file, with the numbers of its lines before it.
struct FileText: NSViewRepresentable {
    let text: String
    let colors: [[CodeRun]]
    /// Another number means another text or other colours.
    let stamp: Int
    let path: String
    let wraps: Bool
    let tab: UInt8
    /// The line to go to, and how often one was asked for.
    let line: UInt32?
    let asked: Int

    @Environment(\.look) private var look

    func makeNSView(context _: Context) -> FileTextScroll { FileTextScroll() }

    func updateNSView(_ view: FileTextScroll, context _: Context) {
        view.show(self, look)
    }
}

final class FileTextScroll: NSScrollView {
    private let code = FileTextView.make()
    private var shown: (stamp: Int, path: String, tab: UInt8, isDark: Bool)?
    private var asked = 0

    init() {
        super.init(frame: .zero)
        drawsBackground = false
        automaticallyAdjustsContentInsets = false
        hasVerticalScroller = true
        hasHorizontalScroller = true
        autohidesScrollers = true
        scrollerStyle = .overlay
        documentView = code
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        // The last line can be scrolled up, as in today's app.
        contentInsets = NSEdgeInsets(top: 0, left: 0, bottom: (size.height * 0.4).rounded(), right: 0)
        code.fit(within: size.width)
    }

    fileprivate func show(_ next: FileText, _ look: Look) {
        let now = (stamp: next.stamp, path: next.path, tab: next.tab, isDark: look.isDark)
        let isSameFile = shown?.path == next.path
        code.paint(look)
        if code.wraps != next.wraps { code.wrap(next.wraps, within: frame.width) }
        if shown.map({ $0 != now }) ?? true {
            shown = now
            let top = contentView.bounds.origin
            code.set(next.text, next.colors, tab: next.tab, look)
            code.fit(within: frame.width)
            contentView.scroll(to: isSameFile ? top : .zero)
            reflectScrolledClipView(contentView)
        }
        guard let line = next.line, next.asked != asked, !next.text.isEmpty else { return }
        asked = next.asked
        // Once it has its place.
        Task { code.go(to: Int(line)) }
    }
}

final class FileTextView: NSTextView {
    private static let size: CGFloat = 12.5
    private static let line: CGFloat = (size * 1.7).rounded()
    private static let above: CGFloat = 10
    private static let after: CGFloat = 16
    private static let font = NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
    private static let digits = NSFont.monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)

    fileprivate private(set) var wraps = true
    /// Where each line begins.
    private var starts = [0]
    private var ghost = NSColor.gray
    private var med = NSColor.gray
    private var wash = NSColor.clear

    fileprivate static func make() -> FileTextView {
        let view = FileTextView(usingTextLayoutManager: false)
        view.keepsToWhatIsTyped()
        view.isEditable = false
        view.textContainer?.widthTracksTextView = false
        view.textContainerInset = NSSize(width: 0, height: above)
        view.setAccessibilityLabel("File")
        return view
    }

    /// The room for the numbers: at least four digits.
    private var gutter: CGFloat {
        let digit = ("0" as NSString).size(withAttributes: [.font: Self.digits]).width
        let count = max(4, String(starts.count).count)
        return (18 + digit * CGFloat(count) + 30).rounded()
    }

    override var textContainerOrigin: NSPoint { NSPoint(x: gutter, y: Self.above) }

    fileprivate func paint(_ look: Look) {
        ghost = NSColor(look.ghost)
        med = NSColor(look.med)
        wash = NSColor(look.ink(0.035))
        insertionPointColor = NSColor(look.high)
        let selected = look.isDark ? rgb(0x7aaaff, 0.26) : rgb(0x1d63d8, 0.18)
        selectedTextAttributes = [.backgroundColor: NSColor(selected)]
    }

    fileprivate func wrap(_ wraps: Bool, within width: CGFloat) {
        self.wraps = wraps
        fit(within: width)
    }

    /// Makes it as wide as there is room, or as its longest line.
    fileprivate func fit(within width: CGFloat) {
        guard let textContainer, let layoutManager, width > 0 else { return }
        let room = max(width - gutter - Self.after, 40)
        textContainer.size = NSSize(width: wraps ? room : 1_000_000, height: .greatestFiniteMagnitude)
        layoutManager.ensureLayout(for: textContainer)
        let used = layoutManager.usedRect(for: textContainer)
        let wide = wraps ? width : max(width, used.width + gutter + Self.after)
        setFrameSize(NSSize(width: wide.rounded(.up), height: (used.height + Self.above * 2).rounded(.up)))
        needsDisplay = true
    }

    /// AppKit would make it as wide as its container.
    override func sizeToFit() {}

    fileprivate func set(_ text: String, _ colors: [[CodeRun]], tab: UInt8, _ look: Look) {
        let style = NSMutableParagraphStyle()
        (style.minimumLineHeight, style.maximumLineHeight) = (Self.line, Self.line)
        style.tabStops = []
        style.defaultTabInterval = CGFloat(tab) * (" " as NSString).size(withAttributes: [.font: Self.font]).width
        // AppKit puts all that a line is higher above its letters; CSS half of it.
        let more = Self.line - (Self.font.ascender - Self.font.descender)
        let plain: [NSAttributedString.Key: Any] = [
            .font: Self.font, .paragraphStyle: style, .baselineOffset: max(0, more / 2),
            .foregroundColor: NSColor(look.high),
        ]
        let whole = NSMutableAttributedString(string: text, attributes: plain)
        let string = whole.string as NSString
        var next = [0]
        var at = 0
        while at < string.length {
            let end = string.range(of: "\n", range: NSRange(location: at, length: string.length - at))
            guard end.location != NSNotFound else { break }
            at = NSMaxRange(end)
            next.append(at)
        }
        starts = next
        for (start, line) in zip(starts, colors) {
            var from = start
            for run in line {
                let range = NSRange(location: from, length: (run.text as NSString).length)
                guard NSMaxRange(range) <= string.length else { break }
                from = NSMaxRange(range)
                var own: [NSAttributedString.Key: Any] = [:]
                if let color = run.color { own[.foregroundColor] = NSColor(rgb(color)) }
                if run.isBold { own[.font] = NSFont.monospacedSystemFont(ofSize: Self.size, weight: .semibold) }
                if run.isItalic { own[.obliqueness] = 0.18 }
                if run.isUnderlined { own[.underlineStyle] = NSUnderlineStyle.single.rawValue }
                if !own.isEmpty { whole.addAttributes(own, range: range) }
            }
        }
        let selected = selectedRange()
        textStorage?.setAttributedString(whole)
        let stays = min(selected.location, string.length)
        setSelectedRange(NSRange(location: stays, length: min(selected.length, string.length - stays)))
        needsDisplay = true
    }

    /// The line that a place in the text is in.
    private func line(at place: Int) -> Int {
        var (low, high) = (0, starts.count)
        while high - low > 1 {
            let middle = (low + high) / 2
            if starts[middle] <= place { low = middle } else { high = middle }
        }
        return low
    }

    /// Brings a line, counted from 1, to the middle of what shows.
    fileprivate func go(to line: Int) {
        guard let layoutManager, let textContainer, let clip = enclosingScrollView?.contentView else { return }
        let start = starts[min(max(line - 1, 0), starts.count - 1)]
        setSelectedRange(NSRange(location: start, length: 0))
        layoutManager.ensureLayout(for: textContainer)
        let top = place(of: start)
        let most = max(0, frame.height + (enclosingScrollView?.contentInsets.bottom ?? 0) - clip.bounds.height)
        clip.scroll(to: NSPoint(x: 0, y: min(max(top - clip.bounds.height / 2, 0), most)))
        enclosingScrollView?.reflectScrolledClipView(clip)
        needsDisplay = true
    }

    /// How far down the line of this place in the text is.
    private func place(of start: Int) -> CGFloat {
        guard let layoutManager else { return 0 }
        guard start < (string as NSString).length else { return layoutManager.extraLineFragmentRect.minY + Self.above }
        let glyph = layoutManager.glyphIndexForCharacter(at: start)
        return layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY + Self.above
    }

    override func drawBackground(in dirty: NSRect) {
        super.drawBackground(in: dirty)
        guard let layoutManager, let textContainer else { return }
        let active = line(at: selectedRange().location)
        let seen = dirty.offsetBy(dx: -gutter, dy: -Self.above)
        let glyphs = layoutManager.glyphRange(forBoundingRect: seen, in: textContainer)
        let letters = layoutManager.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        var nth = line(at: letters.location)
        while nth < starts.count, starts[nth] <= NSMaxRange(letters) {
            let top = place(of: starts[nth])
            if nth == active {
                let end = nth + 1 < starts.count ? place(of: starts[nth + 1]) : top + Self.line
                wash.setFill()
                NSRect(x: gutter - 6, y: top, width: bounds.width - gutter + 2, height: max(end - top, Self.line))
                    .fill(using: .sourceOver)
            }
            let number = "\(nth + 1)" as NSString
            let look: [NSAttributedString.Key: Any] = [
                .font: Self.digits, .foregroundColor: nth == active ? med : ghost,
            ]
            let size = number.size(withAttributes: look)
            number.draw(
                at: NSPoint(x: gutter - 30 - size.width, y: top + ((Self.line - size.height) / 2).rounded()),
                withAttributes: look
            )
            nth += 1
        }
    }

    override func setSelectedRanges(
        _ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool
    ) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        needsDisplay = true
    }

    /// Only code is taken, without how it looks.
    override var writablePasteboardTypes: [NSPasteboard.PasteboardType] { [.string] }
}
