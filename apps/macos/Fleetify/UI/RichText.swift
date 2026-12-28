import AppKit
import FleetifyCore
import SwiftUI

/// Text in several styles, which can be selected together with the other texts
/// of its page.
struct RichText: NSViewRepresentable {
    let content: RichContent
    /// It is on a surface, where what is selected shows fainter.
    var isOnSurface = false

    @Environment(\.look) private var look
    @Environment(\.textPath) private var path
    @Environment(\.pageTexts) private var texts
    @Environment(\.followLink) private var follow
    @Environment(\.isUnderneath) private var isUnderneath

    func makeNSView(context _: Context) -> RichTextView { RichTextView() }

    func updateNSView(_ view: RichTextView, context _: Context) {
        view.isHidden = isUnderneath
        view.follow = follow
        view.show(content, wash: wash(look, isOnSurface: isOnSurface))
        view.join(texts, at: path)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: RichTextView, context _: Context) -> CGSize? {
        nsView.size(within: proposal.width)
    }
}

/// What lies behind selected text.
@MainActor
private func wash(_ look: Look, isOnSurface: Bool) -> NSColor {
    let selection = look.theme.color.selection
    return NSColor(isOnSurface ? selection.soft : selection.normal)
}

/// Text whose lines never wrap. What is wider than its place scrolls sideways,
/// with `beside` left free at both ends, and `under` below, where its bar is.
struct WideText: View {
    let content: RichContent
    var beside: CGFloat = 0
    var under: CGFloat = 0
    var isOnSurface = true

    @State private var place = SidePlace()

    var body: some View {
        WideTextArea(content: content, beside: beside, isOnSurface: isOnSurface, place: place)
            .padding(.bottom, under)
            .modifier(SideBar(place: place))
    }
}

private struct WideTextArea: NSViewRepresentable {
    let content: RichContent
    let beside: CGFloat
    let isOnSurface: Bool
    let place: SidePlace

    @Environment(\.look) private var look
    @Environment(\.textPath) private var path
    @Environment(\.pageTexts) private var texts
    @Environment(\.followLink) private var follow
    @Environment(\.isUnderneath) private var isUnderneath

    func makeNSView(context _: Context) -> WideTextView { WideTextView(side: place) }

    func updateNSView(_ view: WideTextView, context _: Context) {
        view.isHidden = isUnderneath
        view.text.follow = follow
        view.text.show(content, wash: wash(look, isOnSurface: isOnSurface))
        view.text.join(texts, at: path)
        view.place(beside: beside)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: WideTextView, context _: Context) -> CGSize? {
        let whole = nsView.whole
        guard let width = proposal.width, width.isFinite else { return whole }
        return CGSize(width: width, height: whole.height)
    }
}

// MARK: The views

final class RichTextView: NSView {
    var follow: (@MainActor (LinkTarget) -> Void)?

    private var letters = SetText(RichContent(runs: [], size: Typography.Body.size))
    private var wash = NSColor.clear
    private(set) weak var texts: PageTexts?
    private(set) var path = TextPath()
    /// What of it is selected.
    private var selected: NSRange?
    /// The link under the pointer.
    private var lit: LinkTarget?
    private var pressed: LinkTarget?

    init() { super.init(frame: .zero) }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override var isFlipped: Bool { true }

    func show(_ content: RichContent, wash: NSColor) {
        if wash != self.wash {
            self.wash = wash
            needsDisplay = true
        }
        guard content != letters.content else { return }
        letters = SetText(content)
        lit = nil
        texts?.changed(self)
        needsDisplay = true
    }

    func size(within width: CGFloat?) -> CGSize {
        letters.size(within: width.flatMap { $0.isFinite ? $0 : nil })
    }

    private var lines: [SetText.Line] { letters.lines(shownAt: bounds.width) }

    override func draw(_ dirty: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        letters.draw(lines, in: context, only: dirty, selected: selected, wash: wash.cgColor, lit: lit)
    }

    override func setFrameSize(_ size: NSSize) {
        let isOther = size != frame.size
        super.setFrameSize(size)
        if isOther { needsDisplay = true }
    }

    // MARK: Selecting

    /// Takes part in what is selected on its page.
    func join(_ texts: PageTexts?, at path: TextPath) {
        let isOther = texts !== self.texts || path != self.path
        guard isOther else { return }
        self.texts?.leave(self)
        self.texts = texts
        self.path = path
        if window != nil { texts?.join(self) }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { texts?.join(self) }
    }

    override func viewWillMove(toWindow new: NSWindow?) {
        super.viewWillMove(toWindow: new)
        if new == nil { texts?.leave(self) }
    }

