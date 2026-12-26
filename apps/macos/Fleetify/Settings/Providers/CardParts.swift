import FleetifyCore
import SwiftUI

// What the cards of the providers are made of (`settings/shared/`).

let providerGreen = rgb(0x40b478)
let providerAmber = rgb(0xeab308)
/// `--c-link`, which no theme sets.
let linkBlue = rgb(0x4f8aff)

/// How much is seen of what is off.
private let dimmed = 0.55

// MARK: Words

/// The words over a part of a card.
struct PartTitle: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View { Line(text, 12, .medium).foregroundStyle(look.high) }
}

/// Something that went wrong.
struct WentWrong: View {
    let why: String
    let size: CGFloat

    init(_ why: String, _ size: CGFloat = 11) {
        self.why = why
        self.size = size
    }

    var body: some View { Paragraph(why, size).foregroundStyle(settingsRed) }
}

/// What is said under the cards.
struct Footnote: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Paragraph(text, 11.5).foregroundStyle(look.dim).padding(.top, 6).padding(.leading, 2)
    }
}

/// Text with commands and the like in it.
struct MixedText: View {
    enum Part {
        case plain(String), strong(String), code(String)
        /// Code that stands out.
        case typed(String)
        case link(String, to: String)
    }

    let size: CGFloat
    let color: Color
    var leading: CGFloat = Typography.Body.leading
    /// The size of code, of the text's.
    var scale: CGFloat = 1
    let parts: [Part]

    @Environment(\.look) private var look

    var body: some View {
        let runs = parts.map { part in
            switch part {
            case .plain(let text): TextRun(text: text, look: TextLook(color: color))
            case .strong(let text): TextRun(text: text, look: TextLook(color: color, weight: .bold))
            case .code(let text): TextRun(text: text, look: TextLook(color: color, isCode: true, scale: scale))
            case .typed(let text): TextRun(text: text, look: TextLook(color: look.med, isCode: true))
            case .link(let text, let address):
                TextRun(text: text, look: TextLook(color: look.low, link: .external(address)))
            }
        }
        RichText(content: RichContent(runs: runs, size: size, leading: leading))
            .environment(\.followLink) { target in
                if case .external(let address) = target { openPage(address) }
            }
    }
}

/// A small green word beside a name (`.s-tag`).
struct NameTag: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Words(text.uppercased(), 9, .bold, spacing: 0.06)
            .foregroundStyle(providerGreen)
            .padding(.horizontal, 6)
            .frame(height: 17)
            .background(box(5).fill(providerGreen.opacity(0.14)))
            .fixedSize()
    }
}

// MARK: How something stands

/// How an agent or a provider stands (`ConnectionStatusPill`).
struct StandingPill: View {
    let standing: ProviderStanding

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            if standing.isBusy {
                Loader(size: 12, stroke: 2, color: look.med)
            } else if standing.tone == .pending {
                WavingDot(color: color)
            } else {
                Circle().fill(color).frame(width: 7, height: 7)
            }
            Line(standing.text, 12, .medium).foregroundStyle(look.med)
        }
        .fixedSize()
        .accessibilityElement(children: .combine)
    }

    private var color: Color { toneColor(standing.tone, look) }
}

/// The colour that stands for how something is.
func toneColor(_ tone: ProviderTone, _ look: Look) -> Color {
    switch tone {
    case .good: providerGreen
    case .idle: look.ghost
    case .bad: settingsRed
    case .pending: providerAmber
    }
}

/// The dot while something goes on: `thinking-wave 1.4s ease-in-out infinite`.
struct WavingDot: View {
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if reduceMotion {
            Circle().fill(color).frame(width: 7, height: 7)
        } else {
            TimelineView(.periodic(from: .now, by: 1 / 30)) { time in
                let up = Self.height(at: time.date.timeIntervalSinceReferenceDate / 1.4)
                Circle()
                    .fill(color)
                    .frame(width: 7, height: 7)
                    .opacity(0.22 + 0.78 * up)
                    .offset(y: -4 * up)
            }
            .frame(width: 7, height: 7)
        }
    }

    /// How far up it is, `turns` turns after it started.
    private static func height(at turns: Double) -> Double {
        let time = turns - turns.rounded(.down)
        if time < 0.3 { return eased(time / 0.3) }
        return time < 0.6 ? 1 - eased((time - 0.3) / 0.3) : 0
    }
}

/// CSS's `ease-in-out`, nearly: how far something is at `time`.
func eased(_ time: Double) -> Double { (1 - cos(min(max(time, 0), 1) * .pi)) / 2 }

/// "▸", which turns down once what it stands for is open.
private struct Triangle: Shape {
    func path(in _: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: 0.4, y: 3.3))
            path.addLine(to: CGPoint(x: 0.4, y: 9.3))
            path.addLine(to: CGPoint(x: 5.7, y: 6.3))
            path.closeSubpath()
        }
    }
}

