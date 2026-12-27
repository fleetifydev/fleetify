import SwiftUI

extension Font {
    /// Geist, which the app brings along (`ATSApplicationFontsPath`), at a size
    /// that stays what it is.
    static func geist(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom(geistName(weight), fixedSize: size)
    }

    static func geistName(_ weight: Font.Weight) -> String {
        switch weight {
        case .bold: "GeistStaticBold"
        case .semibold: "GeistStaticSemiBold"
        case .medium: "GeistStaticMedium"
        default: "GeistStaticRegular"
        }
    }

    /// The system's monospace, for paths and numbers.
    static func code(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .system(size: size, weight: weight, design: .monospaced)
    }
}

/// Text on one line. `spacing` is CSS's `letter-spacing`, in em. What is too
/// long for its place ends in "…".
struct Words: View {
    let text: String
    let size: CGFloat
    let weight: Font.Weight
    let spacing: CGFloat

    init(_ text: String, _ size: CGFloat, _ weight: Font.Weight = .regular, spacing: CGFloat = 0) {
        self.text = text
        self.size = size
        self.weight = weight
        self.spacing = spacing
    }

    var body: some View {
        Text(verbatim: text)
            .font(.geist(size, weight))
            .tracking(spacing * size)
            .lineLimit(1)
            .truncationMode(.tail)
    }
}

/// Text on as many lines as it takes, each `leading` times its size high.
struct Paragraph: View {
    let text: String
    let size: CGFloat
    let weight: Font.Weight
    let spacing: CGFloat
    let leading: CGFloat
    /// The colour of a line through it, if it has one.
    let struck: Color?

    /// The height of Geist's own lines.
    private static let natural: CGFloat = 1.3

    init(
        _ text: String,
        _ size: CGFloat,
        _ weight: Font.Weight = .regular,
        spacing: CGFloat = 0,
        leading: CGFloat = Typography.Body.leading,
        struck: Color? = nil
    ) {
        self.text = text
        self.size = size
        self.weight = weight
        self.spacing = spacing
        self.leading = leading
        self.struck = struck
    }

    var body: some View {
        // CSS has half of what a line is higher above it, and half below.
        let more = (leading - Self.natural) * size
        Text(verbatim: text)
            .font(.geist(size, weight))
            .tracking(spacing * size)
            .strikethrough(struck != nil, color: struck)
            .lineSpacing(more)
            .padding(.vertical, more / 2)
            .fixedSize(horizontal: false, vertical: true)
    }
}
