import FleetifyCore
import SwiftUI

/// The details of a session: a column beside its chat, or a card over it while
/// something else is open there. What is in it comes from the core as rows and
/// their parts; this draws them.
struct DetailsPanel: View {
    static let width: CGFloat = 300
    fileprivate static let green: UInt32 = 0x3fb950
    fileprivate static let red: UInt32 = 0xe5735f

    let app: AppModel
    let chat: ChatModel
    let floats: Bool
    /// How high the page is.
    let page: CGFloat

    @State private var details: DetailsModel?
    @Environment(\.look) private var look

    var body: some View {
        Group {
            if floats {
                AtMost(height: max(200, page - 160)) {
                    list.padding(EdgeInsets(top: 6, leading: 16, bottom: 14, trailing: 16))
                }
                .frame(width: Self.width)
                .background(box(14).fill(look.theme.color.surface.float))
                .clipShape(box(14))
                .shadows(
                    look.theme.shadow.floatRing
                        + [TokenShadow(.black.opacity(0.55), y: 18, blur: 44, spread: -14)],
                    radius: 14
                )
                .padding(.top, 46)
                .padding(.trailing, 10)
                .comesIn(Motion.Easing.settle.animation(0.16), from: CGSize(width: 0, height: 3))
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    // The window's buttons are in the same line.
                    Line("Environment", 13.5, .medium)
                        .foregroundStyle(look.high)
                        .padding(.horizontal, 16)
                        .frame(height: 44)
                        .accessibilityAddTraits(.isHeader)
                    ThinScroll { list.padding(EdgeInsets(top: 0, leading: 16, bottom: 24, trailing: 16)) }
                }
                .padding(.leading, 1)
                .frame(width: Self.width)
                .frame(maxHeight: .infinity, alignment: .top)
                .background(look.theme.color.surface.card)
                .overlay(alignment: .leading) { look.line.frame(width: 1) }
                .comesIn(Motion.Easing.snap.animation(0.3), from: CGSize(width: 16, height: 0))
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Session details")
        .task {
            let details = details ?? DetailsModel(app: app, chat: chat)
            self.details = details
            await details.follow()
        }
        .onChange(of: chat.changes) { details?.read() }
        .onChange(of: app.list.entries) { details?.read() }
    }

    @ViewBuilder private var list: some View {
        if let details {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(details.sections.enumerated()), id: \.element.key) { nth, section in
                    if nth > 0 { look.line.frame(height: 1) }
                    DetailSectionView(details: details, section: section, hasHead: nth > 0 || floats)
                        .padding(.top, nth > 0 ? 12 : floats ? 8 : 2)
                        .padding(.bottom, 12)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct DetailSectionView: View {
    let details: DetailsModel
    let section: DetailSection
    let hasHead: Bool

    @Environment(\.look) private var look

    private var isOpen: Bool { !section.folds || details.open.contains(section.key) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if hasHead {
                HStack(spacing: 8) {
                    title
                    Spacer(minLength: 0)
                    end
                }
                .frame(minHeight: 22)
                .padding(.bottom, 6)
            }
            if section.folds {
                Unfold(
                    isOpen: isOpen, height: Motion.Easing.snap.animation(0.3), fade: Motion.Easing.ease.animation(0.22)
                ) { content }
            } else {
                content
            }
        }
    }

    @ViewBuilder private var title: some View {
        let words = Line(section.title, 13.5, .medium).foregroundStyle(look.high)
        if section.folds {
            Press(section.title, radius: 4) {
                details.turn(section.key)
            } content: { _ in
                HStack(spacing: 4) {
                    words
                    DetailChevron(isOpen: isOpen, size: 14, color: look.dim)
                }
            }
            .fixedSize()
        } else {
            words.accessibilityAddTraits(.isHeader)
        }
    }

    @ViewBuilder private var end: some View {
        switch section.end {
        case .nothing: EmptyView()
        case .says(let text): Line(text, 12.5).monospacedDigit().foregroundStyle(look.dim).fixedSize()
        case .meter(let percent):
            if !isOpen {
                HStack(spacing: 10) {
                    Line("\(Int(percent))%", 12.5).monospacedDigit().foregroundStyle(look.dim)
                    box(3).fill(look.ink(0.12))
                        .overlay(alignment: .leading) {
                            box(3).fill(look.high).frame(width: 44 * max(4, percent) / 100)
                        }
                        .frame(width: 44, height: 6)
                }
                .fixedSize()
            }
        }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(section.rows, id: \.key) { row in
                DetailRowView(details: details, row: row)
                if row.does == .editRules, details.rules != nil { RulesField(details: details) }
            }
            if let context = section.context { DetailContextView(details: details, context: context) }
            if let pull = section.pull { DetailPullView(details: details, pull: pull) }
            if let says = section.empty {
                Paragraph(says, 12.5)
                    .foregroundStyle(look.dim)
                    .padding(.leading, 28)
                    .frame(minHeight: 28)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct DetailChevron: View {
    let isOpen: Bool
    let size: CGFloat
    let color: Color

    var body: some View {
        Icon(.chevronRight, size)
            .foregroundStyle(color)
            .rotationEffect(.degrees(isOpen ? 90 : 0))
            .moves(Motion.Easing.ease.animation(0.12), with: isOpen)
    }
}

private struct DetailRowView: View {
    let details: DetailsModel
    let row: DetailRow

    @Environment(\.look) private var look

    var body: some View {
        let opens = !row.parts.isEmpty
        let isOpen = opens && details.open.contains(row.key)
        VStack(alignment: .leading, spacing: 0) {
            if opens || row.does != nil {
                Press(row.label, radius: 7, hint: row.tip?.sub) {
                    if opens { details.turn(row.key) } else if let does = row.does { details.run(does) }
                } content: { isHovered in
                    line(opens: opens, isOpen: isOpen)
                        .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
                }
            } else {
                line(opens: false, isOpen: false)
            }
        }
        .padding(.horizontal, -6)
        if opens {
            Unfold(
                isOpen: isOpen, height: Motion.Easing.snap.animation(0.3), fade: Motion.Easing.ease.animation(0.22)
            ) {
                DetailParts(details: details, key: row.key, parts: row.parts)
                    .padding(.leading, 11)
                    .overlay(alignment: .leading) { look.line.frame(width: 1) }
                    .padding(EdgeInsets(top: 2, leading: 27, bottom: 8, trailing: 0))
            }
        }
    }

    private func line(opens: Bool, isOpen: Bool) -> some View {
        HStack(spacing: 10) {
            DetailSign(icon: row.icon).frame(width: 18).foregroundStyle(look.dim)
            HStack(spacing: 0) {
                Line(row.label, 13.5)
                    .foregroundStyle(row.lines == nil ? look.high : look.dim)
                    .layoutPriority(1)
                if let note = row.note { Line(" · \(note)", 13.5).foregroundStyle(look.dim) }
                if let lines = row.lines { counts(lines) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let end = row.end {
                Line(end, row.isValue ? 13 : 12.5)
                    .monospacedDigit()
                    .foregroundStyle(row.isValue ? look.high : look.dim)
                    .fixedSize()
            }
            if row.key == "place" { DetailSettings(details: details) }
            if opens { DetailChevron(isOpen: isOpen, size: 13, color: look.ghost) }
        }
        .padding(.horizontal, 6)
        .frame(height: 30)
    }

    private func counts(_ lines: DetailLines) -> some View {
        let green = look.pick(dark: rgb(DetailsPanel.green), light: rgb(0x1a7f37))
        let red = look.pick(dark: rgb(DetailsPanel.red), light: rgb(0xcf222e))
        return HStack(spacing: 4) {
            Line("+\(lines.plus.formatted())", 13.5).foregroundStyle(green)
            Line("−\(lines.minus.formatted())", 13.5).foregroundStyle(red)
        }
        .monospacedDigit()
        .padding(.leading, 4)
        .fixedSize()
    }
}

private struct DetailSign: View {
    let icon: DetailIcon

    @Environment(\.look) private var look

    var body: some View {
        switch icon {
        case .named(let name): if let glyph = Glyph(rawValue: name) { Icon(glyph, 15) }
        case .agent(let tool): Logo(tool: tool, size: 15)
        case .spinner: Spinner(size: 13, stroke: 1.7, color: look.med).fixedSize()
        }
    }
}

private struct DetailSettings: View {
    let details: DetailsModel

    @Environment(\.look) private var look

    var body: some View {
        Press("Settings", radius: 7, hint: "Settings") {
            details.openSettings()
        } content: { isHovered in
            Icon(.settings, 15)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: 26, height: 26)
                .background(box(7).fill(look.ink(isHovered ? 0.08 : 0)))
        }
        .fixedSize()
    }
}

/// Where the user writes rules for the session.
private struct RulesField: View {
    let details: DetailsModel

    @Environment(\.look) private var look

    var body: some View {
        // Closed, it may still be told what it held.
        let text = Binding<String?>(
            get: { details.rules }, set: { if details.rules != nil { details.rules = $0 } }
        )
        VStack(alignment: .trailing, spacing: 6) {
            CodeArea(
                text: text, name: "Instructions", size: 12.5, line: 1.5, rows: nil, isCode: false,
                color: look.high, wash: look.ink(0.2), focused: { _ in }
            )
            .background(alignment: .topLeading) {
                if details.rules?.isEmpty != false {
                    Paragraph(
                        "Rules for this session only. The agent reads them on its next start.", 12.5, leading: 1.5
                    )
                        .foregroundStyle(look.ghost)
                        .accessibilityHidden(true)
                }
            }
            .frame(height: 94)
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .background(box(9).fill(look.theme.color.surface.float))
            .shadows(look.theme.shadow.floatRing, radius: 9)
            HStack(spacing: 6) {
                DetailButtonView(label: "Cancel") { details.rules = nil }
                DetailButtonView(label: "Save", isPrimary: true) { details.saveRules() }
            }
        }
        .padding(EdgeInsets(top: 4, leading: 28, bottom: 6, trailing: 0))
    }
}

private struct DetailButtonView: View {
    let label: String
    var isPrimary = false
    var isEnabled = true
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(label, radius: 7, action: action) { isHovered in
            Line(label, 12.5, .medium)
                .foregroundStyle(isPrimary ? look.theme.color.surface.card : look.high)
                .padding(.horizontal, 10)
                .frame(height: 26)
                .background(box(7).fill(isPrimary ? look.high : look.ink(isHovered && isEnabled ? 0.13 : 0.08)))
        }
        .fixedSize()
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.6)
    }
}

private struct DetailDot: View {
    let mark: DetailMark

    var body: some View {
        let color: UInt32 = switch mark {
        case .done: DetailsPanel.green
        case .failed: DetailsPanel.red
        case .waiting: 0xd29922
        }
        Circle().fill(rgb(color)).frame(width: 7, height: 7)
    }
}

// MARK: What rows open onto

private struct DetailParts: View {
    let details: DetailsModel
    let key: String
    let parts: [DetailPart]

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(parts.enumerated()), id: \.offset) { nth, part in view(of: part, nth: nth) }
        }
        .padding(.top, 4)
        .padding(.bottom, 2)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func view(of part: DetailPart, nth _: Int) -> some View {
        switch part {
        case .meta(let tool, let mark, let text, let dim):
            HStack(spacing: 7) {
                if let mark { DetailDot(mark: mark) }
                if let tool { Logo(tool: tool, size: 13) }
                Line(text, 12.5).foregroundStyle(look.med).layoutPriority(1)
                Line(dim, 12.5).foregroundStyle(look.dim)
            }
        case .path(let path):
            RichText(content: RichContent(path, 12, TextLook(color: look.dim, isCode: true)))
        case .pair(let name, let value):
            HStack(spacing: 10) {
                Line(name, 12.5).foregroundStyle(look.dim).fixedSize()
                Spacer(minLength: 0)
                Line(value, 12.5, .medium).foregroundStyle(look.high)
            }
            .frame(minHeight: 22)
        case .caption(let text):
            Line(text, 11.5, .medium).foregroundStyle(look.dim).padding(.top, 4)
        case .text(let text, let tone):
            DetailTextView(text: text, tone: tone)
        case .buttons(let buttons):
            Wrapped(gap: 6) {
                ForEach(Array(buttons.enumerated()), id: \.offset) { _, button in
                    DetailButtonView(label: button.label, isPrimary: button.isPrimary) { details.run(button.does) }
                }
            }
            .padding(.top, 2)
        case .calls(let calls, let first):
            DetailCalls(details: details, key: key, calls: calls, first: Int(first))
        }
    }
}

/// A text that scrolls once it is higher than its place.
private struct DetailTextView: View {
    let text: String
    let tone: DetailTone

    @Environment(\.look) private var look

    var body: some View {
        let isError = tone == .error
        let red = look.pick(dark: rgb(DetailsPanel.red), light: rgb(0xc4432b))
        let color = isError ? red : tone == .answered ? look.med : look.high
        AtMost(height: 220) {
            RichText(
                content: RichContent(
                    text, tone == .prose ? 12.5 : 11.5, TextLook(color: color, isCode: tone != .prose), leading: 1.5
                ),
                isOnSurface: true
            )
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
        }
        .background(box(8).fill(isError ? rgb(DetailsPanel.red).opacity(0.09) : look.ink(0.05)))
        .clipShape(box(8))
    }
}

private struct DetailCalls: View {
    let details: DetailsModel
    let key: String
    let calls: [DetailCall]
    /// How many show at first.
    let first: Int

    @Environment(\.look) private var look

    var body: some View {
        let isWhole = details.whole.contains(key)
        VStack(alignment: .leading, spacing: 2) {
            ForEach(calls.prefix(isWhole ? calls.count : first), id: \.id) { call in
                DetailCallView(details: details, key: "\(key) call \(call.id)", call: call)
            }
            if calls.count > first {
                Press(isWhole ? "Show less" : "Show all \(calls.count)", radius: 6) {
                    details.turnWhole(key)
                } content: { isHovered in
                    Line(isWhole ? "Show less" : "Show all \(calls.count)", 13)
                        .foregroundStyle(isHovered ? look.high : look.dim)
                        .padding(.vertical, 4)
                        .padding(.horizontal, 6)
                }
                .fixedSize()
                .padding(.leading, 22)
            }
        }
        // What folds away is cut at its edges.
        .padding(.leading, -6)
    }
}

private struct DetailCallView: View {
    let details: DetailsModel
    let key: String
    let call: DetailCall

    @Environment(\.look) private var look

    var body: some View {
        let isOpen = details.open.contains(key)
        let mark: Color = switch call.mark {
        case .done: .clear
        case .failed: rgb(DetailsPanel.red)
        case .waiting: rgb(DetailsPanel.green)
        }
        VStack(alignment: .leading, spacing: 2) {
            Press(call.text, radius: 8) {
                details.turn(key, call: call.id)
            } content: { isHovered in
                HStack(alignment: .top, spacing: 8) {
                    Circle().fill(mark).frame(width: 6, height: 6).padding(.top, 6).padding(.leading, 2)
                    words.frame(maxWidth: .infinity, alignment: .leading)
                    Line(call.when, 11.5)
                        .monospacedDigit()
                        .foregroundStyle(call.mark == .failed ? rgb(DetailsPanel.red) : look.ghost)
                        .frame(height: 18)
                        .fixedSize()
                }
                .padding(EdgeInsets(top: 6, leading: 4, bottom: 6, trailing: 6))
                .background(box(8).fill(look.ink(isOpen || isHovered ? 0.05 : 0)))
            }
            if isOpen, let parts = details.parts[call.id] {
                DetailParts(details: details, key: key, parts: parts)
                    .padding(EdgeInsets(top: 2, leading: 10, bottom: 6, trailing: 10))
                    .background(box(9).fill(look.ink(0.035)))
                    .padding(EdgeInsets(top: 0, leading: 18, bottom: 6, trailing: 0))
            }
        }
    }

    private var words: some View {
        let (folder, isCommand) = (call.folder.map { "  \($0)" } ?? "", call.isCommand)
        return Text(verbatim: isCommand ? "$ \(call.text)" : call.text + folder)
            .font(isCommand ? .code(11.5) : .geist(13))
            .foregroundStyle(look.ink(isCommand ? 0.78 : 0.86))
            .lineLimit(2)
            .multilineTextAlignment(.leading)
            .frame(minHeight: 18)
    }
}

// MARK: The context

private struct DetailContextView: View {
    let details: DetailsModel
    let context: DetailContext

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Line(context.used, 14, .medium).foregroundStyle(look.high)
                Spacer(minLength: 0)
                Line(context.of, 12.5).monospacedDigit().foregroundStyle(look.dim)
            }
            bar.padding(.top, 8).padding(.bottom, 12)
            HStack {
                Line("Auto-compact at", 13.5)
                Spacer(minLength: 0)
                Line("90%", 13.5, .medium)
            }
            .foregroundStyle(look.high)
            Paragraph(
                """
                When the context is this full, Fleetify summarizes older messages before the next turn, so the \
                agent keeps room to work.
                """,
                12.5, leading: 1.45
            )
            .foregroundStyle(look.dim)
            .padding(.top, 4)
            .padding(.bottom, 10)
            ForEach(context.parts, id: \.name) { line($0) }
            ForEach(context.rest, id: \.name) { line($0).padding(.top, $0.kind == .buffer ? 10 : 0) }
            if !context.totals.isEmpty { totals }
            HStack {
                Line(context.compacted, 12.5).foregroundStyle(look.dim)
                Spacer(minLength: 0)
                DetailButtonView(label: "Compact now", isEnabled: context.canCompact) { details.compact() }
            }
            .padding(.top, 12)
        }
        .padding(.top, 8)
    }

