import FleetifyCore
import SwiftUI

/// The details of the picked row, one block after the other. What they stand in
/// puts them below each other.
struct DeskBlocks: View {
    let blocks: [FleetDeskBlock]
    let app: AppModel
    let control: FleetControlModel
    let focus: FocusState<FleetControlModel.Field?>.Binding
    /// The kind of part that they are in, and whether that tells of something bad.
    var kind: FleetDeskPartKind?
    var isBad = false

    @Environment(\.look) private var look

    var body: some View {
        ForEach(Array(blocks.enumerated()), id: \.offset) { nth, block in
            self.block(nth, block)
        }
    }

    @ViewBuilder private func block(_ nth: Int, _ block: FleetDeskBlock) -> some View {
        switch block {
        case .head(let sign, let title, let chip, let key): head(sign, title, chip, key)
        case .facts(let facts): self.facts(facts).padding(.top, above(factsAt: nth))
        case .words(let text, let look): words(text, look)
        case .code(let text, let isBad): code(text, isBad: isBad || self.isBad)
        case .stats(let stats): DeskStats(stats: stats)
        case .states(let states): self.states(states)
        case .bar(let bar): DeskBar(bar: bar)
        case .progress(let done):
            DeskTrack(part: done, height: 3, color: look.low)
                .padding(.top, 2)
                .padding(.bottom, 6)
        case .split(let shares): DeskSplit(shares: shares)
        case .pace(let at, let usual, let long, let isSlow):
            DeskTrack(part: at, height: 4, color: isSlow ? FleetInk.amber : look.low)
                .overlay { DeskMarks(usual: usual, long: long) }
        case .model(let name, let figures): model(name, figures)
        case .servers(let servers): self.servers(servers)
        case .agents(let agents): self.agents(agents)
        case .choices(let choices): self.choices(choices)
        case .rules: DeskRules(control: control)
        case .controls:
            if let tiles = control.tiles {
                DeskTiles(app: app, control: control, tiles: tiles, focus: focus)
                    .id(ObjectIdentifier(tiles))
            }
        case .part(let part): DeskPart(part: part, app: app, control: control, focus: focus)
        }
    }

    // MARK: Words

    private func head(
        _ sign: FleetDeskSign, _ title: String, _ chip: FleetDeskChip?, _ key: String?
    ) -> some View {
        HStack(spacing: 8) {
            DeskSign(sign: sign, place: chip != nil && sign.isWhose ? .report : .head)
            Line(title, 14, .medium)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            if let key { DeskKey(key: key, isFilled: true) }
            Spacer(minLength: 0)
            if let chip {
                Line(chip.text, 11)
                    .foregroundStyle(DeskInk.alarm(chip.tone, look) ?? (chip.tone == .active ? look.med : look.dim))
                    .fixedSize()
            }
        }
        .foregroundStyle(look.med)
        .frame(height: 21)
    }

    /// Facts stand close under a head, and apart under a text.
    private func above(factsAt nth: Int) -> CGFloat {
        switch kind {
        case nil, .sheet, .spaced: -6
        case .plain: nth == 0 ? -6 : 4
        default: 0
        }
    }

    private func facts(_ facts: [FleetDeskFact]) -> some View {
        Wrapped(gap: 10, below: 4) {
            ForEach(Array(facts.enumerated()), id: \.offset) { _, fact in
                // A long one, such as a folder, goes on in the next line.
                DeskText(fact.text, 10.5, isCode: true)
                    .foregroundStyle(fact.isBad ? look.theme.color.error.text : look.ghost)
            }
        }
    }

    private func words(_ text: String, _ style: FleetDeskWords) -> some View {
        let color =
            switch style {
            case .plain: look.med
            case .dim: look.dim
            case .warning: FleetInk.amber
            case .bad: look.theme.color.error.text
            }
        return DeskText(text, 12.5)
            .lineLimit(style == .dim ? 2 : 4)
            .foregroundStyle(color)
    }

    private func code(_ text: String, isBad: Bool) -> some View {
        DeskText(text, 11.5, isCode: true)
            .lineLimit(3)
            .foregroundStyle(isBad ? look.theme.color.error.text : look.high)
            .padding(.vertical, 7)
            .padding(.horizontal, 9)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(box(6).fill(look.srf))
    }

    // MARK: Figures