    func select(_ range: NSRange?) {
        guard range != selected else { return }
        selected = range
        needsDisplay = true
    }

    var length: Int { letters.length }

    /// The place between two letters nearest to `point`, one of the window's.
    /// What is scrolled out of sight isn't reached.
    func place(near point: NSPoint) -> Int {
        var at = convert(point, from: nil)
        let seen = seenRect
        if at.y < seen.minY {
            at.y = seen.minY > 0.5 ? seen.minY : -1
        } else if at.y >= seen.maxY {
            at.y = seen.maxY < bounds.height - 0.5 ? seen.maxY - 1 : bounds.height + 1
        }
        return letters.place(at: at, in: lines)
    }

    func word(at place: Int) -> NSRange { letters.word(at: place) }

    func words(in range: NSRange) -> String { letters.words(in: range) }

    // MARK: The pointer

    private func link(_ event: NSEvent) -> LinkTarget? {
        let at = convert(event.locationInWindow, from: nil)
        guard seenRect.contains(at), let link = letters.link(at: at, in: lines) else { return nil }
        return link == .blocked ? nil : link
    }

    override func mouseDown(with event: NSEvent) {
        pressed = link(event)
        texts?.press(event)
    }

    override func mouseDragged(with event: NSEvent) { texts?.drag(event) }

    override func mouseUp(with event: NSEvent) {
        texts?.release()
        let pressed = pressed
        self.pressed = nil
        if let pressed, texts?.isAnySelected != true, link(event) == pressed { follow?(pressed) }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        tracksOnce([.mouseMoved, .mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow])
        // Scrolled away from under the pointer, it may not hear that it left.
        if !isUnderPointer { light(nil) }
    }

    override func mouseMoved(with event: NSEvent) { look(at: event) }

    override func cursorUpdate(with event: NSEvent) { look(at: event) }

    private func look(at event: NSEvent) {
        light(link(event))
        // What is tracked reaches past the text, over what is beside it.
        guard seenRect.contains(convert(event.locationInWindow, from: nil)) else { return }
        let cursor: NSCursor = lit != nil ? .pointingHand : texts == nil ? .arrow : .iBeam
        cursor.set()
    }

    override func mouseExited(with _: NSEvent) { light(nil) }

    private func light(_ link: LinkTarget?) {
        guard link != lit else { return }
        lit = link
        needsDisplay = true
    }

    // MARK: For a screen reader

    override func isAccessibilityElement() -> Bool { letters.length > 0 }

    override func accessibilityRole() -> NSAccessibility.Role? { .staticText }

    override func accessibilityValue() -> Any? { letters.words }
}

final class WideTextView: NSScrollView {
    let text = RichTextView()
    private let page = Page()
    private var beside: CGFloat = 0
    /// Whether what the fingers do now goes sideways.
    private var isSideways = false

    /// What scrolls: the text, with the room beside it.
    private final class Page: NSView {
        override var isFlipped: Bool { true }
    }

    private let side: SidePlace

    init(side: SidePlace) {
        self.side = side
        super.init(frame: .zero)
        drawsBackground = false
        hasHorizontalScroller = false
        hasVerticalScroller = false
        verticalScrollElasticity = .none
        page.addSubview(text)
        documentView = page
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { side.letGo(of: self) } else { side.hold(self) }
    }

    /// How large it is with nothing out of sight.
    var whole: CGSize {
        let size = text.size(within: nil)
        return CGSize(width: size.width + 2 * beside, height: size.height)
    }

    func place(beside: CGFloat) {
        self.beside = beside
        let size = text.size(within: nil)
        text.frame = NSRect(x: beside, y: 0, width: size.width, height: size.height)
        page.setFrameSize(whole)
    }

    /// A press beside the text selects from there, as anywhere on the page.
    override func mouseDown(with event: NSEvent) { text.texts?.press(event) }

    override func mouseDragged(with event: NSEvent) { text.texts?.drag(event) }

    override func mouseUp(with _: NSEvent) { text.texts?.release() }

    /// The page around it scrolls up and down, also from here.
    override func scrollWheel(with event: NSEvent) {
        let isOneOfAMouse = event.phase.isEmpty && event.momentumPhase.isEmpty
        if event.phase == .began || isOneOfAMouse {
            isSideways = abs(event.scrollingDeltaX) > abs(event.scrollingDeltaY)
        }
        if isSideways {
            super.scrollWheel(with: event)
        } else {
            nextResponder?.scrollWheel(with: event)
        }
    }
}