    private var bar: some View {
        GeometryReader { bar in
            HStack(spacing: 2) {
                ForEach(context.parts, id: \.name) { piece($0, in: bar.size.width) }
                Spacer(minLength: 0)
                ForEach(context.rest.filter { $0.kind == .buffer }, id: \.name) { piece($0, in: bar.size.width) }
            }
            .background(look.ink(0.1))
            .clipShape(box(3))
        }
        .frame(height: 5)
        .accessibilityHidden(true)
    }

    private func piece(_ share: DetailShare, in width: CGFloat) -> some View {
        Rectangle().fill(color(of: share.kind)).frame(width: max(2, width * share.share), height: 5)
    }

    private func line(_ share: DetailShare) -> some View {
        HStack(spacing: 10) {
            box(3).fill(color(of: share.kind)).frame(width: 10, height: 10).padding(.horizontal, 1)
            Line(share.name, 13).frame(maxWidth: .infinity, alignment: .leading)
            Line(share.tokens, 13).monospacedDigit().fixedSize()
            Line(share.percent, 13).monospacedDigit().foregroundStyle(look.high).frame(width: 52, alignment: .trailing)
        }
        .foregroundStyle(look.med)
        .frame(height: 26)
    }

    private var totals: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("This session", 12).foregroundStyle(look.dim).padding(.bottom, 2)
            ForEach(context.totals, id: \.name) { total in
                HStack {
                    Line(total.name, 13).foregroundStyle(look.med)
                    Spacer(minLength: 0)
                    Line(total.value, 13, .medium).monospacedDigit().foregroundStyle(look.high)
                }
                .frame(height: 26)
            }
        }
        .padding(.leading, 22)
        .padding(.top, 10)
    }

    private func color(of kind: DetailShareKind) -> Color {
        switch kind {
        case .messages: rgb(0x4c8dff)
        case .system: rgb(0xe0803a)
        case .buffer: look.ink(0.28)
        case .free: look.ink(0.1)
        }
    }
}

