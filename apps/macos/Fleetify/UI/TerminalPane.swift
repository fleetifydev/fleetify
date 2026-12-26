import AppKit
import CoreText
import FleetifyCore
import SwiftUI

/// A terminal (`workspace/xterm-shell.tsx`), in all the room there is.
struct TerminalPane: NSViewRepresentable {
    let terminal: TerminalModel
    /// It gets the keyboard as it appears.
    var startsFocused = false
    /// How large its letters are.
    var letters: UInt8 = 13

    @Environment(\.look) private var look
    @Environment(\.isUnderneath) private var isUnderneath

    func makeNSView(context _: Context) -> TerminalSurface {
        TerminalSurface(terminal, startsFocused: startsFocused)
    }

    func updateNSView(_ view: TerminalSurface, context: Context) {
        view.turn(on: context.environment.isEnabled && !isUnderneath)
        view.set(letters: CGFloat(letters))
        view.show(terminal.changes, isDark: look.isDark, ground: NSColor(look.theme.color.surface.card))
    }
}

/// Draws the letters, each in its cell, and hears what is typed and pressed.
final class TerminalSurface: NSView {
    /// What the pressed pointer does.
    private enum Drag: Equatable {
        case select
        /// It is the program's.
        case program(TerminalButton)
        /// It has the scrollbar, this far below the thumb's top.
        case bar(CGFloat)
    }

    /// The address under the pointer.
    private struct Lit: Equatable {
        let row: Int
        let link: TerminalLink
    }

    /// The scrollbar's height, and its thumb's place in it.
    private struct Bar {
        let whole: CGFloat
        let from: CGFloat
        let height: CGFloat
    }

    /// The colours that it is drawn in.
    private struct Inks {
        let theme: TerminalTheme
        let ground: NSColor
        let own: [NSColor]

        init(isDark: Bool, ground: NSColor) {
            theme = terminalTheme(isDark: isDark)
            self.ground = ground
            own = theme.own.map { NSColor(rgb($0)) }
        }

        subscript(ink: TerminalInk) -> NSColor {
            switch ink {
            case .text: NSColor(rgb(theme.text))
            case .ground: ground
            case .of(let number): own[Int(number) % own.count]
            case .rgb(let hex): NSColor(rgb(hex))
            }
        }

        /// Under what is selected.
        var selection: NSColor {
            let over = NSColor(rgb(theme.selection))
            return ground.blended(withFraction: CGFloat(theme.selectionStrength), of: over) ?? over
        }
    }

    /// The room around the letters.
    private static let above: CGFloat = 12
    private static let under: CGFloat = 6
    private static let before: CGFloat = 18
    private static let after: CGFloat = 16
    /// What is kept free beside them for the scrollbar.
    private static let beside: CGFloat = 14
    /// How high a line is, of its letters.
    private static let line: CGFloat = 1.32
    /// How high the thumb is at least, and the room over and under the bar.
    private static let leastThumb: CGFloat = 28
    private static let aroundBar: CGFloat = 8

    private let terminal: TerminalModel
    private let startsFocused: Bool
    private var shown = -1
    private var isDark = true
    private var inks = Inks(isDark: true, ground: .black)
    /// What shows, until something changes.
    private var known: TerminalFrame?
    private var cell = CGSize(width: 8, height: 19)
    /// From a line's top to what its letters stand on.
    private var baseline: CGFloat = 14
    /// How large the letters are.
    private var size: CGFloat = 13
    /// Text that an input method is still at.
    private var composed = ""
    private var drag: Drag?
    /// Where the pointer is, while it selects.
    private var pulled: CGPoint?
    private var pulls: Task<Void, Never>?
    /// The place that the program last heard of.
    private var told: TerminalPlace?
    private var lit: Lit?
    /// What the wheel turned of a line so far.
    private var turned: CGFloat = 0
    /// When the cursor began to show.
    private var since = ContinuousClock.now
    /// How much of it was drawn last, or `nil` for its outline.
    private var drawn: CGFloat?
    private var blinks: Task<Void, Never>?
    private var hides: Task<Void, Never>?
    private var isScrolling = false
    private var isOver = false
    private var isOverBar = false
    private var isOn = true

