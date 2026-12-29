import FleetifyCore
import SwiftUI

// What the settings' pages are made of (`settings/general/_primitives.tsx`,
// `settings/settings-ui.css`).

/// Of something that went wrong, and of something that worked.
let settingsRed = rgb(0xf87171)
let settingsGreen = rgb(0x4ade80)

/// How much is seen of a setting that has no effect now.
private let dimmed = 0.55

// MARK: Groups

/// What a group of settings is called.
struct SettingHeading: View {
    let name: String

    @Environment(\.look) private var look

    init(_ name: String) { self.name = name }

    var body: some View {
        Line(name.uppercased(), 10.5, .semibold, spacing: 0.1)
            .foregroundStyle(look.dim)
            .padding(.leading, 1)
            .padding(.bottom, 10)
            .accessibilityAddTraits(.isHeader)
    }
}

/// What a group's rows are in.
struct SettingCard<Content: View>: View {
    /// The room under it.
    var below: CGFloat = 22
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
            .onCard(radius: 10, look.theme.color.surface.card, line: look.line)
            .padding(.bottom, below)
    }
}

/// A card whose settings aren't read yet.
struct LoadingCard: View {
    @Environment(\.look) private var look

    var body: some View {
        SettingCard {
            Line("Loading…", 13).foregroundStyle(look.low).padding(16)
        }
    }
}

/// What is said of a group before its card.
struct SettingIntro: View {
    enum Part {
        case plain(String), strong(String), code(String)
    }

    let parts: [Part]

    @Environment(\.look) private var look

    init(_ parts: Part...) { self.parts = parts }

    var body: some View {
        let runs = parts.map { part in
            switch part {
            case .plain(let text): TextRun(text: text, look: TextLook(color: look.low))
            case .strong(let text): TextRun(text: text, look: TextLook(color: look.med, weight: .semibold))
            case .code(let text): TextRun(text: text, look: TextLook(color: look.low, isCode: true))
            }
        }
        RichText(content: RichContent(runs: runs, size: 12.5, leading: 1.6))
            .padding(.top, -6)
            .padding(.bottom, 16)
    }
}

// MARK: Rows

/// A setting: what it is called, what it does, and what sets it.
struct SettingRow<Control: View>: View {
    let title: String
    let about: String
    /// Why it couldn't be saved.
    var error: String?
    var isLast = false
    /// It has an effect now. Its control has to show that it has none itself.
    var isInUse = true
    @ViewBuilder let control: Control

    @Environment(\.look) private var look

    init(
        _ title: String,
        _ about: String,
        error: String? = nil,
        isLast: Bool = false,
        isInUse: Bool = true,
        @ViewBuilder control: () -> Control
    ) {
        self.title = title
        self.about = about
        self.error = error
        self.isLast = isLast
        self.isInUse = isInUse
        self.control = control()
    }

    var body: some View {
        HStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 0) {
                Paragraph(title, 13, .medium, leading: 1.3).foregroundStyle(look.high)
                Paragraph(about, 12).foregroundStyle(look.low).padding(.top, 3)
                if let error {
                    Paragraph(error, 12).foregroundStyle(look.theme.color.error.text).padding(.top, 4)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .opacity(isInUse ? 1 : dimmed)
            control.layoutPriority(1)
        }
        .settingRow(isLast: isLast, opacity: isInUse ? 1 : dimmed)
    }
}

/// A setting that is on or off.
struct SwitchRow: View {
    let title: String
    let about: String
    let isOn: Bool
    var error: String?
    var isLast = false
    var isInUse = true
    let turn: @MainActor () -> Void

    init(
        _ title: String,
        _ about: String,
        isOn: Bool,
        error: String? = nil,
        isLast: Bool = false,
        isInUse: Bool = true,
        turn: @escaping @MainActor () -> Void
    ) {
        self.title = title
        self.about = about
        self.isOn = isOn
        self.error = error
        self.isLast = isLast
        self.isInUse = isInUse
        self.turn = turn
    }

    var body: some View {
        SettingRow(title, about, error: error, isLast: isLast, isInUse: isInUse) {
            SettingSwitch(name: title, isOn: isOn, turn: turn)
                .disabled(!isInUse)
                .padding(.bottom, underValue)
        }
    }
}

/// A row that says that something couldn't be read, and reads it again.
struct FailedRow: View {
    let why: String
    let again: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 16) {
            Paragraph(why, 12)
                .foregroundStyle(look.theme.color.error.text)
                .frame(maxWidth: .infinity, alignment: .leading)
            SettingButton("Retry", .outline(look), radius: 8, action: again) { Line("Retry", 12, .medium) }
        }
    }
}

extension View {
    /// The room around what a row holds, and the line under it.
    func settingRow(isLast: Bool, opacity: Double = 1) -> some View {
        padding(.vertical, 13)
            .padding(.horizontal, 14)
            .modifier(Ruled(isLast: isLast, opacity: opacity))
    }
}

private struct Ruled: ViewModifier {
    let isLast: Bool
    let opacity: Double

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(.bottom, isLast ? 0 : 1)
            .overlay(alignment: .bottom) {
                if !isLast { Rectangle().fill(look.line.opacity(opacity)).frame(height: 1) }
            }
    }
}

/// What is under a switch and a value: they stand on a line of text, which
/// leaves room for letters like a `g`.
private let underValue: CGFloat = 4.5

/// A value that can't be changed here, at a row's end.
struct SettingValue: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Line(text, 12.5)
            .foregroundStyle(look.low)
            .modifier(AsWideAs(most: 260))
            .padding(.bottom, underValue)
    }
}

// MARK: Switch