// MARK: The pull request

private struct DetailPullView: View {
    let details: DetailsModel
    let pull: DetailPull

    @Environment(\.look) private var look

    var body: some View {
        let icon: Glyph = pull.isMerged ? .gitMerge : pull.isDraft ? .gitPullRequestDraft : .gitPullRequest
        let color = pull.isMerged ? rgb(0xa371f7) : pull.isDraft ? look.dim : rgb(DetailsPanel.green)
        HStack(alignment: .top, spacing: 10) {
            Icon(icon, 15).foregroundStyle(color).frame(width: 18, height: 24)
            VStack(alignment: .leading, spacing: 2) {
                Press(pull.title, radius: 4, hint: "Open the pull request") {
                    if let url = pull.url { details.show(url) }
                } content: { isHovered in
                    Line(pull.title, 13.5)
                        .underline(isHovered)
                        .foregroundStyle(look.high)
                        .frame(maxWidth: .infinity, minHeight: 24, alignment: .leading)
                }
                HStack(spacing: 7) {
                    Line(pull.place, 12.5).foregroundStyle(look.med)
                    Line(pull.state, 12.5).foregroundStyle(look.dim).fixedSize()
                    Spacer(minLength: 0)
                    if let mark = pull.mark { DetailDot(mark: mark).padding(.trailing, 9) }
                }
                if let says = pull.checks { checks(says) }
                if let says = pull.ready {
                    DetailButtonView(label: says) { details.markReady() }.padding(.top, 6)
                }
            }
        }
        .padding(.top, 10)
        .padding(.bottom, 4)
    }

