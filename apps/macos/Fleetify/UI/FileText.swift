import AppKit
import FleetifyCore
import SwiftUI

/// The text of a file, with the numbers of its lines before it.
struct FileText: NSViewRepresentable {
    let files: FilesModel
    let colors: [[CodeRun]]
    /// Another number means another text than what the user wrote, or other
    /// colours.
    let stamp: Int
    let colorStamp: Int
    let path: String
    let wraps: Bool
    let tab: UInt8
    /// The line to go to, and how often one was asked for.
    let line: UInt32?
    let asked: Int
    /// Something lies over a part of it.
    let isCovered: Bool
    /// Names lines in the message that is being written.
    let add: @MainActor (ClosedRange<Int>) -> Void

    @Environment(\.look) private var look

    func makeNSView(context _: Context) -> FileTextScroll { FileTextScroll() }

    func updateNSView(_ view: FileTextScroll, context _: Context) {
        view.show(self, look)
    }
}

final class FileTextScroll: NSScrollView {
    private let code = FileTextView.make()
    private var shown: (path: String, stamp: Int)?
    private var look: (colorStamp: Int, tab: UInt8, isDark: Bool)?
    private var asked = 0
    private var isCovered = false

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

    override var findBarView: NSView? { didSet { ringFind() } }

    /// The bar that finds leaves the keyboard to nobody as it goes, and then the
    /// composer gets it. It goes back to the text.
    override var isFindBarVisible: Bool {
        didSet {
            guard oldValue, !isFindBarVisible else { return }
            Task { [weak self] in
                guard let self, let window, !isFindBarVisible else { return }
                window.makeFirstResponder(code)
            }
        }
    }

    override func findBarViewDidChangeHeight() {
        super.findBarViewDidChangeHeight()
        ringFind()
    }

    /// The system draws the ring of the field in the find bar over all else,
    /// also over what covers the bar. It has none there.
    private func ringFind() {
        var views = [findBarView].compactMap(\.self)
        while let view = views.popLast() {
            if view is NSTextField { view.focusRingType = isCovered ? .none : .default }
            views += view.subviews
        }
    }

    fileprivate func show(_ next: FileText, _ look: Look) {
        if isCovered != next.isCovered {
            isCovered = next.isCovered
            ringFind()
        }
        next.files.writer = code
        code.typed = { [weak files = next.files] in files?.typed($0) }
        code.add = next.add
        code.paint(look)
        if code.wraps != next.wraps { code.wrap(next.wraps, within: frame.width) }
        let isOther = shown.map { $0 != (next.path, next.stamp) } ?? true
        let now = (colorStamp: next.colorStamp, tab: next.tab, isDark: look.isDark)
        if isOther || self.look.map({ $0 != now }) ?? true { code.style(tab: next.tab, look) }
        if isOther {
            let isSameFile = shown?.path == next.path
            shown = (next.path, next.stamp)
            let top = contentView.bounds.origin
            code.set(next.files.text)
            code.color(next.colors)
            code.fit(within: frame.width)
            contentView.scroll(to: isSameFile ? top : .zero)
            reflectScrolledClipView(contentView)
        } else if self.look.map({ $0 != now }) ?? true {
            code.color(next.colors)
            if self.look?.tab != now.tab { code.fit(within: frame.width) }
        }
        self.look = now
        guard let line = next.line, next.asked != asked, !next.files.text.isEmpty else { return }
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
    /// The button that adds a line to the chat, and how near to the text the
    /// pointer brings it.
    private static let button: CGFloat = 18
    private static let near: CGFloat = 40

    fileprivate var typed: @MainActor (String) -> Void = { _ in }
    fileprivate var add: @MainActor (ClosedRange<Int>) -> Void = { _ in }
    fileprivate private(set) var wraps = true
    /// Where each line begins.
    private var starts = [0]
    private var plain: [NSAttributedString.Key: Any] = [:]
    private var tab = 4
    private var ghost = NSColor.gray
    private var med = NSColor.gray
    private var wash = NSColor.clear
    private var flash = NSColor.clear
    /// The line that was gone to, for a moment.
    private var lit: Int?
    /// The line under the pointer, near the numbers.
    private var hovered: Int?
    /// What is changed isn't what the user writes.
    private var isOwn = false
    /// Its own, which another text empties.
    private let edits = UndoManager()

    override var undoManager: UndoManager? { edits }

    fileprivate static func make() -> FileTextView {
        let view = FileTextView(usingTextLayoutManager: false)
        view.keepsToWhatIsTyped()
        view.usesFindBar = true
        view.isIncrementalSearchingEnabled = true
        view.textContainer?.widthTracksTextView = false
        view.textContainerInset = NSSize(width: 0, height: above)
        view.setAccessibilityLabel("File")
        return view
    }

    // MARK: How it looks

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
        flash = NSColor(look.isDark ? rgb(0xffd666, 0.14) : rgb(0xffc400, 0.18))
        insertionPointColor = NSColor(look.high)
        let selected = look.isDark ? rgb(0x7aaaff, 0.26) : rgb(0x1d63d8, 0.18)
        selectedTextAttributes = [.backgroundColor: NSColor(selected)]
    }

