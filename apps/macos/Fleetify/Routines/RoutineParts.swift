import FleetifyCore
import SwiftUI

// What the pages of the routines are made of.

/// Of a run that went well, one that goes on, and one that waits for the user.
private let wentWell = rgb(0x86efac)
private let goesOn = rgb(0x93c5fd)
private let needsUser = rgb(0xeab308)
let routineUneasy = rgb(0xfdba74)

extension RoutineTint {
    fileprivate func ground(_ look: Look) -> Color {
        switch self {
        case .neutral: look.srf2
        case .blue: rgb(0x3b82f6, 0.12)
        case .purple: rgb(0xa855f7, 0.12)
        case .orange: rgb(0xfb923c, 0.12)
        case .yellow: rgb(0xeab308, 0.14)
        }
    }

    fileprivate func text(_ look: Look) -> Color {
        switch self {
        case .neutral: look.low
        case .blue: goesOn
        case .purple: rgb(0xc4b5fd)
        case .orange: routineUneasy
        case .yellow: needsUser
        }
    }
}

/// A small sign.
struct RoutineSign<Mark: View>: View {
    let says: String
    let tint: RoutineTint
    @ViewBuilder let mark: Mark

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 4) {
            mark
            Line(says, 10, .medium)
        }
        .foregroundStyle(tint.text(look))
        .padding(.vertical, 1)
        .padding(.horizontal, 6)
        .background(box(4).fill(tint.ground(look)))
    }
}

/// One on a routine.
struct RoutineChipView: View {
    let chip: RoutineChip

    @Environment(\.look) private var look

    var body: some View {
        RoutineSign(says: chip.says, tint: chip.tint) {
            if chip.isLive { Loader(size: 9, stroke: 2, color: chip.tint.text(look)) }
        }
    }
}

/// Those under a routine's name.
struct RoutineChips: View {
    let all: [RoutineChip]

    var body: some View {
        Wrapped(gap: 4) {
            ForEach(Array(all.enumerated()), id: \.offset) { _, chip in RoutineChipView(chip: chip) }
        }
    }
}

/// How a run stands. A long reason ends in "…".
struct RoutineStands: View {
    let run: RoutineRunRow

    var body: some View {
        RoutineSign(says: run.says, tint: tint) { Circle().fill(dot).frame(width: 5, height: 5) }
    }

    private var tint: RoutineTint {
        switch run.standing {
        case .running: .blue
        case .needsUser: .yellow
        case .ok: .neutral
        case .error: .orange
        }
    }

    private var dot: Color {
        switch run.standing {
        case .running: goesOn
        case .needsUser: needsUser
        case .ok: wentWell
        case .error: settingsRed
        }
    }
}

/// The agent and the model that a routine runs on.
struct RoutineRunsOn: View {
    let agent: String
    let model: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            Logo(tool: agent, size: 11)
            Line(model, 11, .medium)
        }
        .foregroundStyle(look.high)
        .padding(EdgeInsets(top: 1, leading: 4, bottom: 1, trailing: 7))
        .background(box(4).fill(look.srf2))
        .fixedSize()
    }
}

struct RoutineCapitals: View {
    let text: String
    let size: CGFloat

    @Environment(\.look) private var look

    init(_ text: String, _ size: CGFloat) {
        self.text = text
        self.size = size
    }

    var body: some View {
        Line(text.uppercased(), size, .semibold, spacing: 0.08).foregroundStyle(look.ghost)
    }
}

/// What a figure is called, and the figure.
struct RoutineStat<Value: View>: View {
    let name: String
    @ViewBuilder let value: Value

    init(_ name: String, @ViewBuilder value: () -> Value) {
        self.name = name
        self.value = value()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            RoutineCapitals(name, 9.5)
            value
        }
        .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// A figure with what else there is to say of it.
struct RoutineFigure: View {
    let number: String
    let size: CGFloat
    let color: Color
    let more: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            Line(number, size, .semibold).monospacedDigit().foregroundStyle(color).fixedSize()
            Line(more, 10).foregroundStyle(look.ghost)
        }
        .frame(height: size * Typography.Body.leading)
    }
}

/// How well the latest runs went.
func routineSuccess(_ share: UInt32?, _ look: Look) -> Color {
    switch share {
    case nil: look.dim
    case .some(80...): wentWell
    case .some(50...): routineUneasy
    case .some: settingsRed
    }
}

/// When a routine runs next.
struct RoutineNext: View {
    let next: String
    let size: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        Line(next, size, .medium, isCode: true).foregroundStyle(look.high).frame(height: 19.5)
    }
}

/// When a routine runs.
struct RoutineSchedule: View {
    let schedule: String
    let isEvent: Bool

    @Environment(\.look) private var look