    private func states(_ states: [FleetDeskCount]) -> some View {
        VStack(spacing: 2) {
            ForEach(Array(stride(from: 0, to: states.count, by: 2)), id: \.self) { nth in
                HStack(spacing: 10) {
                    ForEach(states[nth..<min(nth + 2, states.count)], id: \.standing) { state($0) }
                }
            }
        }
    }

    private func state(_ of: FleetDeskCount) -> some View {
        let (name, own) =
            switch of.standing {
            case .needs: ("Needs you", FleetInk.amber)
            case .failed: ("Failed", look.theme.color.error.text)
            case .working: ("Working", look.high)
            case .done: ("Done", look.high)
            }
        return HStack(spacing: 8) {
            DeskState(standing: of.standing, across: 11)
            Words(name, 12).foregroundStyle(of.count == 0 ? look.ghost : look.med)
            Spacer(minLength: 0)
            Line("\(of.count)", 11.5, .medium, isCode: true).foregroundStyle(of.count == 0 ? look.ghost : own)
        }
        .frame(height: 24)
        .accessibilityElement(children: .combine)
    }

    private func model(_ name: String, _ figures: [String]) -> some View {
        Wrapped(gap: 10, below: 4) {
            Line(name, 12, .medium).foregroundStyle(look.high)
            ForEach(Array(figures.enumerated()), id: \.offset) { _, figure in
                Line(figure, 10.5, isCode: true)
                    .foregroundStyle(look.ghost)
                    // On the name's baseline.
                    .offset(y: 0.6)
            }
        }
    }

    // MARK: Lists

    private func servers(_ servers: [FleetDeskServer]) -> some View {
        Wrapped(gap: 4) {
            ForEach(Array(servers.enumerated()), id: \.offset) { _, server in
                let bad = look.theme.color.error.text
                HStack(spacing: 5) {
                    Circle()
                        .fill(server.isUp.map { $0 ? FleetInk.green : bad } ?? look.ghost)
                        .frame(width: 6, height: 6)
                    Words(server.name, 11)
                }
                .foregroundStyle(server.isUp == false ? bad : look.med)
                .padding(.horizontal, 7)
                .frame(height: 20)
                .background(box(5).fill(look.srf))
                .help("\(server.name): \(server.status)")
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(server.name): \(server.status)")
            }
        }
    }

    private func agents(_ agents: [FleetDeskAgent]) -> some View {
        VStack(spacing: 0) {
            ForEach(agents, id: \.id) { agent in
                Press(agent.title, radius: 6, ring: .own) {
                    control.go(toAgent: agent.id)
                } content: { isHovered in
                    HStack(spacing: 8) {
                        DeskState(standing: agent.standing, across: 11).frame(width: 14)
                        Words(agent.title, 13, .medium)
                            .modifier(AsWideAs(most: 0.45 * (FleetControlView.room - 12)))
                        Words(agent.sub, 13)
                            .foregroundStyle(look.ghost)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if !agent.time.isEmpty {
                            Line(agent.time, 10.5, isCode: true).foregroundStyle(look.ghost).fixedSize()
                        }
                    }
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .padding(.horizontal, 6)
                    .frame(height: 26)
                    .background(box(6).fill(isHovered ? look.srf : .clear))
                }
            }
        }
    }

    private func choices(_ choices: [FleetDeskChoice]) -> some View {
        VStack(spacing: 2) {
            ForEach(Array(choices.enumerated()), id: \.offset) { _, choice in
                HStack(spacing: 9) {
                    Circle()
                        .fill(choice.isOn ? look.high : .clear)
                        .overlay(Circle().strokeBorder(choice.isOn ? .clear : look.ghost, lineWidth: 1))
                        .frame(width: 7, height: 7)
                    Words(choice.label, 12.5)
                    Spacer(minLength: 0)
                    if let hint = choice.hint { Words(hint, 11).foregroundStyle(look.ghost) }
                }
                .foregroundStyle(choice.isOn ? look.high : look.dim)
                .padding(.horizontal, 8)
                .frame(height: 26)
                .background(box(6).fill(choice.isOn ? look.srf : .clear))
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(choice.isOn ? .isSelected : [])
            }
        }
    }
}

extension FleetDeskSign {
    /// It says whose figures are under it.
    fileprivate var isWhose: Bool {
        switch self {
        case .fleet, .tool: true
        default: false
        }
    }
}