    init(_ terminal: TerminalModel, startsFocused: Bool) {
        self.terminal = terminal
        self.startsFocused = startsFocused
        super.init(frame: .zero)
        clipsToBounds = true
        setAccessibilityElement(true)
        setAccessibilityRole(.textArea)
        setAccessibilityLabel("Terminal")
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("not from a nib") }

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { true }
    override var acceptsFirstResponder: Bool { isOn }

    override func accessibilityValue() -> Any? {
        frame().map { $0.lines.map { line in line.runs.map(\.text).joined() }.joined(separator: "\n") }
    }

    func show(_ changes: Int, isDark: Bool, ground: NSColor) {
        if isDark != self.isDark || ground != inks.ground {
            self.isDark = isDark
            inks = Inks(isDark: isDark, ground: ground)
            needsDisplay = true
        }
        guard changes != shown else { return }
        shown = changes
        known = nil
        since = .now
        light(nil)
        needsDisplay = true
    }

    func set(letters: CGFloat) {
        guard letters != size else { return }
        size = letters
        measure()
        fit()
        needsDisplay = true
    }

    private func frame() -> TerminalFrame? {
        if known == nil { known = terminal.screen?.frame() }
        return known
    }

    // MARK: Its room

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        blinks?.cancel()
        pulls?.cancel()
        blinks = nil
        pulls = nil
        guard let window else { return }
        measure()
        fit()
        if startsFocused { window.makeFirstResponder(self) }
        blinks = Task { [weak self] in
            while !Task.isCancelled {
                self?.blink()
                try? await Task.sleep(for: .milliseconds(40))
            }
        }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        measure()
        fit()
    }

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        fit()
        needsDisplay = true
    }

    /// How big a letter is, in whole pixels of the screen from line to line.
    private func measure() {
        let usual = font()
        let scale = window?.backingScaleFactor ?? 2
        let (ascent, descent) = (CTFontGetAscent(usual), CTFontGetDescent(usual))
        let letter = CTLineCreateWithAttributedString(NSAttributedString(string: "W", attributes: [.font: usual]))
        let width = CGFloat(CTLineGetTypographicBounds(letter, nil, nil, nil))
        // As the web, which rounds what is above the letters' line and what is
        // below it.
        let high = ((ascent.rounded() + descent.rounded()) * scale).rounded(.up) * Self.line
        cell = CGSize(width: max(1, width), height: max(1, high.rounded(.down) / scale))
        baseline = (((cell.height - ascent - descent) / 2 + ascent) * scale).rounded() / scale
    }

    private func fit() {
        // Behind another it has no room, and keeps its size.
        guard window != nil, bounds.width > 0, bounds.height > 0 else { return }
        let wide = bounds.width - Self.before - Self.after - Self.beside
        let high = bounds.height - Self.above - Self.under
        let size = TerminalSize(
            columns: Int(max(0, wide) / cell.width), rows: Int(max(0, high) / cell.height)
        )
        terminal.fit(size, isDark: isDark, ground: Self.code(inks.ground))
    }

    /// A colour as a program is told it.
    private static func code(_ color: NSColor) -> UInt32 {
        guard let color = color.usingColorSpace(.sRGB) else { return 0 }
        let byte = { (part: CGFloat) in UInt32((min(max(part, 0), 1) * 255).rounded()) }
        return byte(color.redComponent) << 16 | byte(color.greenComponent) << 8 | byte(color.blueComponent)
    }

    private func font(isBold: Bool = false, isSlanted: Bool = false) -> CTFont {
        let font = NSFont.monospacedSystemFont(ofSize: size, weight: isBold ? .semibold : .regular)
        guard isSlanted else { return font as CTFont }
        let slanted = font.fontDescriptor.withSymbolicTraits(.italic)
        return (NSFont(descriptor: slanted, size: size) ?? font) as CTFont
    }

    // MARK: Drawing

    /// Where `width` letters are, from this place on.
    private func place(row: Int, column: Int, width: Int) -> CGRect {
        CGRect(
            x: Self.before + CGFloat(column) * cell.width, y: Self.above + CGFloat(row) * cell.height,
            width: CGFloat(width) * cell.width, height: cell.height
        )
    }

    override func draw(_ dirty: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.setFillColor(inks.ground.cgColor)
        context.fill(dirty)
        guard let frame = frame() else { return }
        for (row, line) in frame.lines.enumerated() {
            guard place(row: row, column: 0, width: 1).insetBy(dx: 0, dy: -4).maxY >= dirty.minY,
                place(row: row, column: 0, width: 1).minY <= dirty.maxY + 4
            else { continue }
            drawGround(row, line, in: context)
            for run in line.runs { draw(run, row, inks[run.ink], in: context) }
        }
        if let lit {
            let at = place(row: lit.row, column: lit.link.start, width: lit.link.end - lit.link.start)
            context.setFillColor(inks[.text].cgColor)
            context.fill(CGRect(x: at.minX, y: at.minY + baseline + 2, width: at.width, height: 1))
        }
        drawCursor(frame, in: context)
        drawBar(frame, in: context)
    }

    /// What is under the letters: their own ground, and what is selected.
    private func drawGround(_ row: Int, _ line: TerminalLine, in context: CGContext) {
        for run in line.runs where run.ground != .ground {
            context.setFillColor(inks[run.ground].cgColor)
            context.fill(place(row: row, column: Int(run.column), width: Int(run.width)))
        }
        if let part = line.selected, part.end > part.start {
            context.setFillColor(inks.selection.cgColor)
            context.fill(place(row: row, column: Int(part.start), width: Int(part.end - part.start)))
        }
    }

    private func draw(_ run: TerminalRun, _ row: Int, _ color: NSColor, in context: CGContext) {
        let color = run.isDim ? color.withAlphaComponent(color.alphaComponent * 0.5) : color
        let at = place(row: row, column: Int(run.column), width: Int(run.width))
        let text = NSAttributedString(
            string: run.text,
            attributes: [
                .font: font(isBold: run.isBold, isSlanted: run.isSlanted),
                .foregroundColor: color,
                .ligature: 0,
            ]
        )
        // Core Text draws upwards.
        context.saveGState()
        context.translateBy(x: at.minX, y: at.minY + baseline)
        context.scaleBy(x: 1, y: -1)
        context.textMatrix = .identity
        context.textPosition = .zero
        CTLineDraw(CTLineCreateWithAttributedString(text), context)
        context.restoreGState()
        context.setFillColor(color.cgColor)
        if run.isUnderlined {
            context.fill(CGRect(x: at.minX, y: at.minY + baseline + 2, width: at.width, height: 1))
        }
        if run.isStruck {
            context.fill(CGRect(x: at.minX, y: at.minY + baseline - 4, width: at.width, height: 1))
        }
    }

    /// Whether it takes keys. Under a dialog, or the settings, it doesn't.
    func turn(on: Bool) {
        guard on != isOn else { return }
        isOn = on
        if !on, window?.firstResponder === self {
            // Not while SwiftUI is at its views.
            Task { [weak self] in
                guard let self, !self.isOn, self.window?.firstResponder === self else { return }
                self.window?.makeFirstResponder(nil)
            }
        }
    }

    private var hasKeyboard: Bool {
        window?.isKeyWindow == true && window?.firstResponder === self
    }

    private func caret() -> CGFloat {
        let passed = (ContinuousClock.now - since).components
        let milliseconds = passed.seconds * 1000 + passed.attoseconds / 1_000_000_000_000_000
        return CGFloat(terminalCaret(milliseconds: UInt64(max(0, milliseconds))))
    }

    /// Draws the cursor again as often as it changes, while it has the keyboard.
    private func blink() {
        // An outline without the keyboard, and else as strong as it is now.
        guard (hasKeyboard ? caret() : nil) != drawn, let cursor = frame()?.cursor else { return }
        setNeedsDisplay(place(row: Int(cursor.row), column: Int(cursor.column), width: Int(cursor.width)))
    }

    private func drawCursor(_ frame: TerminalFrame, in context: CGContext) {
        let caret = hasKeyboard ? caret() : nil
        drawn = caret
        guard let cursor = frame.cursor else { return }
        let (row, column) = (Int(cursor.row), Int(cursor.column))
        let at = place(row: row, column: column, width: Int(cursor.width))
        guard composed.isEmpty else {
            // What is still composed stands where it will be.
            let width = composed.count
            context.setFillColor(inks.ground.cgColor)
            context.fill(place(row: row, column: column, width: width))
            draw(Self.plain(composed, column, width, isUnderlined: true), row, inks[.text], in: context)
            return
        }
        let color = NSColor(rgb(inks.theme.cursor))
        guard let caret else {
            context.setStrokeColor(color.cgColor)
            context.stroke(at.insetBy(dx: 0.5, dy: 0.5), width: 1)
            return
        }
        context.setFillColor(color.withAlphaComponent(caret).cgColor)
        switch cursor.shape {
        case .block:
            context.addPath(CGPath(roundedRect: at, cornerWidth: 2, cornerHeight: 2, transform: nil))
            context.fillPath()
            let on = NSColor(rgb(inks.theme.onCursor)).withAlphaComponent(caret)
            draw(Self.plain(cursor.letter, column, Int(cursor.width), isUnderlined: false), row, on, in: context)
        case .beam: context.fill(CGRect(x: at.minX, y: at.minY, width: 1, height: at.height))
        case .underline: context.fill(CGRect(x: at.minX, y: at.maxY - 1, width: at.width, height: 1))
        }
    }

    private static func plain(_ text: String, _ column: Int, _ width: Int, isUnderlined: Bool) -> TerminalRun {
        TerminalRun(
            column: UInt32(column), width: UInt32(width), text: text, ink: .text, ground: .ground, isBold: false,
            isDim: false, isSlanted: false, isUnderlined: isUnderlined, isStruck: false
        )
    }

    // MARK: The scrollbar

    /// Where there is something to scroll.
    private func bar(_ frame: TerminalFrame) -> Bar? {
        guard frame.total > frame.rows else { return nil }
        let whole = bounds.height - 2 * Self.aroundBar
        let part = CGFloat(frame.rows) / CGFloat(frame.total)
        let height = min(whole, max(Self.leastThumb, (whole * part).rounded()))
        let from = (whole - height) * CGFloat(frame.above) / CGFloat(frame.total - frame.rows)
        return Bar(whole: whole, from: from.rounded(), height: height)
    }

    private var isPullingBar: Bool {
        if case .bar = drag { true } else { false }
    }

    private func drawBar(_ frame: TerminalFrame, in context: CGContext) {
        guard let bar = bar(frame) else { return }
        let isWide = isOverBar || isPullingBar
        let seen: CGFloat = isWide || isScrolling ? 1 : isOver ? 0.7 : 0
        guard seen > 0 else { return }
        let (before, after): (CGFloat, CGFloat) = isWide ? (2, 2) : (4, 3)
        let at = CGRect(
            x: bounds.maxX - 13 + before, y: Self.aroundBar + bar.from, width: 11 - before - after, height: bar.height
        )
        let ink = NSColor(Look(isDark: isDark).ink(isWide ? 0.4 : 0.22))
        context.setFillColor(ink.withAlphaComponent(ink.alphaComponent * seen).cgColor)
        let corner = min(4, at.width / 2)
        context.addPath(CGPath(roundedRect: at, cornerWidth: corner, cornerHeight: corner, transform: nil))
        context.fillPath()
    }

    /// Shows it for a moment.
    private func showBar() {
        isScrolling = true
        needsDisplay = true
        hides?.cancel()
        hides = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(900))
            guard !Task.isCancelled else { return }
            self?.isScrolling = false
            self?.needsDisplay = true
        }
    }

    private func isOnBar(_ point: CGPoint) -> Bool {
        guard let frame = frame(), bar(frame) != nil else { return false }
        return point.x >= bounds.maxX - 13 && point.x < bounds.maxX - 2
            && point.y >= Self.aroundBar && point.y <= bounds.maxY - Self.aroundBar
    }

    private func pullBar(to point: CGPoint, grabbed: CGFloat) {
        guard let frame = frame(), let bar = bar(frame) else { return }
        let part = (point.y - Self.aroundBar - grabbed) / max(1, bar.whole - bar.height)
        terminal.screen?.scrollTo(part: Float(part))
        showBar()
    }

    // MARK: The mouse

    /// The letter under `point`, which can be beyond an edge.
    private func place(at point: CGPoint) -> TerminalPlace {
        let column = max(0, (point.x - Self.before) / cell.width)
        let row = max(0, (point.y - Self.above) / cell.height)
        return TerminalPlace(
            column: Int(column), row: Int(row), isRight: column.truncatingRemainder(dividingBy: 1) >= 0.5
        )
    }

    /// The same, on the screen.
    private func within(_ point: CGPoint) -> TerminalPlace {
        let place = place(at: point)
        guard let frame = frame() else { return place }
        return TerminalPlace(
            column: min(place.column, Int(frame.columns) - 1), row: min(place.row, Int(frame.rows) - 1),
            isRight: place.isRight
        )
    }

    private func point(_ event: NSEvent) -> CGPoint { convert(event.locationInWindow, from: nil) }

    private static func held(_ event: NSEvent) -> TerminalHeld {
        let flags = event.modifierFlags
        return TerminalHeld(
            shift: flags.contains(.shift), alt: flags.contains(.option), control: flags.contains(.control)
        )
    }

    /// With Option it is the user's, whatever the program wants.
    private func isPrograms(_ event: NSEvent) -> Bool {
        terminal.screen?.takesMouse() == true && !event.modifierFlags.contains(.option)
    }

    private func press(_ button: TerminalButton, _ event: NSEvent) -> Bool {
        window?.makeFirstResponder(self)
        guard isPrograms(event) else { return false }
        let place = within(point(event))
        terminal.screen?.mouse(press: .down(button: button), place: place, held: Self.held(event))
        told = place
        drag = .program(button)
        return true
    }

    override func mouseDown(with event: NSEvent) {
        let point = point(event)
        if isOnBar(point), let frame = frame(), let bar = bar(frame) {
            window?.makeFirstResponder(self)
            let on = point.y - Self.aroundBar - bar.from
            let grabbed = on >= 0 && on <= bar.height ? on : bar.height / 2
            drag = .bar(grabbed)
            return pullBar(to: point, grabbed: grabbed)
        }
        if press(.left, event) { return }
        let place = within(point)
        if event.modifierFlags.contains(.shift) {
            terminal.screen?.selectTo(place: place, scroll: 0)
        } else {
            terminal.screen?.select(place: place, clicks: event.clickCount)
        }
        drag = .select
    }

    override func rightMouseDown(with event: NSEvent) { _ = press(.right, event) }
    override func otherMouseDown(with event: NSEvent) { _ = press(.middle, event) }
    override func mouseDragged(with event: NSEvent) { moved(event) }
    override func rightMouseDragged(with event: NSEvent) { moved(event) }
    override func otherMouseDragged(with event: NSEvent) { moved(event) }
    override func mouseMoved(with event: NSEvent) { moved(event) }
    override func mouseUp(with event: NSEvent) { released(event, clicks: event.clickCount) }
    override func rightMouseUp(with event: NSEvent) { released(event, clicks: 0) }
    override func otherMouseUp(with event: NSEvent) { released(event, clicks: 0) }

    override func mouseEntered(with event: NSEvent) {
        isOver = true
        needsDisplay = true
    }

    override func mouseExited(with event: NSEvent) {
        isOver = false
        isOverBar = false
        light(nil)
        needsDisplay = true
    }

    private func moved(_ event: NSEvent) {
        let point = point(event)
        switch drag {
        case .bar(let grabbed): pullBar(to: point, grabbed: grabbed)
        case .select:
            terminal.screen?.selectTo(place: within(point), scroll: 0)
            pull(point)
        case .program(let button): tellMove(event, button)
        case nil:
            let isOnBar = isOnBar(point)
            if isOnBar != isOverBar {
                isOverBar = isOnBar
                needsDisplay = true
                window?.invalidateCursorRects(for: self)
            }
            if isPrograms(event) { tellMove(event, nil) }
            lookForLink(at: point)
        }
    }

    private func tellMove(_ event: NSEvent, _ button: TerminalButton?) {
        let place = within(point(event))
        if let told, told.column == place.column, told.row == place.row { return }
        told = place
        terminal.screen?.mouse(press: .move(button: button), place: place, held: Self.held(event))
    }

    private func released(_ event: NSEvent, clicks: Int) {
        guard let drag else { return }
        self.drag = nil
        pulls?.cancel()
        pulls = nil
        let point = point(event)
        switch drag {
        case .bar: showBar()
        case .program(let button):
            terminal.screen?.mouse(press: .up(button: button), place: within(point), held: Self.held(event))
        case .select:
            guard terminal.screen?.selected() == nil else { return }
            terminal.screen?.selectNone()
            if clicks == 1, let link = link(at: point), let url = URL(string: link.link.address) {
                NSWorkspace.shared.open(url)
            }
        }
    }

    private func link(at point: CGPoint) -> Lit? {
        guard let frame = frame(), point.x >= Self.before, point.y >= Self.above else { return nil }
        let place = place(at: point)
        guard place.column < Int(frame.columns), place.row < Int(frame.rows) else { return nil }
        return terminal.screen?.link(place: place).map { Lit(row: place.row, link: $0) }
    }

    private func lookForLink(at point: CGPoint) { light(link(at: point)) }

    private func light(_ link: Lit?) {
        guard link != lit else { return }
        lit = link
        needsDisplay = true
        window?.invalidateCursorRects(for: self)
    }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: lit != nil ? .pointingHand : isOverBar ? .arrow : .iBeam)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas { removeTrackingArea(area) }
        addTrackingArea(
            NSTrackingArea(
                rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                owner: self, userInfo: nil
            )
        )
    }

    /// Scrolls as long as the pointer selects beyond an edge.
    private func pull(_ point: CGPoint) {
        pulled = point
        guard beyond(point) != 0 else {
            pulls?.cancel()
            pulls = nil
            return
        }
        guard pulls == nil else { return }
        pulls = Task { [weak self] in
            while true {
                try? await Task.sleep(for: .milliseconds(50))
                guard !Task.isCancelled, let self, let point = self.pulled else { return }
                self.terminal.screen?.selectTo(place: self.within(point), scroll: self.beyond(point))
            }
        }
    }

    /// How many lines to go up for a pointer above the letters, or down for one
    /// below them.
    private func beyond(_ point: CGPoint) -> Int32 {
        let lines = { (far: CGFloat) in Int32(min(15, (far / self.cell.height).rounded(.up))) }
        let bottom = bounds.maxY - Self.under
        if point.y < Self.above { return lines(Self.above - point.y) }
        return point.y > bottom ? -lines(point.y - bottom) : 0
    }

    override func scrollWheel(with event: NSEvent) {
        // A wheel that turns by steps goes two lines with each.
        turned += event.hasPreciseScrollingDeltas ? event.scrollingDeltaY / cell.height : event.scrollingDeltaY * 2
        let lines = turned.rounded(.towardZero)
        turned -= lines
        let isUsers = event.modifierFlags.contains(.option)
        let hasScrolled = terminal.screen?.wheel(
            lines: Int32(lines), place: within(point(event)), held: Self.held(event), isUsers: isUsers
        )
        if hasScrolled == true { showBar() }
    }

    // MARK: The keyboard

    override func becomeFirstResponder() -> Bool {
        focusChanged(true)
        return true
    }

    override func resignFirstResponder() -> Bool {
        focusChanged(false)
        return true
    }

    private func focusChanged(_ has: Bool) {
        composed = ""
        since = .now
        terminal.screen?.focus(has: has)
        needsDisplay = true
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let held = event.modifierFlags.intersection([.command, .control, .option, .shift])
        guard isOn, window?.firstResponder === self, held == .command else { return false }
        // Caps Lock makes them capitals.
        switch event.charactersIgnoringModifiers?.lowercased() {
        case "a": terminal.screen?.selectAll()
        case "c": copy(nil)
        case "k": terminal.screen?.clear()
        case "v": paste(nil)
        default: return false
        }
        return true
    }

    @objc func copy(_: Any?) {
        guard let text = terminal.screen?.selected() else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    @objc func paste(_: Any?) {
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
        terminal.screen?.paste(text: text)
    }

    override func keyDown(with event: NSEvent) {
        guard isOn else { return }
        // An input method has its own use for the keys.
        if composed.isEmpty, let key = Self.key(event) {
            _ = terminal.screen?.key(key: key, held: Self.held(event))
            return
        }
        interpretKeyEvents([event])
    }

    /// The terminal's key for one that is pressed. `nil` for what is typed as
    /// text.
    private static func key(_ event: NSEvent) -> TerminalKey? {
        if let known = known[event.keyCode] { return known }
        let flags = event.modifierFlags
        // Option is the program's Meta, as in the design.
        guard flags.contains(.control) || flags.contains(.option), !flags.contains(.command),
            let letter = event.charactersIgnoringModifiers, letter.count == 1
        else { return nil }
        return .letter(letter: letter)
    }

    private static let known: [UInt16: TerminalKey] = [
        36: .enter, 76: .enter, 48: .tab, 51: .backspace, 53: .escape, 126: .up, 125: .down, 123: .left,
        124: .right, 115: .home, 119: .end, 116: .pageUp, 121: .pageDown, 117: .delete, 122: .f(number: 1),
        120: .f(number: 2), 99: .f(number: 3), 118: .f(number: 4), 96: .f(number: 5), 97: .f(number: 6),
        98: .f(number: 7), 100: .f(number: 8), 101: .f(number: 9), 109: .f(number: 10), 103: .f(number: 11),
        111: .f(number: 12),
    ]

    /// What an input method made of keys. The rest that they could mean isn't a
    /// terminal's.
    override func doCommand(by _: Selector) {}
}

