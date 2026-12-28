import AppKit
import FleetifyCore
import SwiftUI

extension NSView {
    /// What of the view isn't scrolled away. Since macOS 14 views don't clip what
    /// they draw, and `visibleRect` reaches past their bounds.
    var seenRect: NSRect { visibleRect.intersection(bounds) }

    /// Whether the pointer is over what shows of the view.
    var isUnderPointer: Bool {
        guard let window, window.isKeyWindow else { return false }
        return seenRect.contains(convert(window.mouseLocationOutsideOfEventStream, from: nil))
    }

    /// Watches the pointer over what shows of the view. An area that is made
    /// anew at each scroll forgets that the pointer was in it, and never tells
    /// that it left.
    func tracksOnce(_ options: NSTrackingArea.Options) {
        let options = options.union(.inVisibleRect)
        guard !trackingAreas.contains(where: { $0.options == options }) else { return }
        addTrackingArea(NSTrackingArea(rect: .zero, options: options, owner: self, userInfo: nil))
    }
}

/// Where a text is among those of its page: the part of the page that it is in,
/// a message, and then its place in that.
struct TextPath: Hashable, Sendable {
    var part: String?
    var places: [Int] = []
}

/// The texts of a page, over which the pointer selects as over one.
@MainActor
final class PageTexts {
    private struct Place: Equatable {
        let path: TextPath
        let index: Int
    }

    /// What a press selects at once, by how often it came.
    private enum By {
        case letters, words, texts
    }

    /// In which order the parts of the page are.
    var order: () -> [String: Int] = { [:] }
    /// Scrolls the page by so much, while the pointer is past its edge.
    var scroll: (CGFloat) -> Void = { _ in }

    /// The text between two places, on a page that keeps only what is in sight.
    var whole: ((End, End) -> String?)?

    /// A place in a text of the page.
    struct End {
        let path: TextPath
        let index: Int
    }

    private weak var area: SelectionAreaView?
    private var texts: [ObjectIdentifier: RichTextView] = [:]
    private var by = By.letters
    /// What the press selected, and what is selected now.
    private var first: (Place, Place)?
    private var range: (Place, Place)?
    /// Where the pointer is while its button is down.
    private var pointer: NSPoint?
    private lazy var frames = Frames { [weak self] _ in self?.goOn() ?? false }

    fileprivate func fill(_ area: SelectionAreaView) { self.area = area }

    func join(_ text: RichTextView) {
        texts[ObjectIdentifier(text)] = text
        if range != nil { show() }
    }

    func leave(_ text: RichTextView) {
        texts[ObjectIdentifier(text)] = nil
        text.select(nil)
    }

    /// A text says something else: what was selected of it isn't there any more.
    /// One that only went on keeps it.
    func changed(_ text: RichTextView) {
        guard let (from, to) = range else { return }
        let isOver = [from, to].contains { $0.path == text.path && $0.index > text.length }
        if isOver { clear() }
    }

    func clear() {
        (first, range) = (nil, nil)
        show()
    }

    // MARK: Selecting

    func press(_ event: NSEvent) {
        area?.takeKeyboard()
        by =
            switch event.clickCount {
            case ...1: .letters
            case 2: .words
            default: .texts
            }
        let at = event.locationInWindow
        let isOnText = texts.values.contains { $0.seenRect.contains($0.convert(at, from: nil)) }
        first = nearest(to: at).map { text, place in
            isOnText ? around(text, place.index) : (place, place)
        }
        range = first
        pointer = at
        show()
        frames.start()
    }

    func drag(_ event: NSEvent) {
        guard pointer != nil else { return }
        pointer = event.locationInWindow
        reach(event.locationInWindow)
    }

    func release() { pointer = nil }

    /// `area` goes away, unless another is behind the page by now.
    fileprivate func letGo(of area: SelectionAreaView) {
        if self.area === area { release() }
    }

    private func reach(_ point: NSPoint) {
        guard let first, let (text, here) = nearest(to: point) else { return }
        let (start, end) = around(text, here.index)
        let comesBefore = comesBefore(order())
        if comesBefore(here, first.0) {
            range = (first.1, start)
        } else {
            range = (first.0, comesBefore(end, first.1) ? first.1 : end)
        }
        show()
    }

