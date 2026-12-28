import AppKit
import SwiftUI

/// A field for several lines of code, or of other words that macOS is to leave
/// as they are typed.
struct CodeArea: NSViewRepresentable {
    /// `nil` once the field is closed.
    @Binding var text: String?
    /// What it is called where it can't be seen.
    let name: String
    let size: CGFloat
    /// The height of a line.
    let line: CGFloat
    /// How many lines it is high, or without them as high as its place.
    let rows: Int?
    var isCode = true
    /// It gets the keyboard as it appears.
    var startsFocused = true
    /// It also gets the keyboard whenever this changes.
    var calls = 0
    let color: Color
    /// What lies behind what is selected.
    let wash: Color
    /// It is as high as its text, up to this.
    var most: CGFloat?
    /// Is told whether it has the keyboard.
    var focused: @MainActor (Bool) -> Void = { _ in }
    /// Return does this instead of ending the line, which it does with Shift.
    var entered: (@MainActor () -> Void)?

    func makeNSView(context _: Context) -> NSScrollView {
        let view = CodeAreaView.make(text ?? "", size: size, line: line)
        view.isCode = isCode
        view.startsFocused = startsFocused
        view.calls = calls
        // A press under the last line is one on the field.
        view.minSize = NSSize(width: 0, height: height ?? 0)
        view.fills = rows == nil
        view.setAccessibilityLabel(name)
        let scroll = CodeAreaScroll(frame: .zero)
        scroll.drawsBackground = false
        scroll.verticalScrollElasticity = .none
        scroll.documentView = view
        return scroll
    }

    private var height: CGFloat? { rows.map { CGFloat($0) * line } }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context _: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite else { return nil }
        if let most, let view = nsView.documentView as? CodeAreaView {
            return CGSize(width: width, height: min(max(view.height(within: width), line), most))
        }
        return CGSize(width: width, height: height ?? proposal.height ?? line)
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? CodeAreaView else { return }
        view.turn(on: context.environment.isEnabled)
        // It was sent.
        if most != nil, let text, text.isEmpty, !view.string.isEmpty { view.empty() }
        view.entered = entered
        view.typed = { if text != nil { text = $0 } }
        view.focused = focused
        view.hear(calls)
        view.look(color: NSColor(color), wash: NSColor(wash))
    }
}

/// Scrolls the text while there is more of it that way, and else leaves the
/// wheel to the page around it, as a browser does.
private final class CodeAreaScroll: NSScrollView {
    /// Whether what the fingers do now, until they start anew, is the text's.
    private var isOwn = false

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        guard let view = documentView as? CodeAreaView, view.fills, view.minSize.height != size.height else { return }
        view.minSize.height = size.height
        view.sizeToFit()
    }

    override func scrollWheel(with event: NSEvent) {
        let isOneOfAMouse = event.phase.isEmpty && event.momentumPhase.isEmpty
        if event.phase == .began || isOneOfAMouse { isOwn = hasMore(event.scrollingDeltaY) }
        if isOwn {
            super.scrollWheel(with: event)
        } else {
            nextResponder?.scrollWheel(with: event)
        }
    }

    /// Whether text is out of sight on the side that a turn `way` leads to: over
    /// what shows where that is positive.
    private func hasMore(_ way: CGFloat) -> Bool {
        // Of a height that isn't a whole number something may always be left.
        let least: CGFloat = 1
        let shown = contentView.bounds
        let isOver = shown.minY >= least
        let isUnder = (documentView?.frame.height ?? 0) - shown.maxY >= least
        if way == 0 { return isOver || isUnder }
        return way > 0 ? isOver : isUnder
    }
}

final class CodeAreaView: NSTextView {
    fileprivate var typed: (String) -> Void = { _ in }
    fileprivate var entered: (@MainActor () -> Void)?
    fileprivate var focused: @MainActor (Bool) -> Void = { _ in }
    /// It is at least as high as what it scrolls in.
    fileprivate var fills = false
    fileprivate var isCode = true
    fileprivate var startsFocused = true
    fileprivate var calls = 0
    private var size: CGFloat = 0
    private var line: CGFloat = 0
    private var color: NSColor?