// MARK: Cards

/// A card: the part that always shows, and what it opens to.
struct ProviderCardFrame<Header: View, Content: View>: View {
    let isOpen: Bool
    /// The room between the parts of what it opens to, and what is over them.
    var gap: CGFloat = 0
    var above: CGFloat = 0
    @ViewBuilder let header: Header
    @ViewBuilder let content: () -> Content

    @Environment(\.look) private var look

    var body: some View {
        SettingCard(below: 10) {
            header
            if isOpen {
                VStack(alignment: .leading, spacing: gap) { content() }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(EdgeInsets(top: above, leading: 14, bottom: 14, trailing: 14))
                    .partLine()
            }
        }
    }
}

extension View {
    /// The line over a part of a card, which takes a point of room.
    func partLine() -> some View { modifier(PartLine()) }
}

private struct PartLine: ViewModifier {
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 1)
            .overlay(alignment: .top) { Rectangle().fill(look.line).frame(height: 1) }
    }
}

/// The switch at a header's end.
struct HeaderSwitch {
    let isOn: Bool
    /// Whether the whole header is dimmed while it is off.
    var dims = true
    /// What is said of it when it is on, and when it is off.
    var on = "Enabled — uncheck to hide from picker"
    var off = "Disabled — toggle on to enable in Fleet"
    let turn: @MainActor (Bool) -> Void
}

/// The part of a card that always shows, and opens it.
struct CardHeader<Action: View>: View {
    let tool: String
    let name: String
    let about: String
    var isDefault = false
    let standing: ProviderStanding
    let isOpen: Bool
    /// How far the arrow is from what is before it, beyond the usual.
    var beforeArrow: CGFloat = 6
    var toggle: HeaderSwitch?
    let turn: @MainActor () -> Void
    /// Between how it stands and the arrow.
    @ViewBuilder let action: Action

    @Environment(\.look) private var look

    var body: some View {
        let seen = toggle.map { $0.dims && !$0.isOn } == true ? dimmed : 1
        HStack(spacing: 12) {
            HStack(spacing: 12) {
                Press(name, radius: 4, ring: .accent, action: turn) { _ in
                    HStack(spacing: 12) {
                        Logo(tool: tool, size: 20)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Line(name, 13, .medium).foregroundStyle(look.high)
                                if isDefault { NameTag("Default") }
                            }
                            Line(about, 11.5).foregroundStyle(look.low)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .foregroundStyle(look.high)
                }
                .accessibilityValue(isOpen ? "Open" : "Closed")
                StandingPill(standing: standing)
                action
                Triangle()
                    .fill(look.dim)
                    .frame(width: 6, height: 12)
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
                    .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
                    .padding(.leading, beforeArrow)
                    .accessibilityHidden(true)
            }
            // One button can't be in another: what is beside its words opens the
            // card as they do.
            .contentShape(Rectangle())
            .onTapGesture(perform: turn)
            .pointer(.hand)
            .opacity(seen)
            if let toggle {
                SettingSwitch(name: name, isOn: toggle.isOn) { toggle.turn(!toggle.isOn) }
                    .help(toggle.isOn ? toggle.on : toggle.off)
                    .opacity(seen)
                    // It stands on a line of text there, which lifts it.
                    .padding(.bottom, 4)
            }
        }
        .moves(Motion.Easing.ease.animation(0.15), with: seen)
        .padding(.vertical, 12)
        .padding(.horizontal, 14)
    }
}

extension CardHeader where Action == EmptyView {
    init(
        tool: String,
        name: String,
        about: String,
        isDefault: Bool = false,
        standing: ProviderStanding,
        isOpen: Bool,
        beforeArrow: CGFloat = 6,
        toggle: HeaderSwitch? = nil,
        turn: @escaping @MainActor () -> Void
    ) {
        self.init(
            tool: tool,
            name: name,
            about: about,
            isDefault: isDefault,
            standing: standing,
            isOpen: isOpen,
            beforeArrow: beforeArrow,
            toggle: toggle,
            turn: turn
        ) { EmptyView() }
    }
}

/// Whether new chats open with what the card is of, and a button that makes them.
struct DefaultRow: View {
    let isDefault: Bool
    /// It is of an agent, not of a provider.
    let isAgent: Bool
    let make: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let what = isAgent ? "agent" : "provider"
        let says = isDefault
            ? "This \(what) is your Fleet default — new chats open with it."
            : "Use this \(what) as Fleet's default for new chats."
        HStack(spacing: 10) {
            Paragraph(says, isAgent ? 11.5 : 12)
                .foregroundStyle(look.low)
                .frame(maxWidth: .infinity, alignment: .leading)
            if isDefault {
                Line("✓ Default", 12, .medium)
                    .foregroundStyle(look.med)
                    .padding(.vertical, 6)
                    .padding(.horizontal, 12)
                    .onCard(radius: 8, look.srf, line: look.line)
                    .fixedSize()
                    .opacity(0.7)
            } else {
                CardButton.ghost("Make default", look, action: make)
            }
        }
    }
}