struct SettingSwitch: View {
    let name: String
    let isOn: Bool
    /// It has a white knob and its edge whether it is on or off.
    var isBright = false
    let turn: @MainActor () -> Void

    private static let radius: CGFloat = 10.5

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Press(name, radius: Self.radius, ring: .accent, action: turn) { _ in
            ZStack(alignment: .topLeading) {
                box(Self.radius).fill(isOn ? rgb(0x40b478) : isBright ? look.srf : look.srf2)
                box(Self.radius).strokeBorder(isOn && !isBright ? .clear : look.line, lineWidth: 1)
                Circle()
                    .fill(isOn || isBright ? .white : look.ghost)
                    .frame(width: 15, height: 15)
                    .shadows(isOn || isBright ? [shadow] : [], radius: 7.5)
                    .offset(x: isOn ? 18 : 3, y: 3)
            }
            .frame(width: 36, height: 21)
            .moves(Motion.Easing.standard.animation(0.18), with: isOn)
        }
        .opacity(isEnabled ? 1 : dimmed)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
    }

    private var shadow: TokenShadow { TokenShadow(.black.opacity(isBright ? 0.25 : 0.2), y: 1, blur: 2) }
}

// MARK: Buttons

/// A button's colours at rest and under the pointer.
struct Tones {
    struct Tone: Equatable {
        var text: Color
        var fill: Color
        var edge: Color
    }

    var rest: Tone
    var hovered: Tone

    init(_ rest: Tone, hovered: Tone? = nil) {
        self.rest = rest
        self.hovered = hovered ?? rest
    }

    /// An outline that fills.
    static func ghost(_ look: Look) -> Tones {
        Tones(
            Tone(text: look.high, fill: look.srf2.opacity(0), edge: look.line),
            hovered: Tone(text: look.high, fill: look.srf2, edge: look.theme.color.border.strong)
        )
    }

    /// A quieter one, on a surface of its own (`.s-btn-outline`).
    static func outline(_ look: Look) -> Tones {
        Tones(
            Tone(text: look.med, fill: look.srf, edge: look.line),
            hovered: Tone(text: look.high, fill: look.srf2, edge: look.theme.color.border.strong)
        )
    }

    /// An outline that stays as it is.
    static func still(_ look: Look) -> Tones {
        Tones(Tone(text: look.med, fill: .clear, edge: look.line))
    }

    /// An outline that stays as it is, around what is to be read as well as the rest.
    static func plain(_ look: Look) -> Tones {
        Tones(Tone(text: look.high, fill: .clear, edge: look.line))
    }

    /// For what can't be taken back.
    static let danger = Tones(
        Tone(text: settingsRed, fill: rgb(0xf87171, 0.1), edge: rgb(0xf87171, 0.3)),
        hovered: Tone(text: settingsRed, fill: rgb(0xf87171, 0.18), edge: rgb(0xf87171, 0.45))
    )

    /// Solid, for what a group is there for.
    static func primary(_ look: Look) -> Tones {
        Tones(Tone(text: look.theme.color.surface.card, fill: look.high, edge: .clear))
    }

    /// On a surface of its own, for what is done with a thing in a list.
    static func quiet(_ look: Look) -> Tones {
        Tones(Tone(text: look.high, fill: look.srf2, edge: look.line))
    }
}

/// A button with a line around it. `beside` and `above` are the room around
/// what it holds.
struct SettingButton<Content: View>: View {
    let name: String
    let tones: Tones
    let radius: CGFloat
    let beside: CGFloat
    let above: CGFloat
    let gap: CGFloat
    let hint: String?
    /// It takes all the width there is.
    let isWide: Bool
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look
    @Environment(\.isInLevelRow) private var isInLevelRow

    init(
        _ name: String,
        _ tones: Tones,
        radius: CGFloat = 7,
        beside: CGFloat = 12,
        above: CGFloat = 6,
        gap: CGFloat = 5,
        hint: String? = nil,
        isWide: Bool = false,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.name = name
        self.tones = tones
        self.radius = radius
        self.beside = beside
        self.above = above
        self.gap = gap
        self.hint = hint
        self.isWide = isWide
        self.action = action
        self.content = content()
    }

    var body: some View {
        Press(name, radius: radius, ring: .accent, hint: hint, action: action) { isHovered in
            let tone = isHovered ? tones.hovered : tones.rest
            HStack(spacing: gap) { content }
                .foregroundStyle(tone.text)
                .padding(.vertical, above)
                .padding(.horizontal, beside)
                .frame(maxWidth: isWide ? .infinity : nil, maxHeight: isInLevelRow ? .infinity : nil)
                .onCard(radius: radius, tone.fill, line: tone.edge)
                .moves(Motion.Easing.ease.animation(0.12), with: tone)
        }
        .fixedSize(horizontal: !isWide, vertical: !isInLevelRow)
    }
}

private struct LevelRow: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// This is in a row whose buttons are as high as the row.
    fileprivate var isInLevelRow: Bool {
        get { self[LevelRow.self] }
        set { self[LevelRow.self] = newValue }
    }
}

extension View {
    /// Has the buttons of this row be as high as what is highest in it.
    func levelRow() -> some View {
        environment(\.isInLevelRow, true).fixedSize(horizontal: false, vertical: true)
    }
}

/// The small one, in a list.
struct SmallSettingButton: View {
    let name: String
    let shown: String
    let tones: Tones
    let action: @MainActor () -> Void

    init(_ name: String, shown: String? = nil, _ tones: Tones, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.shown = shown ?? name
        self.tones = tones
        self.action = action
    }

    var body: some View {
        SettingButton(name, tones, radius: 6, beside: 9, above: 4, action: action) { Line(shown, 11.5) }
    }
}
