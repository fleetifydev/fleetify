import AppKit
import CoreText
import FleetifyCore
import SwiftUI

/// A text in one or more styles, with all it takes to set it.
struct RichContent: Equatable {
    var runs: [TextRun]
    var size: CGFloat
    /// The height of a line, of its size.
    var leading: CGFloat = Typography.Body.leading
    /// CSS's `letter-spacing`, in em.
    var spacing: CGFloat = 0
    var wrap = Wrap.words
    /// Its lines have the height of code, whatever font its runs are in.
    var isCode = false
    /// In the serif font of a chat that is read like a book.
    var isSerif = false

    /// How it goes on after a full line.
    enum Wrap {
        /// After a word, or within one that is too long for a line of its own.
        case words
        /// After any letter.
        case letters
        /// Not at all.
        case never
    }
}

extension RichContent {
    /// A text in one style.
    init(
        _ text: String,
        _ size: CGFloat,
        _ look: TextLook,
        leading: CGFloat = Typography.Body.leading,
        wrap: Wrap = .words
    ) {
        self.init(
            runs: [TextRun(text: text, look: look)],
            size: size,
            leading: leading,
            wrap: wrap,
            isCode: look.isCode
        )
    }
}

extension String {
    /// Its lines. To Swift, the two signs that end a line on Windows are one
    /// letter, which isn't the line end that a split looks for.
    var lines: [String] {
        unicodeScalars.split(separator: "\n", omittingEmptySubsequences: false).map { String($0) }
    }
}

/// A part of a text in one style. A line end in it starts a new line.
struct TextRun: Equatable {
    var text: String
    var look: TextLook
}

/// How a part of a text is set, where that differs from what is around it.
struct TextLook: Equatable {
    var color: Color
    var weight = Font.Weight.regular
    var isCode = false
    /// Its size, of the text's.
    var scale: CGFloat = 1
    /// Its own `letter-spacing`, in em.
    var spacing: CGFloat?
    var isItalic = false
    var isUnderlined = false
    var isStruck = false
    /// How far it is above the line, in em of the text's size.
    var raised: CGFloat = 0
    var frame: TextFrame?
    var link: LinkTarget?
    /// The formula to show, whose TeX the part is.
    var math: SetMath?
}

/// The box around a part of a line, as a browser draws one around an inline
/// element: it takes room beside the part, none above or below.
struct TextFrame: Equatable {
    var fill: Color
    var line: Color?
    var radius: CGFloat
    var beside: CGFloat
    var above: CGFloat = 0

    /// How far it reaches out of the part.
    fileprivate var edge: CGFloat { line == nil ? 0 : 1 }
}

/// A text with every letter in its place, for any width. CSS sets lines by
/// other rules than TextKit does, so Core Text gives the letters and this the
/// lines.
@MainActor
final class SetText {
    /// A line of it. An empty one draws nothing.
    struct Line {
        let range: NSRange
        let drawn: CTLine?
        fileprivate(set) var top: CGFloat = 0
        fileprivate(set) var height: CGFloat = 0
        /// From its top.
        fileprivate(set) var baseline: CGFloat = 0
    }

    let content: RichContent
    /// The height of a line without a formula.
    private let lineHeight: CGFloat
    /// From the top of such a line.
    private let baseline: CGFloat
    private let string: NSString
    private let typesetter: CTTypesetter
    /// The parts between the line ends it holds.
    private let paragraphs: [NSRange]
    private let frames: [Framed]
    private let marked: [Marked]
    /// Where the signs are that make room beside a frame: they aren't part of
    /// what the text says.
    private let rooms: Set<Int>
    private let signs: [Sign]
    private var laid: [(width: CGFloat?, lines: [Line])] = []

    private struct Framed {
        let range: NSRange
        let frame: TextFrame
        let ascent: CGFloat
        let descent: CGFloat
    }

    /// A sign that stands for a piece of a formula.
    private struct Sign {
        let at: Int
        let piece: MathPiece
        let em: CGFloat
        let color: Color
        /// Its TeX.
        let says: String

        var width: CGFloat { em * CGFloat(piece.width) }
    }

    /// A part with a line through it, or that is a link.
    private struct Marked {
        let range: NSRange
        let look: TextLook
        let size: CGFloat
    }