/// It has no text of its own but what is composed.
extension TerminalSurface: @preconcurrency NSTextInputClient {
    func insertText(_ string: Any, replacementRange _: NSRange) {
        composed = ""
        needsDisplay = true
        let text = (string as? NSAttributedString)?.string ?? string as? String ?? ""
        guard !text.isEmpty else { return }
        terminal.screen?.write(text: text.replacingOccurrences(of: "\n", with: "\r"))
    }

    func setMarkedText(_ string: Any, selectedRange _: NSRange, replacementRange _: NSRange) {
        composed = (string as? NSAttributedString)?.string ?? string as? String ?? ""
        needsDisplay = true
    }

    func unmarkText() {
        composed = ""
        needsDisplay = true
    }

    func hasMarkedText() -> Bool { !composed.isEmpty }

    func markedRange() -> NSRange {
        composed.isEmpty ? NSRange(location: NSNotFound, length: 0) : NSRange(location: 0, length: composed.utf16.count)
    }

    func selectedRange() -> NSRange { NSRange(location: composed.utf16.count, length: 0) }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func attributedSubstring(forProposedRange _: NSRange, actualRange _: NSRangePointer?) -> NSAttributedString? { nil }
    func characterIndex(for _: NSPoint) -> Int { NSNotFound }

    /// Where an input method opens its choices.
    func firstRect(forCharacterRange _: NSRange, actualRange _: NSRangePointer?) -> NSRect {
        guard let window, let cursor = frame()?.cursor else { return .zero }
        let at = place(row: Int(cursor.row), column: Int(cursor.column), width: 1)
        return window.convertToScreen(convert(at, to: nil))
    }
}