    var body: some View {
        let tint: RoutineTint = isEvent ? .purple : .blue
        HStack(spacing: 6) {
            Line(isEvent ? "EVENT" : "SCHEDULE", 9, .semibold, spacing: 0.06, isCode: true)
                .foregroundStyle(tint.text(look))
                .padding(.vertical, 1)
                .padding(.horizontal, 6)
                .background(box(3).fill(tint.ground(look)))
                .fixedSize()
            Paragraph(schedule, 11.5, .medium)
                .foregroundStyle(look.high)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// A filled square.
struct RoutineStopMark: View {
    let size: CGFloat

    var body: some View {
        box(size / 12).frame(width: size * 0.75, height: size * 0.75).frame(width: size, height: size)
    }
}

/// A small button of a card or a run.
struct RoutineMark<Mark: View>: View {
    let title: String
    var color: Color?
    let action: @MainActor () -> Void
    @ViewBuilder let mark: Mark

    @Environment(\.look) private var look

    var body: some View {
        Press(title, radius: 5, ring: .own, hint: title, action: action) { isHovered in
            mark
                .foregroundStyle(color ?? (isHovered ? look.high : look.dim))
                .frame(width: 22, height: 22)
                .background(box(5).fill(look.srf2.opacity(isHovered ? 1 : 0)))
                .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
        }
    }
}

/// A button of a page, with words.
struct RoutinePill<Content: View>: View {
    enum Kind { case filled, outlined, red, lit }

    let name: String
    let kind: Kind
    var hint: String?
    var gap: CGFloat = 5
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        PluginButton(name: name, skin: skin, above: 3.375, beside: 10, gap: gap, hint: hint, action: action) {
            content
        }
    }

    private var skin: PluginSkin {
        let line = look.cardLine
        let red = settingsRed.opacity(0.25)
        switch kind {
        case .filled:
            return PluginSkin(
                tones: Tones(Tones.Tone(text: look.high, fill: look.srf2, edge: line)), radius: 7, hasEdge: true
            )
        case .outlined: return .outline(look.med, line, radius: 7)
        case .red: return .outline(settingsRed, red, radius: 7)
        case .lit:
            let rest = Tones.Tone(text: settingsRed, fill: settingsRed.opacity(0), edge: red)
            let hovered = Tones.Tone(text: settingsRed, fill: settingsRed.opacity(0.08), edge: red)
            return PluginSkin(tones: Tones(rest, hovered: hovered), radius: 7, hasEdge: true, fades: 0.08)
        }
    }
}

/// One of a few values.
struct RoutineChoice {
    let name: String
    let isOn: Bool
    /// How many there are of it.
    var count: Int?
    let pick: @MainActor () -> Void
}

/// Those beside each other, to pick one of.
struct RoutineChoices: View {
    let all: [RoutineChoice]
    let above: CGFloat
    let beside: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 1) {
            ForEach(all, id: \.name) { choice in
                let isOn = choice.isOn
                Press(choice.name, radius: 5, ring: .own, action: choice.pick) { isHovered in
                    HStack(spacing: 6) {
                        Line(choice.name, 11.5, isOn ? .medium : .regular)
                        if let count = choice.count {
                            Line(String(count), 10, isCode: true, leading: 1)
                                .foregroundStyle(isOn ? look.dim : look.ghost)
                        }
                    }
                    .foregroundStyle(isOn || isHovered ? look.high : look.low)
                    .padding(.vertical, above)
                    .padding(.horizontal, beside)
                    .background(box(5).fill(look.srf2.opacity(isOn ? 1 : 0)))
                    .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
                }
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
        .padding(2)
        .onCard(radius: 7, look.theme.color.surface.sidebar, line: look.cardLine)
        .fixedSize()
    }
}

/// Words that lead elsewhere on the page.
struct RoutineLink<Content: View>: View {
    let name: String
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 2, ring: .own, action: action) { _ in
            HStack(spacing: 4) { content }.foregroundStyle(look.high)
        }
        .fixedSize()
    }
}

/// Leads back, over a page.
struct RoutineBack: View {
    let name: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 5, ring: .own, action: action) { isHovered in
            HStack(spacing: 6) {
                Icon(.arrowLeft, 13)
                Line(name, 12.5, .medium)
            }
            .foregroundStyle(isHovered ? look.high : look.med)
            .padding(EdgeInsets(top: 5, leading: 6, bottom: 5, trailing: 8))
            .background(box(5).fill(look.srf.opacity(isHovered ? 1 : 0)))
            .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
        }
        .padding(.bottom, 14)
    }
}

/// A part of a page.
struct RoutinePanel<Content: View>: View {
    let above: CGFloat
    let beside: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(.vertical, above)
            .padding(.horizontal, beside)
            .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.cardLine)
    }
}

/// What a part is called, with something at its end.
struct RoutinePanelHead<End: View>: View {
    let title: String
    @ViewBuilder let end: End