    init(_ content: RichContent) {
        self.content = content
        let base = TextFonts.font(content.size, .regular, isCode: content.isCode, isSerif: content.isSerif)
        let (above, below) = (CTFontGetAscent(base).rounded(), CTFontGetDescent(base).rounded())
        lineHeight = content.size * content.leading
        baseline = ((lineHeight - above - below) / 2 + above).rounded()

        let whole = NSMutableAttributedString(string: "")
        var frames: [Framed] = []
        var marked: [Marked] = []
        var rooms: Set<Int> = []
        var signs: [Sign] = []
        for run in content.runs where !run.text.isEmpty {
            let look = run.look
            let size = content.size * look.scale
            let font = TextFonts.font(
                size, look.weight, isCode: look.isCode, isItalic: look.isItalic, isSerif: content.isSerif
            )
            var attributes: [NSAttributedString.Key: Any] = [
                .font: font,
                NSAttributedString.Key(kCTForegroundColorAttributeName as String): NSColor(look.color).cgColor,
            ]
            let spacing = look.spacing.map { $0 * size } ?? content.spacing * content.size
            if spacing != 0 {
                attributes[.kern] = spacing
                // As a browser does with letters that are set apart.
                attributes[.ligature] = 0
            }
            if look.raised != 0 {
                attributes[NSAttributedString.Key(kCTBaselineOffsetAttributeName as String)] =
                    content.size * look.raised
            }
            if run.text.contains("\t") { attributes[.paragraphStyle] = Self.tabs(in: font) }
            let start = whole.length
            if let math = look.math {
                attributes[.kern] = nil
                for (nth, piece) in math.pieces.enumerated() {
                    let sign = Sign(
                        at: whole.length, piece: piece, em: size * CGFloat(Maths.look.scale), color: look.color,
                        says: math.says(nth)
                    )
                    signs.append(sign)
                    whole.append(Self.sign(sign.width, attributes))
                }
            } else if let frame = look.frame {
                let room = Self.room(frame.beside + frame.edge, attributes)
                whole.append(room)
                whole.append(NSAttributedString(string: run.text, attributes: attributes))
                whole.append(room)
                rooms.formUnion([start, whole.length - 1])
                frames.append(
                    Framed(
                        range: NSRange(location: start, length: whole.length - start),
                        frame: frame,
                        ascent: CTFontGetAscent(font).rounded(),
                        descent: CTFontGetDescent(font).rounded()
                    )
                )
            } else {
                whole.append(NSAttributedString(string: run.text, attributes: attributes))
            }
            if look.isStruck || look.isUnderlined || look.link != nil {
                let range = NSRange(location: start, length: whole.length - start)
                marked.append(Marked(range: range, look: look, size: size))
            }
        }
        string = whole.string as NSString
        typesetter = CTTypesetterCreateWithAttributedString(whole)
        paragraphs = Self.paragraphs(of: string)
        self.frames = frames
        self.marked = marked
        self.rooms = rooms
        self.signs = signs
    }

    /// A sign as wide as a piece of a formula, which is drawn in its place.
    private static func sign(_ width: CGFloat, _ attributes: [NSAttributedString.Key: Any]) -> NSAttributedString {
        let kept = UnsafeMutablePointer<CGFloat>.allocate(capacity: 1)
        kept.initialize(to: width)
        var callbacks = CTRunDelegateCallbacks(
            version: kCTRunDelegateCurrentVersion,
            dealloc: { $0.deallocate() },
            getAscent: { _ in 0 },
            getDescent: { _ in 0 },
            getWidth: { $0.load(as: CGFloat.self) }
        )
        var attributes = attributes
        attributes[NSAttributedString.Key(kCTRunDelegateAttributeName as String)] =
            CTRunDelegateCreate(&callbacks, kept)
        return NSAttributedString(string: "\u{fffc}", attributes: attributes)
    }

    /// A sign as wide as the room beside a frame, on which no line ends.
    private static func room(_ width: CGFloat, _ attributes: [NSAttributedString.Key: Any]) -> NSAttributedString {
        let sign = "\u{a0}"
        var attributes = attributes
        attributes[.kern] = nil
        let alone = CTLineCreateWithAttributedString(NSAttributedString(string: sign, attributes: attributes))
        attributes[.kern] = width - CTLineGetTypographicBounds(alone, nil, nil, nil)
        return NSAttributedString(string: sign, attributes: attributes)
    }

    /// Tabs four spaces apart, as in the web's code.
    private static func tabs(in font: CTFont) -> NSParagraphStyle {
        let space = CTLineCreateWithAttributedString(NSAttributedString(string: " ", attributes: [.font: font]))
        let style = NSMutableParagraphStyle()
        style.tabStops = []
        style.defaultTabInterval = 4 * CTLineGetTypographicBounds(space, nil, nil, nil)
        return style
    }

