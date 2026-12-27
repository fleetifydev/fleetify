import CoreText
import SwiftUI

/// How SwiftUI draws the design's effects
/// (docs/native/adr/0009-design-and-motion-tokens.md): one of each, to look at
/// and to compare with apps/gpui/examples/effects.html in a browser, which draws
/// the same page.
///
/// Its argument is a folder with Geist at the weights the page uses, as
/// `Geist-400.ttf`, `Geist-500.ttf` and `Geist-600.ttf` with the family name
/// `Geist Static`; without it, text is in the system's font.
@main
struct EffectsApp: App {
    init() {
        // Xcode passes options of its own, which start with a dash.
        guard let folder = CommandLine.arguments.dropFirst().first(where: { !$0.hasPrefix("-") }) else { return }
        for weight in [400, 500, 600] {
            let file = URL(fileURLWithPath: folder).appendingPathComponent("Geist-\(weight).ttf")
            if !CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil) {
                print("no font at \(file.path)")
            }
        }
    }

    var body: some Scene {
        Window("Effects", id: "effects") {
            Effects()
        }
        .windowResizability(.contentSize)
    }
}

private let page = rgb(20, 20, 22)
private let ink = rgb(240, 240, 240)

private struct Effects: View {
    var body: some View {
        ZStack(alignment: .topLeading) {
            page
            letters
            boxes
            fades
            panels
        }
        .foregroundStyle(ink)
        .frame(width: 900, height: 560)
    }

    /// Letter-spacing and weights.
    @ViewBuilder private var letters: some View {
        Line("Fleetify keeps every agent in view").at(20, 20)
        Line("Fleetify keeps every agent in view", size: 18, weight: .semibold, spacing: -0.025).at(20, 44)
        Line("SESSIONS WAITING FOR YOU", size: 11, weight: .semibold, spacing: 0.08).at(20, 70)
        Line("Weight 500 looks like this", weight: .medium).at(380, 20)
        Line("Weight 600 looks like this", weight: .semibold).at(380, 44)
    }

    /// Shadows and gradients.
    @ViewBuilder private var boxes: some View {
        let box = RoundedRectangle(cornerRadius: 12)

        rgb(138, 138, 144).frame(width: 200, height: 120).at(0, 100)
        // CSS leaves a shadow out where the box itself is, which shows when the
        // box is see-through: SwiftUI's has to be cut out there.
        ZStack {
            box.shadow(color: .black.opacity(0.6), radius: 12, y: 8)
            box.blendMode(.destinationOut)
        }
        .foregroundStyle(.black)
        .compositingGroup()
        .overlay(box.fill(rgb(40, 40, 44, 0.5)))
        .frame(width: 160, height: 80)
        .at(20, 120)

        box
            .fill(
                rgb(38, 38, 42)
                    .shadow(.inner(color: .white.opacity(0.12), radius: 0, y: 1))
                    .shadow(.inner(color: .white.opacity(0.25), radius: 7))
            )
            .frame(width: 160, height: 80)
            .at(220, 120)

        EllipticalGradient(
            stops: [
                .init(color: rgb(79, 138, 255, 0.6), location: 0),
                .init(color: rgb(79, 138, 255, 0.2), location: 0.45),
                .init(color: rgb(79, 138, 255, 0), location: 1),
            ],
            startRadiusFraction: 0,
            endRadiusFraction: 0.5
        )
        .frame(width: 160, height: 80)
        .at(420, 120)

        // CSS starts a conic gradient at the top, SwiftUI on the right.
        Circle()
            .strokeBorder(
                AngularGradient(
                    stops: [.init(color: ink.opacity(0), location: 0.25), .init(color: ink, location: 1)],
                    center: .center,
                    angle: .degrees(-90)
                ),
                lineWidth: 6
            )
            .frame(width: 80, height: 80)
            .at(640, 120)
    }