/// Text on as many lines as it takes, or as it may.
private struct DeskText: View {
    let text: String
    let size: CGFloat
    let font: CardFont

    init(_ text: String, _ size: CGFloat, isCode: Bool = false) {
        self.text = text
        self.size = size
        font = isCode ? .code : .geist
    }

    var body: some View {
        // CSS has half of what a line is higher above it, and half below.
        let more = max(0, Typography.Body.leading - font.natural) * size
        Text(verbatim: text)
            .font(font.font(size, .regular))
            .lineSpacing(more)
            .truncationMode(.tail)
            .padding(.vertical, more / 2)
            .fixedSize(horizontal: false, vertical: true)
    }
}

// MARK: Parts

/// Blocks that belong together, under what they are called.
private struct DeskPart: View {
    let part: FleetDeskPart
    let app: AppModel
    let control: FleetControlModel
    let focus: FocusState<FleetControlModel.Field?>.Binding

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: gap) {
            if let label = part.label {
                name(label).padding(.bottom, isClose ? 0 : 4)
            }
            DeskBlocks(
                blocks: part.blocks, app: app, control: control, focus: focus, kind: part.kind,
                isBad: part.label?.tone == .bad
            )
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var gap: CGFloat {
        switch part.kind {
        case .plain: 0
        case .windows: 4
        case .spaced, .tight: 5
        case .split: 6
        case .limits, .sheet: 10
        }
    }

    /// The name stands no further from them than they from each other.
    private var isClose: Bool {
        switch part.kind {
        case .tight, .split, .sheet: true
        case .plain, .spaced, .windows, .limits: false
        }
    }

    private func name(_ label: FleetDeskLabel) -> some View {
        let isQuiet = part.kind == .tight || part.kind == .split
        return HStack(spacing: 6) {
            Words(label.text.uppercased(), 13, spacing: 0.06)
                .foregroundStyle(DeskInk.alarm(label.tone, look) ?? look.ghost)
                .fixedSize()
            ForEach(Array(label.notes.enumerated()), id: \.offset) { _, note in
                Line(isQuiet ? note.text : note.text.uppercased(), isQuiet ? 10.5 : 13, isCode: true)
                    .foregroundStyle(note.isBad ? look.theme.color.error.text : look.low)
            }
        }
        .frame(height: 19.5)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// Where `FLEET.md` is edited.
private struct DeskRules: View {
    private static let size: CGFloat = 12

    @Bindable var control: FleetControlModel

    @Environment(\.look) private var look

    var body: some View {
        if control.rules != nil {
            CodeArea(
                text: $control.rules, name: "FLEET.md", size: Self.size, line: Self.size * 1.55,
                startsFocused: false, color: look.high, wash: look.theme.color.selection.normal
            ) { control.setFocus($0, of: .rules) }
                .background(alignment: .topLeading) {
                    if control.rules?.isEmpty == true {
                        Text(verbatim: fleetRulesHint())
                            .font(.code(Self.size))
                            .foregroundStyle(look.dim)
                            .padding(.top, 2)
                    }
                }
                .padding(.vertical, 9)
                .padding(.horizontal, 10)
                .frame(minHeight: 178, maxHeight: .infinity)
                .onCard(
                    radius: 7, look.srf,
                    line: control.field == .rules ? look.theme.color.border.strong : look.line
                )
                .takesPresses(of: .rules, in: control)
        }
    }
}

// MARK: Tiles of figures

private struct DeskStats: View {
    let stats: [FleetDeskStat]

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 6) {
            ForEach(Array(stride(from: 0, to: stats.count, by: 3)), id: \.self) { nth in
                HStack(alignment: .top, spacing: 6) {
                    ForEach(nth..<min(nth + 3, stats.count), id: \.self) { tile(stats[$0]) }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func tile(_ stat: FleetDeskStat) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Line(stat.label.uppercased(), 10.5, spacing: 0.06).foregroundStyle(look.ghost)
            Line(stat.value, 18, .medium)
                .monospacedDigit()
                .foregroundStyle(DeskInk.alarm(stat.tone, look) ?? look.high)
            note(stat.note)
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 10)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(box(7).fill(look.srf))
        .help(stat.hint ?? "")
        .accessibilityElement(children: .combine)
    }

    private func note(_ text: String) -> some View {
        let size: CGFloat = 10.5
        let more = max(0, 1.35 - CardFont.code.natural) * size
        return Text(verbatim: text)
            .font(.code(size))
            .lineSpacing(more)
            .padding(.vertical, more / 2)
            .fixedSize(horizontal: false, vertical: true)
            .foregroundStyle(look.ghost)
    }
}

// MARK: Tracks

/// A track that is filled up to a `part` of it.
private struct DeskTrack: View {
    let part: Double
    let height: CGFloat
    let color: Color

    @Environment(\.look) private var look

    var body: some View {
        let part = min(max(part, 0), 1)
        GeometryReader { track in
            Capsule()
                .fill(color)
                .frame(width: track.size.width * part)
                .moves(Motion.Easing.ease.animation(0.4), with: part)
        }
        .frame(height: height)
        .background(Capsule().fill(look.srf2))
        .accessibilityHidden(true)
    }
}

/// The marks of a turn's usual time and of a long one, over its track.
private struct DeskMarks: View {
    let usual: Double?
    let long: Double?

    @Environment(\.look) private var look

    var body: some View {
        GeometryReader { track in
            if let usual { mark(usual * track.size.width, 1.5, look.med) }
            if let long { mark(long * track.size.width, 1, look.dim) }
        }
        .accessibilityHidden(true)
    }

    private func mark(_ at: CGFloat, _ width: CGFloat, _ color: Color) -> some View {
        color
            .frame(width: width, height: 10)
            .offset(x: at - width / 2, y: -3)
    }
}

private struct DeskBar: View {
    let bar: FleetDeskBar

    @Environment(\.look) private var look

    var body: some View {
        let alarm = DeskInk.alarm(bar.tone, look)
        HStack(spacing: 8) {
            Group {
                // The name of a part of its own is written as such.
                if bar.isNamed {
                    Words(bar.name.uppercased(), 12, spacing: 0.06).foregroundStyle(alarm ?? look.ghost)
                } else {
                    Words(bar.name, 12)
                }
            }
            .frame(width: 92, alignment: .leading)
            DeskTrack(part: bar.share, height: 4, color: alarm ?? look.low)
            figure(bar.value, 11, alarm ?? look.high).frame(width: 40, alignment: .trailing)
            figure(bar.note, 10.5, look.ghost).frame(width: 82, alignment: .trailing)
        }
        .foregroundStyle(look.med)
        .frame(height: 18)
        .help(bar.hint ?? "")
        .accessibilityElement(children: .combine)
    }

    private func figure(_ text: String, _ size: CGFloat, _ color: Color) -> some View {
        // One that is wider than its place reaches out of it to the left.
        Line(text, size, isCode: true)
            .monospacedDigit()
            .foregroundStyle(color)
            .fixedSize()
    }
}

/// Where the time went.
private struct DeskSplit: View {
    let shares: [FleetDeskShare]

    @Environment(\.look) private var look

    var body: some View {
        // The gaps come off all of them alike.
        let whole = FleetControlView.room - 2 * CGFloat(max(0, shares.count - 1))
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 2) {
                ForEach(Array(shares.enumerated()), id: \.offset) { nth, share in
                    let (before, after) = (nth == 0 ? 3.0 : 0, nth == shares.count - 1 ? 3.0 : 0)
                    UnevenRoundedRectangle(
                        topLeadingRadius: before, bottomLeadingRadius: before, bottomTrailingRadius: after,
                        topTrailingRadius: after, style: .circular
                    )
                    .fill(color(share.by))
                    .frame(width: max(2, whole * share.share))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: 6)
            .background(box(3).fill(look.srf2))
            .accessibilityHidden(true)
            Wrapped(gap: 14, below: 4) {
                ForEach(Array(shares.enumerated()), id: \.offset) { _, share in
                    HStack(spacing: 6) {
                        box(2).fill(color(share.by)).frame(width: 7, height: 7)
                        Line(share.name, 11.5)
                        Line(share.time, 10.5, isCode: true).foregroundStyle(look.ghost)
                    }
                    .fixedSize()
                    .accessibilityElement(children: .combine)
                }
            }
            .foregroundStyle(look.med)
        }
    }

    private func color(_ by: FleetDeskTook) -> Color {
        switch by {
        case .model: look.med
        case .tools: look.dim
        case .waiting: look.ghost
        }
    }
}