    /// Scrolls while the pointer is past the page's edge.
    private func goOn() -> Bool {
        // The release may be somewhere it isn't heard.
        guard let pointer, let area, NSEvent.pressedMouseButtons & 1 != 0 else {
            self.pointer = nil
            return false
        }
        // What scrolls, of which the texts may be only a part.
        let seen = area.enclosingScrollView?.contentView ?? area
        let page = seen.convert(seen.seenRect, to: nil)
        let past = pointer.y > page.maxY ? page.maxY - pointer.y : pointer.y < page.minY ? page.minY - pointer.y : 0
        if past != 0 {
            scroll(min(max(past * 0.2, -24), 24))
            reach(pointer)
        }
        return true
    }

    /// The text nearest to a point of the window, and the place in it: of the
    /// texts beside each other there, the nearest one.
    private func nearest(to point: NSPoint) -> (RichTextView, Place)? {
        var best: (away: (CGFloat, CGFloat), text: RichTextView)?
        for text in texts.values where text.length > 0 {
            let seen = text.seenRect
            guard !seen.isEmpty else { continue }
            let frame = text.convert(seen, to: nil)
            let away = (
                max(frame.minY - point.y, point.y - frame.maxY, 0),
                max(frame.minX - point.x, point.x - frame.maxX, 0)
            )
            if let known = best, away >= known.away { continue }
            best = (away, text)
        }
        return best.map { ($0.text, Place(path: $0.text.path, index: $0.text.place(near: point))) }
    }

    /// What is selected at once at a place: nothing, its word or its text.
    private func around(_ text: RichTextView, _ index: Int) -> (Place, Place) {
        let range =
            switch by {
            case .letters: NSRange(location: index, length: 0)
            case .words: text.word(at: index)
            case .texts: NSRange(location: 0, length: text.length)
            }
        return (
            Place(path: text.path, index: range.location),
            Place(path: text.path, index: NSMaxRange(range))
        )
    }

    private func comesBefore(_ order: [String: Int]) -> (Place, Place) -> Bool {
        func isBefore(_ one: TextPath, _ other: TextPath) -> Bool {
            guard one.part == other.part else {
                return (one.part.flatMap { order[$0] } ?? -1) < (other.part.flatMap { order[$0] } ?? -1)
            }
            return one.places.lexicographicallyPrecedes(other.places)
        }
        return { one, other in
            one.path == other.path ? one.index < other.index : isBefore(one.path, other.path)
        }
    }

    // MARK: What is selected

    var isAnySelected: Bool { range.map { $0 != $1 } ?? false }

    /// Its texts, each on lines of its own.
    var selected: String? {
        guard let range, isAnySelected else { return nil }
        if let whole {
            let (from, to) = comesBefore(order())(range.1, range.0) ? (range.1, range.0) : range
            return whole(End(path: from.path, index: from.index), End(path: to.path, index: to.index))
        }
        let parts = parts()
        return parts.isEmpty ? nil : parts.map { $0.words(in: $1) }.joined(separator: "\n")
    }

    /// The texts that are selected, in the page's order, with what of them is.
    private func parts() -> [(RichTextView, NSRange)] {
        guard let range, isAnySelected else { return [] }
        let order = order()
        // The part that it began or ended in may be gone.
        guard [range.0, range.1].allSatisfy({ $0.path.part.map { order[$0] != nil } ?? true }) else { return [] }
        let comesBefore = comesBefore(order)
        let (from, to) = comesBefore(range.1, range.0) ? (range.1, range.0) : range
        let inOrder = texts.values.sorted {
            comesBefore(Place(path: $0.path, index: 0), Place(path: $1.path, index: 0))
        }
        return inOrder.compactMap { text in
            let (start, end) = (Place(path: text.path, index: 0), Place(path: text.path, index: text.length))
            guard !comesBefore(to, start), !comesBefore(end, from) else { return nil }
            let first = text.path == from.path ? from.index : 0
            let last = min(text.path == to.path ? to.index : text.length, text.length)
            return first < last ? (text, NSRange(location: first, length: last - first)) : nil
        }
    }

    private func show() {
        let shown = Dictionary(uniqueKeysWithValues: parts().map { (ObjectIdentifier($0), $1) })
        for (id, text) in texts { text.select(shown[id]) }
    }

    func copy() {
        guard let selected else { return }
        copyToPasteboard(selected)
    }

    /// Whether a point of the window, from its top left, is on the page.
    func isOnPage(_ point: CGPoint) -> Bool {
        guard let area, let window = area.window?.contentView else { return false }
        let page = area.convert(area.seenRect, to: nil)
        return page.contains(NSPoint(x: point.x, y: window.bounds.height - point.y))
    }
}

@MainActor
func copyToPasteboard(_ text: String) {
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(text, forType: .string)
}