    /// Masks and blur filters.
    @ViewBuilder private var fades: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("The first line of a chat")
            Line("the second line of it")
            Line("and a third that fades")
        }
        .mask(
            LinearGradient(
                stops: [.init(color: .black, location: 0.2), .init(color: .clear, location: 1)],
                startPoint: .top,
                endPoint: .bottom
            )
        )
        .at(20, 240)

        Line("Thinking about the plan")
            .foregroundStyle(rgb(106, 106, 112))
            .overlay(
                Line("Thinking about the plan")
                    .mask(
                        CSSLinearGradient(
                            degrees: 100,
                            stops: [
                                .init(color: .clear, location: 0.38),
                                .init(color: .black, location: 0.5),
                                .init(color: .clear, location: 0.62),
                            ]
                        )
                    )
            )
            .at(220, 240)

        Line("A label that comes into focus").blur(radius: 1.5).at(420, 240)
        Line("A label that comes into focus").blur(radius: 5).at(420, 270)
    }

    /// Backdrop blur, and the same rows without it.
    @ViewBuilder private var panels: some View {
        ZStack(alignment: .topLeading) {
            Messages()
            Frosted(
                behind: Messages(),
                at: CGRect(x: 0, y: 0, width: 400, height: 44),
                radius: 0,
                blur: 6,
                tint: rgb(20, 20, 22, 0.66)
            )
        }
        .at(20, 330)
        ZStack(alignment: .topLeading) {
            Messages()
            Frosted(
                behind: Messages(),
                at: CGRect(x: 20, y: 10, width: 200, height: 60),
                radius: 14,
                blur: 12,
                tint: rgb(30, 30, 34, 0.62)
            )
        }
        .at(460, 330)
        Messages().at(20, 440)
    }
}

/// A line of text in a box 20 high. `spacing` is CSS's letter-spacing, in em.
private struct Line: View {
    let text: String
    let size: CGFloat
    let weight: Font.Weight
    let spacing: CGFloat

    init(_ text: String, size: CGFloat = 13, weight: Font.Weight = .regular, spacing: CGFloat = 0) {
        self.text = text
        self.size = size
        self.weight = weight
        self.spacing = spacing
    }

    var body: some View {
        Text(text)
            .font(.custom("Geist Static", fixedSize: size).weight(weight))
            .tracking(spacing * size)
            .fixedSize()
            .frame(height: 20)
    }
}

/// What runs up under the panels.
private struct Messages: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("Messages run up under the header and show through it")
            Line("faintly, blurred, rather than vanishing at once").foregroundStyle(rgb(74, 222, 128))
            Line("so the eye can follow where the text goes")
            Line("and nothing is cut off").foregroundStyle(rgb(251, 146, 60))
        }
        .frame(width: 400, height: 88, alignment: .topLeading)
        .clipped()
    }
}

/// A panel with CSS's `backdrop-filter: blur(…) saturate(140%)` over `behind`.
/// SwiftUI's materials have a look of their own, so the panel draws what is
/// behind it a second time, out of focus.
private struct Frosted<Behind: View>: View {
    let behind: Behind
    /// Where it is on `behind`.
    let at: CGRect
    let radius: CGFloat
    let blur: CGFloat
    let tint: Color

    var body: some View {
        behind
            .blur(radius: blur)
            .saturation(1.4)
            .offset(x: -at.minX, y: -at.minY)
            .frame(width: at.width, height: at.height, alignment: .topLeading)
            .background(page)
            .overlay(tint)
            .clipShape(RoundedRectangle(cornerRadius: radius))
            .at(at.minX, at.minY)
    }
}

/// CSS's `linear-gradient(<degrees>deg, …)`: its line runs as far as it takes for
/// the corners to get the first and the last colour.
private struct CSSLinearGradient: View {
    let degrees: Double
    let stops: [Gradient.Stop]

    var body: some View {
        GeometryReader { box in
            let (width, height) = (box.size.width, box.size.height)
            let angle = degrees * .pi / 180
            let half = (abs(width * sin(angle)) + abs(height * cos(angle))) / 2
            let (x, y) = (sin(angle) * half / width, -cos(angle) * half / height)
            LinearGradient(
                stops: stops,
                startPoint: UnitPoint(x: 0.5 - x, y: 0.5 - y),
                endPoint: UnitPoint(x: 0.5 + x, y: 0.5 + y)
            )
        }
    }
}

private func rgb(_ red: Double, _ green: Double, _ blue: Double, _ opacity: Double = 1) -> Color {
    Color(.sRGB, red: red / 255, green: green / 255, blue: blue / 255, opacity: opacity)
}

extension View {
    /// At `x`, `y` from the top left corner of what it is in.
    fileprivate func at(_ x: CGFloat, _ y: CGFloat) -> some View {
        offset(x: x, y: y)
    }
}