    fileprivate func style(tab: UInt8, _ look: Look) {
        self.tab = Int(tab)
        let style = NSMutableParagraphStyle()
        (style.minimumLineHeight, style.maximumLineHeight) = (Self.line, Self.line)
        style.tabStops = []
        style.defaultTabInterval = CGFloat(tab) * (" " as NSString).size(withAttributes: [.font: Self.font]).width
        // AppKit puts all that a line is higher above its letters; CSS half of it.
        let more = Self.line - (Self.font.ascender - Self.font.descender)
        plain = [
            .font: Self.font, .paragraphStyle: style, .baselineOffset: max(0, more / 2),
            .foregroundColor: NSColor(look.high),
        ]
        typingAttributes = plain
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

    // MARK: What it says

    /// Shows another text. What the user wrote before can't be undone in it.
    fileprivate func set(_ text: String) {
        isOwn = true
        let selected = selectedRange()
        textStorage?.setAttributedString(NSAttributedString(string: text, attributes: plain))
        edits.removeAllActions()
        findLines()
        let length = (string as NSString).length
        let stays = min(selected.location, length)
        setSelectedRange(NSRange(location: stays, length: min(selected.length, length - stays)))
        isOwn = false
    }

    private func findLines() {
        let string = string as NSString
        var next = [0]
        var at = 0
        while at < string.length {
            let end = string.range(of: "\n", range: NSRange(location: at, length: string.length - at))
            guard end.location != NSNotFound else { break }
            at = NSMaxRange(end)
            next.append(at)
        }
        starts = next
    }

    /// Only how it looks changes: what is selected and can be undone stays.
    fileprivate func color(_ colors: [[CodeRun]]) {
        guard let textStorage else { return }
        let length = textStorage.length
        textStorage.beginEditing()
        textStorage.setAttributes(plain, range: NSRange(location: 0, length: length))
        for (start, line) in zip(starts, colors) {
            var from = start
            for run in line {
                let range = NSRange(location: from, length: (run.text as NSString).length)
                guard NSMaxRange(range) <= length else { break }
                from = NSMaxRange(range)
                var own: [NSAttributedString.Key: Any] = [:]
                if let color = run.color { own[.foregroundColor] = NSColor(rgb(color)) }
                if run.isBold { own[.font] = NSFont.monospacedSystemFont(ofSize: Self.size, weight: .semibold) }
                if run.isItalic { own[.obliqueness] = 0.18 }
                if run.isUnderlined { own[.underlineStyle] = NSUnderlineStyle.single.rawValue }
                if !own.isEmpty { textStorage.addAttributes(own, range: range) }
            }
        }
        textStorage.endEditing()
        typingAttributes = plain
        needsDisplay = true
    }

    // MARK: Writing

    override func didChangeText() {
        super.didChangeText()
        guard !isOwn else { return }
        findLines()
        if let width = enclosingScrollView?.frame.width { fit(within: width) }
        typed(string)
    }

    /// Goes on as far in as the line that it ends.
    override func insertNewline(_ sender: Any?) {
        let text = string as NSString
        let caret = selectedRange().location
        let start = starts[line(at: caret)]
        let before = text.substring(with: NSRange(location: start, length: caret - start))
        super.insertNewline(sender)
        let indent = String(before.prefix { $0 == " " || $0 == "\t" })
        if !indent.isEmpty { insertText(indent, replacementRange: selectedRange()) }
    }

    /// Moves what is selected in, or the text after the caret.
    override func insertTab(_: Any?) {
        let selected = selectedRange()
        guard selected.length > 0 else {
            return insertText(String(repeating: " ", count: tab), replacementRange: selected)
        }
        shift { String(repeating: " ", count: self.tab) + $0 }
    }

    /// Moves the lines out.
    override func insertBacktab(_: Any?) {
        shift { line in
            if line.hasPrefix("\t") { return String(line.dropFirst()) }
            let spaces = line.prefix(self.tab).prefix { $0 == " " }.count
            return String(line.dropFirst(spaces))
        }
    }

    /// Changes each line that something is selected of.
    private func shift(_ change: (String) -> String) {
        let selected = selectedRange()
        let (first, last) = selectedLines
        let text = string as NSString
        let end = last + 1 < starts.count ? starts[last + 1] - 1 : text.length
        let range = NSRange(location: starts[first], length: end - starts[first])
        let lines = text.substring(with: range).components(separatedBy: "\n")
        let next = lines.map { $0.isEmpty ? $0 : change($0) }.joined(separator: "\n")
        insertText(next, replacementRange: range)
        let length = (next as NSString).length
        let isCaret = selected.length == 0
        let moved = max(range.location, selected.location + length - range.length)
        setSelectedRange(isCaret ? NSRange(location: moved, length: 0) : NSRange(location: range.location, length: length))
    }

    /// The lines that something is selected of. One that the selection only ends
    /// at isn't.
    private var selectedLines: (first: Int, last: Int) {
        let selected = selectedRange()
        let first = line(at: selected.location)
        return (first, max(first, line(at: max(selected.location, NSMaxRange(selected) - 1))))
    }

    // MARK: Finding

    var isFinding: Bool { enclosingScrollView?.isFindBarVisible == true }

    func find() {
        window?.makeFirstResponder(self)
        let show = NSMenuItem()
        show.tag = NSTextFinder.Action.showFindInterface.rawValue
        performTextFinderAction(show)
    }

    // MARK: Its lines

    /// The line that a place in the text is in.
    private func line(at place: Int) -> Int {
        var (low, high) = (0, starts.count)
        while high - low > 1 {
            let middle = (low + high) / 2
            if starts[middle] <= place { low = middle } else { high = middle }
        }
        return low
    }

    /// Brings a line, counted from 1, to the middle of what shows, and lights it
    /// up for a moment.
    fileprivate func go(to line: Int) {
        guard let layoutManager, let textContainer, let clip = enclosingScrollView?.contentView else { return }
        let nth = min(max(line - 1, 0), starts.count - 1)
        setSelectedRange(NSRange(location: starts[nth], length: 0))
        layoutManager.ensureLayout(for: textContainer)
        let top = place(of: starts[nth])
        let most = max(0, frame.height + (enclosingScrollView?.contentInsets.bottom ?? 0) - clip.bounds.height)
        clip.scroll(to: NSPoint(x: 0, y: min(max(top - clip.bounds.height / 2, 0), most)))
        enclosingScrollView?.reflectScrolledClipView(clip)
        lit = nth
        needsDisplay = true
        Task {
            try? await Task.sleep(for: .milliseconds(1200))
            if lit == nth { lit = nil }
            needsDisplay = true
        }
    }

    /// How far down the line of this place in the text is.
    private func place(of start: Int) -> CGFloat {
        guard let layoutManager else { return 0 }
        guard start < (string as NSString).length else { return layoutManager.extraLineFragmentRect.minY + Self.above }
        let glyph = layoutManager.glyphIndexForCharacter(at: start)
        return layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY + Self.above
    }

    private func bottom(of nth: Int) -> CGFloat {
        nth + 1 < starts.count ? place(of: starts[nth + 1]) : max(place(of: starts[nth]) + Self.line, bounds.maxY - Self.above)
    }

    /// The line that a point is beside.
    private func line(at point: NSPoint) -> Int? {
        guard let layoutManager, let textContainer, point.y >= Self.above else { return nil }
        let inside = NSPoint(x: 0, y: point.y - Self.above)
        guard inside.y < layoutManager.usedRect(for: textContainer).maxY else { return nil }
        let nth = line(at: layoutManager.characterIndex(
            for: inside, in: textContainer, fractionOfDistanceBetweenInsertionPoints: nil
        ))
        // After a line end at the very end the last line has no letters.
        return nth == starts.count - 2 && place(of: starts[nth + 1]) <= point.y ? nth + 1 : nth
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
            if nth == active || nth == lit {
                (nth == lit ? flash : wash).setFill()
                let height = nth + 1 < starts.count ? place(of: starts[nth + 1]) - top : Self.line
                NSRect(x: gutter - 6, y: top, width: bounds.width - gutter + 2, height: max(height, Self.line))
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
        if let hovered, hovered < starts.count { drawButton(in: buttonFrame(of: hovered)) }
    }

    override func setSelectedRanges(
        _ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool
    ) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        needsDisplay = true
    }

    /// Only code is taken, without how it looks.
    override var writablePasteboardTypes: [NSPasteboard.PasteboardType] { [.string] }

    // MARK: The button that adds a line to the chat

    private func buttonFrame(of nth: Int) -> NSRect {
        let top = place(of: starts[nth]) + (Self.line - Self.button) / 2
        return NSRect(x: visibleRect.minX + 4, y: top, width: Self.button, height: Self.button)
    }

    private func drawButton(in frame: NSRect) {
        NSColor(rgb(0x3b82f6)).setFill()
        NSBezierPath(ovalIn: frame).fill()
        let plus = NSBezierPath()
        plus.move(to: NSPoint(x: frame.midX - 4, y: frame.midY))
        plus.line(to: NSPoint(x: frame.midX + 4, y: frame.midY))
        plus.move(to: NSPoint(x: frame.midX, y: frame.midY - 4))
        plus.line(to: NSPoint(x: frame.midX, y: frame.midY + 4))
        plus.lineWidth = 1.6
        plus.lineCapStyle = .round
        NSColor.white.setStroke()
        plus.stroke()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        tracksOnce([.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow])
    }

    private func hover(_ nth: Int?) {
        guard nth != hovered else { return }
        hovered = nth
        needsDisplay = true
    }

    override func mouseMoved(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        hover(point.x <= visibleRect.minX + gutter + Self.near ? line(at: point) : nil)
        if let hovered, buttonFrame(of: hovered).contains(point) {
            NSCursor.pointingHand.set()
        } else {
            super.mouseMoved(with: event)
        }
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        hover(nil)
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        guard let hovered, buttonFrame(of: hovered).contains(point) else { return super.mouseDown(with: event) }
        let (first, last) = selectedLines
        let isInside = selectedRange().length > 0 && (first...last).contains(hovered)
        add(isInside ? first + 1...last + 1 : hovered + 1...hovered + 1)
    }
}