    fileprivate static func make(_ text: String, size: CGFloat, line: CGFloat) -> CodeAreaView {
        let view = CodeAreaView(usingTextLayoutManager: false)
        view.size = size
        view.line = line
        view.keepsToWhatIsTyped()
        view.textContainerInset = .zero
        view.string = text
        return view
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if startsFocused { window?.makeFirstResponder(self) }
    }

    override func becomeFirstResponder() -> Bool {
        let becomes = super.becomeFirstResponder()
        // Not while SwiftUI still updates.
        if becomes { tellFocus() }
        return becomes
    }

    override func resignFirstResponder() -> Bool {
        let resigns = super.resignFirstResponder()
        if resigns { tellFocus() }
        return resigns
    }

    private func tellFocus() {
        Task { focused(window != nil && window?.firstResponder === self) }
    }

    /// SwiftUI turns off only what is its own. Turned off, it takes no keyboard,
    /// and gives away the one it has.
    fileprivate func turn(on: Bool) {
        guard on != isEditable else { return }
        isEditable = on
        isSelectable = on
        // Not while SwiftUI still updates.
        if !on { Task { if !isEditable, window?.firstResponder === self { window?.makeFirstResponder(nil) } } }
    }

    fileprivate func hear(_ calls: Int) {
        guard calls != self.calls else { return }
        self.calls = calls
        // Not while SwiftUI still updates.
        Task { window?.makeFirstResponder(self) }
    }

    fileprivate func look(color: NSColor, wash: NSColor) {
        guard color != self.color else { return }
        self.color = color
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = line
        style.maximumLineHeight = line
        let geist = isCode ? nil : NSFont(name: Font.geistName(.regular), size: size)
        let font = geist ?? .monospacedSystemFont(ofSize: size, weight: .regular)
        // AppKit puts all that a line is higher above its letters; CSS half of it.
        let more = line - (font.ascender - font.descender)
        let letters: [NSAttributedString.Key: Any] = [
            .font: font,
            .paragraphStyle: style,
            .baselineOffset: max(0, more / 2),
            .foregroundColor: color,
        ]
        insertionPointColor = color
        selectedTextAttributes = [.backgroundColor: wash]
        typingAttributes = letters
        if let textStorage {
            textStorage.setAttributes(letters, range: NSRange(location: 0, length: textStorage.length))
        }
    }

    fileprivate func height(within width: CGFloat) -> CGFloat {
        guard let layoutManager, let textContainer else { return line }
        if abs(frame.width - width) > 0.1 { setFrameSize(NSSize(width: width, height: frame.height)) }
        layoutManager.ensureLayout(for: textContainer)
        return layoutManager.usedRect(for: textContainer).height
    }

    /// Takes its text away, which can be undone.
    fileprivate func empty() {
        if hasMarkedText() { inputContext?.discardMarkedText() }
        // Who asks for this knows.
        typed = { _ in }
        insertText("", replacementRange: NSRange(location: 0, length: (string as NSString).length))
    }

    override func didChangeText() {
        super.didChangeText()
        typed(string)
    }

    /// Tab goes on to the next thing, as in a browser.
    override func doCommand(by selector: Selector) {
        let hasShift = NSApplication.shared.currentEvent?.modifierFlags.contains(.shift) == true
        switch selector {
        case #selector(insertNewline(_:)) where entered != nil && !hasShift: entered?()
        case #selector(insertTab(_:)): window?.selectNextKeyView(self)
        case #selector(insertBacktab(_:)): window?.selectPreviousKeyView(self)
        default: super.doCommand(by: selector)
        }
    }
}

extension NSTextView {
    /// Sets it up for text without styles, of which macOS changes nothing, and
    /// which is as wide as the view and as high as it takes.
    func keepsToWhatIsTyped() {
        drawsBackground = false
        isRichText = false
        importsGraphics = false
        usesFontPanel = false
        allowsUndo = true
        isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticDashSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false
        isAutomaticSpellingCorrectionEnabled = false
        isAutomaticTextCompletionEnabled = false
        inlinePredictionType = .no
        textContainer?.lineFragmentPadding = 0
        textContainer?.widthTracksTextView = true
        isVerticallyResizable = true
        isHorizontallyResizable = false
        minSize = .zero
        maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
        autoresizingMask = [.width]
    }
}
