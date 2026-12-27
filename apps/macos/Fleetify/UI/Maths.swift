import AppKit
import CoreText
import FleetifyCore

/// A formula, set by the core as KaTeX does, or the numbers at its edge.
struct SetMath: Equatable {
    let tex: String
    let isBlock: Bool
    /// The parts between which a line can end.
    let pieces: [MathPiece]
    let tags: MathPiece?

    /// The same TeX is always set the same.
    static func == (one: Self, other: Self) -> Bool {
        one.tex == other.tex && one.isBlock == other.isBlock && one.pieces.count == other.pieces.count
    }

    /// The numbers of its rows, as a formula of their own.
    var numbers: SetMath? { tags.map { SetMath(tex: " ", isBlock: isBlock, pieces: [$0], tags: nil) } }

    /// The TeX of its piece `nth`.
    func says(_ nth: Int) -> String {
        let bytes = tex.utf8
        let ends = pieces.map { Int($0.from) } + [bytes.count]
        guard ends[nth] <= ends[nth + 1], ends[nth + 1] <= bytes.count else { return "" }
        let start = bytes.index(bytes.startIndex, offsetBy: ends[nth])
        let end = bytes.index(bytes.startIndex, offsetBy: ends[nth + 1])
        return String(tex[start..<end])
    }
}

/// Sets formulas, each once: a page is drawn more often than it changes. Draws
/// them with KaTeX's fonts.
@MainActor
enum Maths {
    static let look = mathLook()

    private struct Key: Hashable {
        let tex: String
        let isBlock: Bool
    }

    private struct FontKey: Hashable {
        let font: MathFont
        let size: CGFloat
    }

    private static var known: [Key: SetMath?] = [:]
    private static var fonts: [FontKey: CTFont] = [:]

    /// The formula that `tex` is, in a block of its own or in a line. None if it
    /// can't be read.
    static func formula(_ tex: String, isBlock: Bool) -> SetMath? {
        let key = Key(tex: tex, isBlock: isBlock)
        if let known = known[key] { return known }
        var set = typesetMath(tex: tex, isBlock: isBlock, foreign: [:])
        if let foreign = set?.foreign, !foreign.isEmpty {
            let sizes = foreign.map { ($0, size(of: $0)) }
            set = typesetMath(tex: tex, isBlock: isBlock, foreign: Dictionary(sizes) { first, _ in first })
        }
        let formula = set.map { SetMath(tex: tex, isBlock: isBlock, pieces: $0.pieces, tags: $0.tags) }
        if known.count >= 500 { known.removeAll() }
        known[key] = .some(formula)
        return formula
    }

    /// How large a letter is that KaTeX's fonts lack. A browser goes by how high
    /// their "M" is.
    private static func size(of letter: String) -> ForeignSize {
        let em: CGFloat = 100
        let width = CTLineGetTypographicBounds(line(letter, .text, em, nil), nil, nil, nil)
        return ForeignSize(width: Float(width / em), above: 0.683, below: 0)
    }

    private static func font(_ font: MathFont, _ size: CGFloat) -> CTFont {
        let key = FontKey(font: font, size: size)
        if let known = fonts[key] { return known }
        // What KaTeX's style sheet names after its own.
        let name = mathFontName(font: font) ?? "Times New Roman"
        let made = CTFontCreateWithName(name as CFString, size, nil)
        if fonts.count >= 200 { fonts.removeAll() }
        fonts[key] = made
        return made
    }

    private static func line(_ letter: String, _ font: MathFont, _ size: CGFloat, _ color: CGColor?) -> CTLine {
        var attributes: [NSAttributedString.Key: Any] = [.font: self.font(font, size)]
        if let color { attributes[NSAttributedString.Key(kCTForegroundColorAttributeName as String)] = color }
        return CTLineCreateWithAttributedString(NSAttributedString(string: letter, attributes: attributes))
    }

    // MARK: Drawing

    /// Draws `piece` from `at`, its left edge on the baseline, in a space whose y
    /// goes down, in `color` where it has none of its own.
    static func draw(_ piece: MathPiece, at start: CGPoint, em: CGFloat, color: CGColor, in context: CGContext) {
        func place(_ x: Float, _ y: Float) -> CGPoint {
            CGPoint(x: start.x + em * CGFloat(x), y: start.y + em * CGFloat(y))
        }
        for mark in piece.marks {
            switch mark {
            case .letter(let letter, let font, let x, let y, let size, let own):
                let drawn = line(letter, font, em * CGFloat(size), own.map(ink) ?? color)
                let at = place(x, y)
                context.saveGState()
                context.translateBy(x: at.x, y: at.y)
                context.scaleBy(x: 1, y: -1)
                context.textMatrix = .identity
                context.textPosition = .zero
                CTLineDraw(drawn, context)
                context.restoreGState()
            case .bar(let x, let y, let width, let height, let own):
                context.setFillColor(own.map(ink) ?? color)
                context.fill(bar(place(x, y), em * CGFloat(width), em * CGFloat(height), in: context))
            case .shape(let steps, let isFilled, let own):
                context.addPath(path(steps, place))
                if isFilled {
                    context.setFillColor(own.map(ink) ?? color)
                    context.fillPath()
                } else {
                    context.setStrokeColor(own.map(ink) ?? color)
                    context.setLineWidth(CGFloat(look.stroke))
                    context.strokePath()
                }
            }
        }
    }

    /// `0xRRGGBBAA` as a colour.
    private static func ink(_ color: UInt32) -> CGColor {
        func part(_ shift: UInt32) -> CGFloat { CGFloat(color >> shift & 0xff) / 255 }
        return CGColor(srgbRed: part(24), green: part(16), blue: part(8), alpha: part(0))
    }

    /// A line of a formula as a browser draws a border: at least a point thick,
    /// and on whole pixels of the screen, so that it is sharp.
    private static func bar(_ at: CGPoint, _ width: CGFloat, _ height: CGFloat, in context: CGContext) -> CGRect {
        let scale = max(abs(context.convertToDeviceSpace(CGSize(width: 0, height: 1)).height), 1)
        func snapped(_ length: CGFloat) -> CGFloat { (length * scale).rounded() / scale }
        return CGRect(x: at.x, y: snapped(at.y), width: max(width, 1), height: snapped(max(height, 1)))
    }

    private static func path(_ steps: [MathStep], _ place: (Float, Float) -> CGPoint) -> CGPath {
        let path = CGMutablePath()
        for step in steps {
            switch step {
            case .move(let x, let y): path.move(to: place(x, y))
            // One that starts nowhere would be an error.
            case _ where path.isEmpty: continue
            case .line(let x, let y): path.addLine(to: place(x, y))
            case .quad(let controlX, let controlY, let x, let y):
                path.addQuadCurve(to: place(x, y), control: place(controlX, controlY))
            case .cubic(let firstX, let firstY, let secondX, let secondY, let x, let y):
                path.addCurve(to: place(x, y), control1: place(firstX, firstY), control2: place(secondX, secondY))
            case .close: path.closeSubpath()
            }
        }
        return path
    }
}