    init(_ title: String, @ViewBuilder end: () -> End = { EmptyView() }) {
        self.title = title
        self.end = end()
    }

    var body: some View {
        HStack(spacing: 8) {
            RoutineCapitals(title, 10.5).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            end
        }
        .padding(.bottom, 10)
    }
}

/// What is said at its end.
struct RoutineAside: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View { Line(text, 10.5).foregroundStyle(look.ghost).fixedSize() }
}

/// What a routine's agent is told, or that it is nothing.
struct RoutineTold: View {
    let text: String
    let none: String

    @Environment(\.look) private var look

    var body: some View {
        if text.isEmpty {
            Paragraph(none, 12.5, leading: 1.6).italic().foregroundStyle(look.ghost)
        } else {
            Paragraph(text, 12.5, leading: 1.6).foregroundStyle(look.high)
        }
    }
}

/// A clock in a circle, where there is nothing yet.
struct RoutineClock: View {
    let mark: CGFloat
    let across: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        Icon(.clock, mark)
            .foregroundStyle(look.ghost)
            .frame(width: across, height: across)
            .background(Circle().fill(look.theme.color.surface.card))
            .overlay(Circle().strokeBorder(look.cardLine, lineWidth: 1))
    }
}

/// What shows in place of a list with nothing in it.
struct RoutineEmpty: View {
    let title: String
    let about: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 4) {
            Line(title, 12.5).foregroundStyle(look.low)
            Paragraph(about, 11).multilineTextAlignment(.center).foregroundStyle(look.ghost)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .padding(.horizontal, 20)
        .onCard(radius: 9, look.theme.color.surface.sidebar, line: look.cardLine)
    }
}

/// The surface of a card or a row, to press. It lies under what is in it, so that
/// the buttons there are pressed by themselves.
struct RoutineSurface: View {
    let name: String
    let radius: CGFloat
    /// The surface fills under the pointer, and its edge gets stronger.
    var fills = true
    var edge: Color?
    let isHovered: Bool
    var fades = 0.1
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: radius, ring: .own, action: action) { _ in
            box(radius)
                .fill(isHovered && fills ? look.srf : look.theme.color.surface.sidebar)
                .overlay(box(radius).strokeBorder(isHovered ? edge ?? look.cardLine : look.cardLine, lineWidth: 1))
                .moves(Motion.Easing.ease.animation(fades), with: isHovered)
        }
    }
}

// MARK: Columns

/// Columns that share the room, each with a least width (`minmax(…, fr)`).
struct RoutineColumns: Layout {
    /// The least width of each, and its part of the rest.
    let all: [(least: CGFloat, part: CGFloat)]
    var gap: CGFloat = 0

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let width = proposal.width ?? all.reduce(gaps) { $0 + $1.least }
        return CGSize(width: width, height: height(of: subviews, within: width))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        var x = bounds.minX
        for (view, width) in zip(subviews, widths(within: bounds.width)) {
            view.place(
                at: CGPoint(x: x, y: bounds.minY), proposal: ProposedViewSize(width: width, height: bounds.height)
            )
            x += width + gap
        }
    }

    private var gaps: CGFloat { gap * CGFloat(max(0, all.count - 1)) }

    private func height(of subviews: Subviews, within whole: CGFloat) -> CGFloat {
        zip(subviews, widths(within: whole))
            .map { $0.sizeThatFits(ProposedViewSize(width: $1, height: nil)).height }
            .max() ?? 0
    }

    private func widths(within whole: CGFloat) -> [CGFloat] {
        var isLeast = Array(repeating: false, count: all.count)
        while true {
            let taken = zip(all, isLeast).reduce(0) { $0 + ($1.1 ? $1.0.least : 0) }
            let parts = zip(all, isLeast).reduce(0) { $0 + ($1.1 ? 0 : $1.0.part) }
            let part = parts > 0 ? max(0, whole - gaps - taken) / parts : 0
            guard let short = all.indices.first(where: { !isLeast[$0] && all[$0].part * part < all[$0].least }) else {
                return all.indices.map { isLeast[$0] ? all[$0].least : all[$0].part * part }
            }
            isLeast[short] = true
        }
    }
}

/// As many columns as fit, each at least so wide (`auto-fit`).
struct RoutineGrid: Layout {
    let least: CGFloat
    let gap: CGFloat
    var most = Int.max

    private func columns(within whole: CGFloat?) -> CardColumns {
        let fitting = Int(((whole ?? least) + gap) / (least + gap))
        return CardColumns(count: min(max(fitting, 1), most), gap: gap)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        columns(within: proposal.width).sizeThatFits(proposal: proposal, subviews: subviews, cache: &cache)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        columns(within: bounds.width).placeSubviews(in: bounds, proposal: proposal, subviews: subviews, cache: &cache)
    }
}