/// What is behind the texts of a page: a press beside a text selects from there
/// too, and the keyboard is on it while something is selected.
struct SelectionArea: NSViewRepresentable {
    let texts: PageTexts
    let scroll: PageScroll

    func makeNSView(context _: Context) -> SelectionAreaView { SelectionAreaView(texts: texts, scroll: scroll) }

    func updateNSView(_: SelectionAreaView, context _: Context) {}
}

final class SelectionAreaView: NSView, NSUserInterfaceValidations {
    private let texts: PageTexts
    private let scroll: PageScroll
    /// The one it is in.
    private weak var page: NSScrollView?

    init(texts: PageTexts, scroll: PageScroll) {
        self.texts = texts
        self.scroll = scroll
        super.init(frame: .zero)
        texts.fill(self)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override var isFlipped: Bool { true }

    override var acceptsFirstResponder: Bool { true }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil, let page = enclosingScrollView else { return }
        self.page = page
        scroll.hold(page)
    }

    override func viewWillMove(toWindow new: NSWindow?) {
        super.viewWillMove(toWindow: new)
        if new == nil {
            texts.letGo(of: self)
            scroll.letGo(of: page)
        }
    }

    fileprivate func takeKeyboard() { window?.makeFirstResponder(self) }

    override func mouseDown(with event: NSEvent) { texts.press(event) }

    override func mouseDragged(with event: NSEvent) { texts.drag(event) }

    override func mouseUp(with _: NSEvent) { texts.release() }

    @objc func copy(_: Any?) { texts.copy() }

    func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        item.action == #selector(copy(_:)) && texts.isAnySelected
    }
}

extension View {
    /// Has the texts in here be selected and copied, apart from the rest of the
    /// page.
    func selectsTexts() -> some View { modifier(SelectsTexts()) }
}

private struct SelectsTexts: ViewModifier {
    /// Has the page scroll on while the pointer is past its edge.
    @MainActor
    private final class Page {
        let texts = PageTexts()
        let scroll = PageScroll(startsAtEnd: false, staysAtEnd: false)

        init() { texts.scroll = { [weak self] in self?.scroll.move(by: $0) } }
    }

    @State private var page = Page()

    func body(content: Content) -> some View {
        content
            .background(SelectionArea(texts: page.texts, scroll: page.scroll))
            .environment(\.pageTexts, page.texts)
    }
}

/// Lies behind what scrolls by itself on a page, and hears a press beside its
/// texts: what is behind the page doesn't.
struct PressArea: NSViewRepresentable {
    @Environment(\.pageTexts) private var texts

    func makeNSView(context _: Context) -> PressAreaView { PressAreaView() }

    func updateNSView(_ view: PressAreaView, context _: Context) { view.texts = texts }
}

final class PressAreaView: NSView {
    fileprivate weak var texts: PageTexts?

    override func mouseDown(with event: NSEvent) { texts?.press(event) }

    override func mouseDragged(with event: NSEvent) { texts?.drag(event) }

    override func mouseUp(with _: NSEvent) { texts?.release() }
}

// MARK: What the texts of a page know of it

private struct TextPathKey: EnvironmentKey {
    static let defaultValue = TextPath()
}

private struct PageTextsKey: EnvironmentKey {
    static let defaultValue: PageTexts? = nil
}

private struct UnderneathKey: EnvironmentKey {
    static let defaultValue = false
}

private struct FollowLinkKey: EnvironmentKey {
    static let defaultValue: (@MainActor @Sendable (LinkTarget) -> Void)? = nil
}

extension EnvironmentValues {
    var textPath: TextPath {
        get { self[TextPathKey.self] }
        set { self[TextPathKey.self] = newValue }
    }

    /// `nil` where text can't be selected.
    var pageTexts: PageTexts? {
        get { self[PageTextsKey.self] }
        set { self[PageTextsKey.self] = newValue }
    }

    /// Something takes the whole window, and this waits unseen under it. AppKit's
    /// views have to be hidden then: they would still set the pointer's shape.
    var isUnderneath: Bool {
        get { self[UnderneathKey.self] }
        set { self[UnderneathKey.self] = newValue }
    }

    /// What a click on a link does.
    var followLink: (@MainActor @Sendable (LinkTarget) -> Void)? {
        get { self[FollowLinkKey.self] }
        set { self[FollowLinkKey.self] = newValue }
    }
}

extension View {
    /// Says where this is among what is beside it, for selecting over all of it.
    func place(_ nth: Int) -> some View {
        transformEnvironment(\.textPath) { $0.places.append(nth) }
    }
}
