import AppKit
import SwiftUI

/// The composer's field: its text, what it says while it is empty, and what
/// became of a draft that was to be written better.
struct ComposerField: View {
    let composer: ComposerModel
    let width: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let state = composer.state
        FieldText(
            composer: composer,
            text: composer.text,
            marks: state.marks.map { NSRange(location: $0.start, length: $0.length) },
            isLocked: state.isLocked,
            color: look.high,
            wash: look.ink(0.2)
        )
        .frame(width: width)
        .fixedSize(horizontal: false, vertical: true)
        .background(alignment: .topLeading) {
            if composer.text.isEmpty, !composer.isDropping {
                Line(state.says, Typography.Size.s14, spacing: ComposerTextView.spacing, leading: 1.55)
                    .foregroundStyle(look.dim.opacity(0.8))
                    .comesIn(Motion.Easing.glide.animation(0.42), from: CGSize(width: 0, height: 5))
                    .id(state.says)
                    .padding(.vertical, 5)
                    .padding(.horizontal, 4)
                    .accessibilityHidden(true)
            }
        }
        .overlay(alignment: .bottomTrailing) {
            EnhancedNote(composer: composer)
                .offset(x: -10, y: 22)
        }
        .padding(.leading, 4)
        .padding(.trailing, 6)
    }
}

/// What became of the draft that was to be written better, under the field.
private struct EnhancedNote: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        switch composer.state.enhanced {
        case .no, .underway: EmptyView()
        case .says(let says): note(says, .sparkles, stroke: 1.75)
        case .done:
            Press("Undo enhance", radius: 5) {
                composer.act { $0.undoEnhance() }
            } content: { _ in
                note("Undo enhance", .undo, stroke: 2)
            }
        }
    }

    private func note(_ says: String, _ icon: Glyph, stroke: CGFloat) -> some View {
        HStack(spacing: 6) {
            Icon(icon, 10, stroke: stroke)
            Line(says, Typography.Size.s10_5)
        }
        .foregroundStyle(look.med)
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .onCard(radius: 5, look.srf2, line: look.line)
        .fixedSize()
        .comesIn(Motion.Easing.easeOut.animation(0.15))
    }
}

/// The field's text, in AppKit's own text view: SwiftUI's leaves the arrows, a
/// pasted image and the lines' height to nobody.
private struct FieldText: NSViewRepresentable {
    let composer: ComposerModel
    /// What it holds, by which its height changes.
    let text: String
    /// The files mentioned in it.
    let marks: [NSRange]
    let isLocked: Bool
    let color: Color
    let wash: Color

    func makeNSView(context _: Context) -> NSScrollView {
        let view = ComposerTextView.make(for: composer)
        let scroll = NSScrollView(frame: .zero)
        scroll.drawsBackground = false
        scroll.verticalScrollElasticity = .none
        scroll.documentView = view
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context _: Context) {
        guard let view = scroll.documentView as? ComposerTextView else { return }
        view.marks = marks
        view.isEditable = !isLocked
        view.look(color: NSColor(color), wash: NSColor(wash))
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context _: Context) -> CGSize? {
        guard
            let width = proposal.width, width.isFinite,
            let view = nsView.documentView as? ComposerTextView
        else { return nil }
        return CGSize(width: width, height: view.height(within: width))
    }
}

final class ComposerTextView: NSTextView {
    /// Of the letters, in em.
    static let spacing: CGFloat = -0.006
    private static let size = Typography.Size.s14
    /// CSS's `line-height: 1.55`.
    private static let line: CGFloat = 1.55 * size
    private static let beside: CGFloat = 4
    private static let above: CGFloat = 5
    /// Its height with one line, and at the most.
    private static let heights: ClosedRange<CGFloat> = 31.7...220

    fileprivate weak var composer: ComposerModel?
    fileprivate var marks: [NSRange] = [] {
        didSet { if marks != oldValue { needsDisplay = true } }
    }
    private var color: NSColor?
    /// What it holds is being changed by the core.
    private var isTold = false

    static func make(for composer: ComposerModel) -> ComposerTextView {
        // The older of AppKit's two ways to lay text out, which can say where
        // each part of it is.
        let view = ComposerTextView(usingTextLayoutManager: false)
        view.composer = composer
        view.drawsBackground = false
        view.isRichText = false
        view.importsGraphics = false
        view.usesFontPanel = false
        view.allowsUndo = true
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isAutomaticTextCompletionEnabled = false
        view.inlinePredictionType = .no
        view.textContainerInset = NSSize(width: beside, height: above)
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.minSize = .zero
        view.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
        view.autoresizingMask = [.width]
        view.setAccessibilityLabel("Message")
        composer.field = view
        view.show(composer.text, caret: composer.caret)
        return view
    }

