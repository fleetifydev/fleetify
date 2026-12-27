import AppKit
import SwiftUI

/// A field for several lines of code, or of what is written like it. It gets
/// the keyboard as it appears.
struct CodeArea: NSViewRepresentable {
    /// `nil` once the field is closed.
    @Binding var text: String?
    /// What it is called where it can't be seen.
    let name: String
    let size: CGFloat
    /// The height of a line.
    let line: CGFloat
    /// How many lines it is high.
    let rows: Int
    let color: Color
    /// What lies behind what is selected.
    let wash: Color

    func makeNSView(context _: Context) -> NSScrollView {
        let view = CodeAreaView.make(text ?? "", size: size, line: line)
        // A press under the last line is one on the field.
        view.minSize = NSSize(width: 0, height: height)
        view.setAccessibilityLabel(name)
        let scroll = NSScrollView(frame: .zero)
        scroll.drawsBackground = false
        scroll.verticalScrollElasticity = .none
        scroll.documentView = view
        return scroll
    }

    private var height: CGFloat { CGFloat(rows) * line }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView _: NSScrollView, context _: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite else { return nil }
        return CGSize(width: width, height: height)
    }

    func updateNSView(_ scroll: NSScrollView, context _: Context) {
        guard let view = scroll.documentView as? CodeAreaView else { return }
        view.typed = { if text != nil { text = $0 } }
        view.look(color: NSColor(color), wash: NSColor(wash))
    }
}

final class CodeAreaView: NSTextView {
    fileprivate var typed: (String) -> Void = { _ in }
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
        window?.makeFirstResponder(self)
    }

    fileprivate func look(color: NSColor, wash: NSColor) {
        guard color != self.color else { return }
        self.color = color
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = line
        style.maximumLineHeight = line
        let font = NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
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

    override func didChangeText() {
        super.didChangeText()
        typed(string)
    }

    /// Tab goes on to the next thing, as in a browser.
    override func doCommand(by selector: Selector) {
        switch selector {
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