    private static func paragraphs(of string: NSString) -> [NSRange] {
        // As a sign: as a text it isn't found after a carriage return.
        let lineEnd = CharacterSet(charactersIn: "\n")
        var paragraphs: [NSRange] = []
        var start = 0
        while true {
            let rest = NSRange(location: start, length: string.length - start)
            let end = string.rangeOfCharacter(from: lineEnd, options: .literal, range: rest)
            guard end.location != NSNotFound else {
                return paragraphs + [rest]
            }
            paragraphs.append(NSRange(location: start, length: end.location - start))
            start = end.location + 1
        }
    }

    var length: Int { string.length }

    // MARK: Lines

    /// Its lines where they may be this wide. Without a width they end only
    /// where the text says so.
    func lines(within width: CGFloat?) -> [Line] {
        let width = content.wrap == .never ? nil : width
        if let known = laid.first(where: { $0.width == width }) { return known.lines }
        let lines = placed(paragraphs.flatMap { `break`($0, within: width) })
        // A view is asked for a few widths before it gets one.
        if laid.count == 4 { laid.removeFirst() }
        laid.append((width, lines))
        return lines
    }

    /// `lines` below each other. Every one is as high as the text says, but for
    /// one with a formula that reaches further.
    private func placed(_ lines: [Line]) -> [Line] {
        var top: CGFloat = 0
        return lines.map { line in
            var line = line
            var (above, below) = (baseline, lineHeight - baseline)
            for sign in signs where NSLocationInRange(sign.at, line.range) {
                above = max(above, sign.em * CGFloat(max(sign.piece.above, Maths.look.lineAbove)))
                below = max(below, sign.em * CGFloat(max(sign.piece.below, Maths.look.lineBelow)))
            }
            (line.top, line.baseline, line.height) = (top, above, above + below)
            top += line.height
            return line
        }
    }

    /// How much lower a formula makes its first line, in a view this wide.
    func lowered(at width: CGFloat) -> CGFloat {
        lines(shownAt: width).first.map { $0.baseline - baseline } ?? 0
    }

    /// The lines in a view this wide. SwiftUI puts a view's edges on whole
    /// pixels, so it can be a touch narrower or wider than what was asked for.
    func lines(shownAt width: CGFloat) -> [Line] {
        if isWhole(within: width) { return lines(within: nil) }
        let near = laid.last { known in known.width.map { abs($0 - width) < 1 } ?? false }
        return near?.lines ?? lines(within: width)
    }

    /// Whether no line of it has to be broken there.
    private func isWhole(within width: CGFloat) -> Bool { width >= most - 0.5 }

    private func `break`(_ paragraph: NSRange, within width: CGFloat?) -> [Line] {
        guard paragraph.length > 0 else { return [Line(range: paragraph, drawn: nil)] }
        var lines: [Line] = []
        var start = paragraph.location
        while start < NSMaxRange(paragraph) {
            var count = NSMaxRange(paragraph) - start
            if let width {
                // What only rounding puts over the edge still fits.
                let room = Double(width) + 0.01
                let fitting =
                    content.wrap == .letters
                    ? CTTypesetterSuggestClusterBreak(typesetter, start, room)
                    : CTTypesetterSuggestLineBreak(typesetter, start, room)
                count = min(max(fitting, 1), count)
            }
            let drawn = CTTypesetterCreateLine(typesetter, CFRange(location: start, length: count))
            lines.append(Line(range: NSRange(location: start, length: count), drawn: drawn))
            start += count
        }
        return lines
    }

    /// How wide a line is, without the spaces it ends in.
    private func width(of line: Line) -> CGFloat {
        guard let drawn = line.drawn else { return 0 }
        var end = NSMaxRange(line.range)
        while end > line.range.location, [32, 9].contains(string.character(at: end - 1)) { end -= 1 }
        return CTLineGetOffsetForStringIndex(drawn, end, nil)
    }

    /// How wide it is on lines that only end where it says so.
    private(set) lazy var most: CGFloat = lines(within: nil).map { width(of: $0) }.max() ?? 0

    /// How narrow it can be: as its longest word.
    private(set) lazy var least: CGFloat = {
        guard content.wrap == .words else { return content.wrap == .never ? most : content.size }
        var least: CGFloat = 0
        for line in lines(within: nil) {
            guard let drawn = line.drawn else { continue }
            let range = CFRange(location: line.range.location, length: line.range.length)
            let words = CFStringTokenizerCreate(nil, string, range, kCFStringTokenizerUnitLineBreak, nil)
            while !CFStringTokenizerAdvanceToNextToken(words).isEmpty {
                let word = CFStringTokenizerGetCurrentTokenRange(words)
                var end = word.location + word.length
                while end > word.location, [32, 9].contains(string.character(at: end - 1)) { end -= 1 }
                let start = CTLineGetOffsetForStringIndex(drawn, word.location, nil)
                least = max(least, CTLineGetOffsetForStringIndex(drawn, end, nil) - start)
            }
        }
        return least
    }()