    func focus() { window?.makeFirstResponder(self) }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A chat opens with the keyboard in its field, once the window has it.
        if window != nil { Task { composer?.focus() } }
    }

    /// Holds `text` now, with the caret at `caret`.
    func show(_ text: String, caret: Int) {
        isTold = true
        defer { isTold = false }
        if string != text {
            // What an input method still composes would come after it.
            if hasMarkedText() { inputContext?.discardMarkedText() }
            let whole = NSRange(location: 0, length: (string as NSString).length)
            // While the agent waits for a yes or no only the user is kept out: a
            // view that isn't editable refuses every change.
            let wasEditable = isEditable
            isEditable = true
            defer { isEditable = wasEditable }
            // As if it was typed, so that it can be undone.
            if shouldChangeText(in: whole, replacementString: text) {
                textStorage?.replaceCharacters(in: whole, with: NSAttributedString(string: text, attributes: letters))
                didChangeText()
            }
        }
        typingAttributes = letters
        setSelectedRange(NSRange(location: min(caret, (string as NSString).length), length: 0))
        scrollRangeToVisible(selectedRange())
    }

    fileprivate func look(color: NSColor, wash: NSColor) {
        guard color != self.color else { return }
        self.color = color
        insertionPointColor = color
        selectedTextAttributes = [.backgroundColor: wash]
        typingAttributes = letters
        if let textStorage {
            textStorage.setAttributes(letters, range: NSRange(location: 0, length: textStorage.length))
        }
        needsDisplay = true
    }

    /// How its text is set.
    private var letters: [NSAttributedString.Key: Any] {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = Self.line
        style.maximumLineHeight = Self.line
        let font = NSFont(name: Font.geistName(.regular), size: Self.size) ?? .systemFont(ofSize: Self.size)
        // AppKit puts all that a line is higher above its letters; CSS half of it.
        let more = Self.line - (font.ascender - font.descender)
        return [
            .font: font,
            .kern: Self.spacing * Self.size,
            .paragraphStyle: style,
            .baselineOffset: max(0, more / 2),
            .foregroundColor: color ?? .textColor,
        ]
    }

    /// How high it is `width` wide.
    fileprivate func height(within width: CGFloat) -> CGFloat {
        guard let layoutManager, let textContainer else { return Self.heights.lowerBound }
        if abs(frame.width - width) > 0.1 { setFrameSize(NSSize(width: width, height: frame.height)) }
        layoutManager.ensureLayout(for: textContainer)
        let text = layoutManager.usedRect(for: textContainer).height
        return min(max(text + 2 * Self.above, Self.heights.lowerBound), Self.heights.upperBound)
    }

    override func draw(_ dirty: NSRect) {
        drawMarks()
        super.draw(dirty)
    }

    /// A wash behind each file that is mentioned.
    private func drawMarks() {
        guard !marks.isEmpty, let layoutManager, let textContainer else { return }
        NSColor(rgb(0x60a5fa, 0.18)).setFill()
        let start = textContainerOrigin
        for mark in marks where NSMaxRange(mark) <= (string as NSString).length {
            let letters = layoutManager.glyphRange(forCharacterRange: mark, actualCharacterRange: nil)
            let none = NSRange(location: NSNotFound, length: 0)
            layoutManager.enumerateEnclosingRects(
                forGlyphRange: letters, withinSelectedGlyphRange: none, in: textContainer
            ) { part, _ in
                let part = part.offsetBy(dx: start.x, dy: start.y).insetBy(dx: -2, dy: 0)
                NSBezierPath(roundedRect: part, xRadius: 3, yRadius: 3).fill()
            }
        }
    }

    // MARK: What the user does in it

    override func didChangeText() {
        super.didChangeText()
        tell()
    }

    override func setSelectedRanges(_ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        tell()
    }

    private func tell() {
        if !isTold { composer?.typed(string, caret: selectedRange().location) }
    }

    private var hasOnlyCaret: Bool { selectedRange().length == 0 }

    override func doCommand(by selector: Selector) {
        guard let composer else { return super.doCommand(by: selector) }
        switch selector {
        case #selector(insertNewline(_:)):
            // With Shift held it is a line's end, as with Option.
            if NSApplication.shared.currentEvent?.modifierFlags.contains(.shift) == true { return endLine() }
            composer.act { $0.enter() }
        case #selector(insertNewlineIgnoringFieldEditor(_:)), #selector(insertLineBreak(_:)):
            endLine()
        case #selector(insertTab(_:)):
            if !composer.act({ $0.tab() }) { window?.selectNextKeyView(self) }
        case #selector(insertBacktab(_:)):
            if !composer.act({ $0.backTab() }) { window?.selectPreviousKeyView(self) }
        case #selector(moveUp(_:)) where hasOnlyCaret && composer.arrow(up: true): break
        case #selector(moveDown(_:)) where hasOnlyCaret && composer.arrow(up: false): break
        default: super.doCommand(by: selector)
        }
    }

    private func endLine() {
        insertText("\n", replacementRange: selectedRange())
    }

    override func paste(_ sender: Any?) {
        if composer?.pasteImages() != true { super.paste(sender) }
    }

    // MARK: Files held over it

    // The unit around it takes them too, but AppKit asks this one here.
    override var acceptableDragTypes: [NSPasteboard.PasteboardType] {
        super.acceptableDragTypes + [.fileURL]
    }

    private func files(in drag: any NSDraggingInfo) -> [URL] {
        let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
        return drag.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: options) as? [URL] ?? []
    }

    override func draggingEntered(_ drag: any NSDraggingInfo) -> NSDragOperation {
        guard !files(in: drag).isEmpty else { return super.draggingEntered(drag) }
        composer?.isOverField = true
        return .copy
    }

    override func draggingUpdated(_ drag: any NSDraggingInfo) -> NSDragOperation {
        composer?.isOverField == true ? .copy : super.draggingUpdated(drag)
    }

    override func draggingExited(_ drag: (any NSDraggingInfo)?) {
        if composer?.isOverField == true { composer?.isOverField = false } else { super.draggingExited(drag) }
    }

    override func prepareForDragOperation(_ drag: any NSDraggingInfo) -> Bool {
        composer?.isOverField == true || super.prepareForDragOperation(drag)
    }

    override func performDragOperation(_ drag: any NSDraggingInfo) -> Bool {
        guard let composer, composer.isOverField else { return super.performDragOperation(drag) }
        composer.isOverField = false
        composer.attach(files(in: drag))
        return true
    }

    override func concludeDragOperation(_ drag: (any NSDraggingInfo)?) {
        // It would go on to put the files' names in.
        if drag.map({ files(in: $0).isEmpty }) ?? true { super.concludeDragOperation(drag) }
    }
}