// MARK: Buttons

/// The buttons of the cards.
@MainActor
enum CardButton {
    /// On a surface of its own.
    static func ghost(
        _ name: String,
        _ look: Look,
        icon: Glyph? = nil,
        isBusy: Bool = false,
        hint: String? = nil,
        action: @escaping @MainActor () -> Void
    ) -> some View {
        let tones = Tones(Tones.Tone(text: look.med, fill: look.srf, edge: look.line))
        return SettingButton(name, tones, radius: 8, gap: 6, hint: hint, action: action) {
            if isBusy { Loader(size: 12, stroke: 2, color: look.med).frame(height: 18) } else {
                if let icon { Icon(icon, 11) }
                Line(name, 12, .medium)
            }
        }
    }

    /// With nothing behind its words.
    static func outlined(
        _ name: String,
        _ look: Look,
        icon: Glyph? = nil,
        action: @escaping @MainActor () -> Void
    ) -> some View {
        let tones = Tones(Tones.Tone(text: look.high, fill: .clear, edge: look.line))
        return SettingButton(name, tones, gap: 6, action: action) {
            if let icon { Icon(icon, 12) }
            Line(name, 12, .medium)
        }
    }

    /// "✕ Disconnect"
    static func disconnect(action: @escaping @MainActor () -> Void) -> some View {
        SettingButton("Disconnect", Tones(Tones.danger.rest), gap: 6, action: action) {
            Icon(.x, 11)
            Line("Disconnect", 12, .medium)
        }
    }

    /// A small outline (`ghostBtn` of the sign-in panels).
    static func slim(
        _ name: String,
        _ look: Look,
        icon: Glyph? = nil,
        isBusy: Bool = false,
        gap: CGFloat = 5,
        action: @escaping @MainActor () -> Void
    ) -> some View {
        SettingButton(name, .still(look), radius: 6, beside: 10, above: 4, gap: gap, action: action) {
            if isBusy { Loader(size: 11, stroke: 2, color: look.med) } else if let icon { Icon(icon, 11) }
            Line(name, 12, .medium)
        }
    }
}

/// A solid button, for what a part of a card is there for.
struct PrimaryCardButton: View {
    /// The room around its words, and its corners.
    struct Shape {
        var above: CGFloat = 6
        var beside: CGFloat = 14
        var radius: CGFloat = 8
        /// How much of it is seen while it can't be pressed.
        var faded = 0.5
        var gap: CGFloat = 6
        var weight = Font.Weight.semibold
        var isWide = false
    }

    let name: String
    var shape = Shape()
    var icon: Glyph?
    var iconSize: CGFloat = 12
    var isBusy = false
    /// What it says while it is busy: nothing in place of its words, where that
    /// is empty.
    var busy: String?
    var hint: String?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        // Its words stay as they are: as in a browser, it fades as a whole.
        let card = look.theme.color.surface.card
        let seen = isEnabled ? 1 : shape.faded
        SettingButton(
            name,
            Tones(Tones.Tone(text: card, fill: look.high.opacity(seen), edge: .clear)),
            radius: shape.radius,
            beside: shape.beside - 1,
            above: shape.above - 1,
            gap: shape.gap,
            hint: hint,
            isWide: shape.isWide,
            action: action
        ) {
            if isBusy { Loader(size: iconSize, stroke: 2, color: card).frame(height: 18) } else if let icon {
                Icon(icon, iconSize)
            }
            let says = isBusy ? busy ?? name : name
            if !says.isEmpty { Line(says, 12, shape.weight) }
        }
    }
}

/// Words to press, with nothing around them.
struct PlainPress: View {
    let name: String
    let size: CGFloat
    var icon: Glyph?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(_ name: String, _ size: CGFloat = 12, icon: Glyph? = nil, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.size = size
        self.icon = icon
        self.action = action
    }

    var body: some View {
        Press(name, radius: 2, ring: .accent, action: action) { _ in
            HStack(spacing: 5) {
                if let icon { Icon(icon, 11) }
                Line(name, size)
            }
            .foregroundStyle(look.dim)
        }
        .fixedSize()
    }
}

/// A page on the web, in words to press.
struct PageLink: View {
    let text: String
    let size: CGFloat
    let address: String
    let mark: CGFloat
    let color: Color

    init(_ text: String, _ size: CGFloat, to address: String, mark: CGFloat = 10, color: Color = linkBlue) {
        self.text = text
        self.size = size
        self.address = address
        self.mark = mark
        self.color = color
    }