    /// How much room it takes where it may be this wide.
    func size(within width: CGFloat?) -> CGSize {
        // A box around text that wraps is as wide as it may be, and never
        // narrower than its longest word.
        let room = width.flatMap { isWhole(within: $0) ? nil : max($0, least, 1) }
        let lines = lines(within: room)
        return CGSize(width: (room ?? most).rounded(.up), height: lines.last.map { $0.top + $0.height } ?? 0)
    }

    // MARK: Drawing

    /// Draws `lines` from the top left on, in a space whose y goes down.
    func draw(
        _ lines: [Line],
        in context: CGContext,
        only dirty: CGRect,
        selected: NSRange?,
        wash: CGColor,
        lit: LinkTarget?
    ) {
        for line in lines {
            let (top, baseline) = (line.top, line.baseline)
            guard let drawn = line.drawn, top + line.height >= dirty.minY - 4, top <= dirty.maxY + 4 else {
                continue
            }
            if let (from, to) = span(of: selected, in: line) {
                context.setFillColor(wash)
                context.fill(CGRect(x: from, y: top, width: to - from, height: line.height))
            }
            for framed in frames { draw(framed, in: context, line, baseline: top + baseline) }
            // Core Text draws upwards. It slants a font after the text's own
            // matrix, so turning that over would slant it to the left.
            context.saveGState()
            context.translateBy(x: 0, y: top + baseline)
            context.scaleBy(x: 1, y: -1)
            context.textMatrix = .identity
            context.textPosition = .zero
            CTLineDraw(drawn, context)
            context.restoreGState()
            for sign in signs where NSLocationInRange(sign.at, line.range) {
                let at = CGPoint(x: CTLineGetOffsetForStringIndex(drawn, sign.at, nil), y: top + baseline)
                Maths.draw(sign.piece, at: at, em: sign.em, color: NSColor(sign.color).cgColor, in: context)
            }
            for part in marked {
                guard let (from, to) = span(of: part.range, in: line) else { continue }
                context.setFillColor(NSColor(part.look.color).cgColor)
                if part.look.isStruck {
                    let y = top + baseline - (part.size * 0.3).rounded()
                    context.fill(CGRect(x: from, y: y, width: to - from, height: 1))
                }
                if part.look.isUnderlined || (part.look.link != nil && part.look.link == lit) {
                    let y = top + baseline + (part.size * 0.12).rounded()
                    context.fill(CGRect(x: from, y: y, width: to - from, height: 1))
                }
            }
        }
    }

    /// Where the part of `range` that is in `line` starts and ends.
    private func span(of range: NSRange?, in line: Line) -> (CGFloat, CGFloat)? {
        guard let drawn = line.drawn, let range else { return nil }
        let part = NSIntersectionRange(range, line.range)
        guard part.length > 0 else { return nil }
        return (
            CTLineGetOffsetForStringIndex(drawn, part.location, nil),
            CTLineGetOffsetForStringIndex(drawn, NSMaxRange(part), nil)
        )
    }

    private func draw(_ framed: Framed, in context: CGContext, _ line: Line, baseline: CGFloat) {
        guard let (from, to) = span(of: framed.range, in: line) else { return }
        let frame = framed.frame
        let reach = frame.above + frame.edge
        let shown = CGRect(
            x: from,
            y: baseline - framed.ascent - reach,
            width: to - from,
            height: framed.ascent + framed.descent + 2 * reach
        )
        // Where it goes on in another line it has no edge.
        var whole = shown
        if framed.range.location < line.range.location {
            whole.origin.x -= 2 * frame.radius
            whole.size.width += 2 * frame.radius
        }
        if NSMaxRange(framed.range) > NSMaxRange(line.range) { whole.size.width += 2 * frame.radius }
        context.saveGState()
        context.clip(to: shown)
        context.setFillColor(NSColor(frame.fill).cgColor)
        context.addPath(
            CGPath(roundedRect: whole, cornerWidth: frame.radius, cornerHeight: frame.radius, transform: nil)
        )
        context.fillPath()
        if let edge = frame.line {
            let radius = frame.radius - 0.5
            context.setStrokeColor(NSColor(edge).cgColor)
            context.setLineWidth(1)
            context.addPath(
                CGPath(
                    roundedRect: whole.insetBy(dx: 0.5, dy: 0.5),
                    cornerWidth: radius,
                    cornerHeight: radius,
                    transform: nil
                )
            )
            context.strokePath()
        }
        context.restoreGState()
    }