    @ViewBuilder
    private func checks(_ says: String) -> some View {
        let isOpen = details.open.contains("checks")
        Press(says, radius: 6) {
            details.turn("checks")
        } content: { isHovered in
            HStack(spacing: 7) {
                if pull.mark == .failed {
                    Icon(.circleAlert, 13).foregroundStyle(rgb(DetailsPanel.red))
                } else if let mark = pull.mark {
                    DetailDot(mark: mark)
                }
                Line(says, 12.5).foregroundStyle(isHovered ? look.high : look.med)
                DetailChevron(isOpen: isOpen, size: 13, color: look.dim)
            }
            .padding(.vertical, 2)
        }
        .fixedSize()
        .padding(.top, 4)
        Unfold(isOpen: isOpen, height: Motion.Easing.snap.animation(0.3), fade: Motion.Easing.ease.animation(0.22)) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(pull.runs.enumerated()), id: \.offset) { _, run in
                    Press(run.name, radius: 6) {
                        if let url = run.url { details.show(url) }
                    } content: { isHovered in
                        HStack(spacing: 9) {
                            DetailDot(mark: run.mark)
                            Line(run.name, 12.5).foregroundStyle(isHovered ? look.high : look.med)
                        }
                        .padding(.horizontal, 4)
                        .frame(maxWidth: .infinity, minHeight: 24, alignment: .leading)
                        .background(box(6).fill(look.ink(isHovered ? 0.06 : 0)))
                    }
                    .disabled(run.url == nil)
                }
            }
            .padding(.top, 2)
        }
    }
}