    var body: some View {
        Press(text, radius: 2, ring: .accent) {
            openPage(address)
        } content: { _ in
            HStack(spacing: 4) {
                Line(text, size)
                Icon(.externalLink, mark)
            }
            .foregroundStyle(color)
        }
        .fixedSize()
        .accessibilityAddTraits(.isLink)
    }
}

// MARK: What is copied

/// Copies a text, and tells `content` for a moment that it did.
struct Copies<Content: View>: View {
    let text: String
    /// How long it says so.
    var stays = 1.5
    @ViewBuilder let content: (Bool, @escaping @MainActor () -> Void) -> Content

    @State private var copied = 0
    @State private var isCopied = false

    var body: some View {
        content(isCopied) {
            copyToPasteboard(text)
            isCopied = true
            copied += 1
        }
        .task(id: copied) {
            guard isCopied, await rest(stays) else { return }
            isCopied = false
        }
    }
}

/// A command with a button that copies it (`.s-cmd`).
struct CommandBox: View {
    /// What the button is called.
    let name: String
    let command: String
    var icon = Glyph.copy

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            Line(command, 12, .medium, isCode: true)
                .foregroundStyle(look.med)
                .frame(maxWidth: .infinity, alignment: .leading)
            Copies(text: command, stays: 1.4) { isCopied, copy in
                let tones = Tones(
                    Tones.Tone(text: look.dim, fill: look.srf2.opacity(0), edge: .clear),
                    hovered: Tones.Tone(text: look.high, fill: look.srf2, edge: .clear)
                )
                SettingButton(name, tones, beside: 8, above: 3, action: copy) {
                    Icon(isCopied ? .check : icon, 12)
                    Line(isCopied ? "Copied" : "Copy", 11.5, .medium)
                }
            }
        }
        .padding(.vertical, 9)
        .padding(.horizontal, 12)
        .onCard(radius: 9, look.srf, line: look.line)
    }
}

/// "Copy", or for a moment "Copied".
struct CopyWords: View {
    let text: String

    var body: some View {
        Copies(text: text) { isCopied, copy in
            PlainPress(isCopied ? "Copied" : "Copy", icon: isCopied ? .check : .copy, action: copy)
        }
    }
}

/// A code or a command in a box of its own.
struct CodeChip: View {
    let text: String
    let size: CGFloat
    var weight = Font.Weight.regular
    var spacing: CGFloat = 0
    let above: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        Line(text, size, weight, spacing: spacing, isCode: true)
            .foregroundStyle(look.high)
            .padding(.vertical, above)
            .padding(.horizontal, 8)
            .onCard(radius: 6, look.srf2, line: look.line)
    }
}

// MARK: What can be ticked

/// Models that can be ticked, in two columns.
struct TickGrid<Model, Mark: View>: View {
    let models: [Model]
    let name: (Model) -> String
    var isCode = false
    let isOn: (Model) -> Bool
    let turn: @MainActor (Model) -> Void
    /// What is after its name.
    @ViewBuilder let mark: (Model) -> Mark

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 6) {
            ForEach(Array(stride(from: 0, to: models.count, by: 2)), id: \.self) { nth in
                HStack(spacing: 6) {
                    row(models[nth])
                    if nth + 1 < models.count { row(models[nth + 1]) } else { Color.clear.frame(height: 0) }
                }
            }
        }
    }

    private func row(_ model: Model) -> some View {
        let isOn = isOn(model)
        return Press(name(model), radius: 6, ring: .accent) {
            turn(model)
        } content: { _ in
            HStack(spacing: 8) {
                TickBox(isOn: isOn)
                Line(name(model), 12, isCode: isCode)
                    .foregroundStyle(look.high)
                    .frame(maxWidth: .infinity, alignment: .leading)
                mark(model)
            }
            .padding(.vertical, 6)
            .padding(.horizontal, 8)
            .background(box(6).fill(isOn ? look.srf : .clear))
        }
        .frame(maxWidth: .infinity)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
    }
}

/// A browser's own check box, which today's lists have.
struct TickBox: View {
    let isOn: Bool

    var body: some View {
        ZStack {
            if isOn {
                box(2.5).fill(rgb(0x0075ff))
                Path { path in
                    path.move(to: CGPoint(x: 2.7, y: 6.6))
                    path.addLine(to: CGPoint(x: 5.3, y: 9.2))
                    path.addLine(to: CGPoint(x: 10.3, y: 3.9))
                }
                .stroke(.white, style: StrokeStyle(lineWidth: 1.9))
            } else {
                box(2.5).fill(.white)
                box(2.5).strokeBorder(rgb(0x767676), lineWidth: 1)
            }
        }
        .frame(width: 13, height: 13)
    }
}