    // MARK: What is where

    private func line(at point: CGPoint, in lines: [Line]) -> Line? {
        lines.first { $0.top <= point.y && point.y < $0.top + $0.height }
    }

    /// The place between two letters that is nearest to `point`.
    func place(at point: CGPoint, in lines: [Line]) -> Int {
        guard point.y >= 0 else { return 0 }
        guard let line = line(at: point, in: lines) else { return length }
        guard let drawn = line.drawn, point.x > 0 else { return line.range.location }
        let place = CTLineGetStringIndexForPosition(drawn, CGPoint(x: point.x, y: 0))
        return min(max(place, line.range.location), NSMaxRange(line.range))
    }

    /// The link at `point`.
    func link(at point: CGPoint, in lines: [Line]) -> LinkTarget? {
        guard let line = line(at: point, in: lines) else { return nil }
        for part in marked {
            guard let link = part.look.link, let (from, to) = span(of: part.range, in: line) else { continue }
            if from <= point.x, point.x < to { return link }
        }
        return nil
    }

    /// The word at `place`, or the one sign there.
    func word(at place: Int) -> NSRange {
        func isInWord(_ sign: NSRange) -> Bool {
            guard let first = string.substring(with: sign).first else { return false }
            return first.isLetter || first.isNumber || first == "_" || first == "'"
        }
        var (start, end) = (place, place)
        while start > 0 {
            let sign = string.rangeOfComposedCharacterSequence(at: start - 1)
            guard isInWord(sign) else { break }
            start = sign.location
        }
        while end < length {
            let sign = string.rangeOfComposedCharacterSequence(at: end)
            guard isInWord(sign) else { break }
            end = NSMaxRange(sign)
        }
        if start == end, place < length { return string.rangeOfComposedCharacterSequence(at: place) }
        return NSRange(location: start, length: end - start)
    }

    /// What it says there. A formula says its TeX.
    func words(in range: NSRange) -> String {
        let others = rooms.map { ($0, "") } + signs.map { ($0.at, $0.says) }
        let said = NSMutableString(string: string.substring(with: range))
        for (at, says) in others.sorted(by: { $0.0 > $1.0 }) where NSLocationInRange(at, range) {
            said.replaceCharacters(in: NSRange(location: at - range.location, length: 1), with: says)
        }
        return said as String
    }

    /// All it says.
    var words: String { words(in: NSRange(location: 0, length: length)) }
}

/// The fonts that Core Text sets with, each made once.
@MainActor
enum TextFonts {
    private struct Key: Hashable {
        let size: CGFloat
        let weight: Font.Weight
        let isCode: Bool
        let isItalic: Bool
        let isSerif: Bool
    }

    /// The first of the design's that this Mac has.
    static let serif: String? = {
        let there = Set(NSFontManager.shared.availableFontFamilies)
        return Typography.Chat.Reading.family.first(where: there.contains)
    }()

    private static var made: [Key: CTFont] = [:]

    static func font(
        _ size: CGFloat, _ weight: Font.Weight, isCode: Bool, isItalic: Bool = false, isSerif: Bool = false
    ) -> CTFont {
        let key = Key(size: size, weight: weight, isCode: isCode, isItalic: isItalic, isSerif: isSerif)
        if let known = made[key] { return known }
        if isSerif, !isCode, let font = serif(size, weight, isItalic: isItalic) {
            made[key] = font
            return font
        }
        var font: CTFont
        if isCode {
            font = NSFont.monospacedSystemFont(ofSize: size, weight: weight == .regular ? .regular : .medium) as CTFont
        } else {
            font = CTFontCreateWithName(Font.geistName(weight) as CFString, size, nil)
        }
        if isItalic {
            // Geist has no slanted letters. A browser slants the upright ones by
            // this much.
            var slant = CGAffineTransform(a: 1, b: 0, c: 0.25, d: 1, tx: 0, ty: 0)
            font = CTFontCreateCopyWithAttributes(font, size, &slant, nil)
        }
        made[key] = font
        return font
    }

    private static func serif(_ size: CGFloat, _ weight: Font.Weight, isItalic: Bool) -> CTFont? {
        guard let serif else { return nil }
        // AppKit's own scale, on which 5 is regular and 9 is bold.
        let weight =
            switch weight {
            case .bold: 9
            case .semibold: 8
            case .medium: 6
            default: 5
            }
        let traits: NSFontTraitMask = isItalic ? .italicFontMask : []
        return NSFontManager.shared.font(withFamily: serif, traits: traits, weight: weight, size: size)
    }
}
