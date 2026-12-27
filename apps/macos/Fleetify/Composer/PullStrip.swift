import FleetifyCore
import SwiftUI

// The pull requests of the session's repository in the row under the composer
// (`git/pr-switcher-chip.tsx`, `git/pr-checks-popover.tsx` and the merging in
// `git/branch-strip.tsx`).

/// What is well.
private let green = rgb(0x40b478)

extension PullStanding {
    fileprivate func color(_ look: Look) -> Color {
        switch self {
        case .draft: look.dim
        case .failing: rgb(0xf87171)
        case .conflict: rgb(0xfb923c)
        case .pending: rgb(0xfbbf24)
        case .open: green
        }
    }
}

/// The one that shows. It opens the list of all.
struct PullChipButton: View {
    let composer: ComposerModel
    let chip: PullChip
    let isTight: Bool

    @Environment(\.look) private var look

    var body: some View {
        let color = chip.standing.color(look)
        let isOpen = composer.open == .pulls
        Press("Switch pull request", radius: 10, hint: isOpen ? nil : chip.hint) {
            composer.turn(.pulls)
        } content: { isHovered in
            HStack(spacing: 4) {
                Icon(.gitPullRequest, 11, stroke: 2).foregroundStyle(color)
                Text(verbatim: "#\(chip.number)")
                if !isTight {
                    Text(verbatim: "·").opacity(0.4)
                    Text(verbatim: chip.word).fontWeight(.semibold).foregroundStyle(color)
                }
                Icon(.chevronDown, 10, stroke: 2.25)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
                    .opacity(0.6)
            }
            .font(.code(Typography.Size.s11_5, .medium))
            .foregroundStyle(look.med)
            .padding(.horizontal, 7)
            .frame(height: 20)
            .background(Capsule().fill(chip.standing == .draft ? look.ink(0.06) : color.opacity(0.13)))
            .brightness(isHovered ? 0.05 : 0)
        }
        .fixedSize()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { composer.pullFrame = $0 }
        .opens(.pulls, in: composer)
    }
}

/// What can be done with it.
struct PullActions: View {
    let composer: ComposerModel
    let pulls: WorkPulls
    let isTight: Bool
    /// The list of all has that too.
    let hasOpen: Bool

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            if pulls.isChecking {
                HStack(spacing: 5) {
                    Loader(size: 11, stroke: 2, color: look.low).fixedSize()
                    if !isTight { Line("Checking…", Typography.Size.s12).foregroundStyle(look.low) }
                }
                .help("Checking PR status…")
            }
            if let merged = pulls.merged { after(merged) }
            if let cluster = pulls.cluster { actions(cluster) }
            if let closed = pulls.closed {
                let says = "Closed · #\(closed)"
                RowLink(says: says, hint: says) {
                    composer.act { $0.openPull(number: closed) }
                } before: {
                    Icon(.x, 11)
                }
            }
        }
        .fixedSize()
        .environment(\.isTightRow, isTight)
    }

    @ViewBuilder
    private func actions(_ cluster: PullCluster) -> some View {
        let number = cluster.number
        if hasOpen {
            RowLink(says: "Open · #\(number)", hint: "Open #\(number) on GitHub") {
                composer.act { $0.openPull(number: number) }
            } after: {
                Icon(.externalLink, 11, stroke: 1.85)
            }
            .modifier(ComesFromRight())
        }
        if let checks = cluster.checks { ring(checks) }
        let button = cluster.button
        RowLink(
            says: button.says, hint: composer.open == .merging(number) ? "" : button.hint, canPress: button.canPress,
            colors: (Self.purple(look), Self.purple(look, isLit: true))
        ) {
            composer.turn(.merging(number))
        } after: {
            if button.isBusy {
                Loader(size: 11, stroke: 2, color: Self.purple(look)).fixedSize()
            } else {
                Icon(.gitMerge, 11)
            }
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { composer.mergeFrame = $0 }
        .opens(.merging(number), in: composer)
    }

    @ViewBuilder
    private func after(_ merged: MergedPull) -> some View {
        let number = merged.number
        RowLink(says: "View", hint: "Open #\(number) on GitHub") {
            composer.act { $0.openPull(number: number) }
        } after: {
            Icon(.externalLink, 11, stroke: 1.85)
        }
        .modifier(ComesFromRight())
        if let starts = merged.starts {
            let blue = look.isDark ? rgb(0x6ea2e4) : rgb(0x2563eb)
            RowLink(says: starts.says, hint: starts.hint, canPress: starts.canPress, colors: (blue, blue)) {
                composer.act { $0.startNextRound() }
            } before: {
                if starts.isBusy {
                    Loader(size: 11, stroke: 2, color: blue).fixedSize()
                } else {
                    Icon(.check, 11)
                }
            }
            .modifier(ComesFromRight())
        }
    }

    private func ring(_ checks: PullChecks) -> some View {
        let isOpen = composer.open == .checks
        return Press(checks.title, radius: 11, hint: isOpen ? nil : checks.title) {
            composer.turn(.checks)
        } content: { isHovered in
            ChecksRing(checks: checks)
                .frame(width: 22, height: 22)
                .background(Circle().fill(isOpen ? look.ghost : look.ink(isHovered ? 0.08 : 0)))
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { composer.checksFrame = $0 }
        .opens(.checks, in: composer)
    }

    fileprivate static func purple(_ look: Look, isLit: Bool = false) -> Color {
        if look.isDark { return isLit ? rgb(0xddd6fe) : rgb(0xc4b5fd) }
        return isLit ? rgb(0xa78bfa) : rgb(0x8b5cf6)
    }
}

/// How far the checks are.
private struct ChecksRing: View {
    let checks: PullChecks

    @State private var isFaint = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let isPending = checks.running > 0 && checks.failed == 0
        ZStack {
            Circle().stroke(look.theme.color.border.subtle.opacity(0.55), lineWidth: 2)
            Circle()
                .trim(from: 0, to: CGFloat(checks.done))
                .stroke(color, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: 13, height: 13)
        .opacity(isPending && isFaint ? 0.4 : 1)
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(Motion.Easing.easeInOut.animation(0.7).repeatForever(autoreverses: true)) { isFaint = true }
        }
    }

    private var color: Color {
        if checks.failed > 0 { return look.theme.color.error.text }
        return checks.running > 0 ? look.med : green
    }
}

private struct TightRow: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// The buttons of the row show only their icons.
    fileprivate var isTightRow: Bool {
        get { self[TightRow.self] }
        set { self[TightRow.self] = newValue }
    }
}

/// A button of the row that looks like a link.
private struct RowLink<Before: View, After: View>: View {
    let says: String
    let hint: String
    var canPress = true
    /// At rest and under the pointer, for one that stands out.
    var colors: (Color, Color)?
    let action: @MainActor () -> Void
    @ViewBuilder let before: Before
    @ViewBuilder let after: After

    @Environment(\.look) private var look
    @Environment(\.isTightRow) private var isTight

    init(
        says: String, hint: String, canPress: Bool = true, colors: (Color, Color)? = nil,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder before: () -> Before = { EmptyView() }, @ViewBuilder after: () -> After = { EmptyView() }
    ) {
        (self.says, self.hint, self.canPress, self.colors) = (says, hint, canPress, colors)
        self.action = action
        (self.before, self.after) = (before(), after())
    }

    var body: some View {
        Press(says, radius: 4, hint: hint, action: action) { isHovered in
            HStack(spacing: 5) {
                before
                if !isTight { Line(says, Typography.Size.s12, colors == nil ? .regular : .medium) }
                after
            }
            .foregroundStyle(isHovered ? colors?.1 ?? look.high : colors?.0 ?? look.low)
        }
        .disabled(!canPress)
        .opacity(canPress ? 1 : 0.5)
        .fixedSize()
    }
}

// MARK: What opens over the row

/// The list, the checks or the question, whichever is open.
struct OverPulls: ViewModifier {
    let app: AppModel
    let composer: ComposerModel
    let pulls: WorkPulls?

    func body(content: Content) -> some View {
        let unit = composer.place
        content
            .overlay(alignment: .bottomLeading) {
                if composer.open == .pulls, let pulls, !pulls.rows.isEmpty {
                    PullList(composer: composer, rows: pulls.rows)
                        .offset(x: composer.pullFrame.minX - unit.minX, y: composer.pullFrame.minY - unit.maxY - 6)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if composer.open == .making || composer.open == .moreMaking, let making = pulls?.making {
                    Group {
                        if composer.open == .making {
                            MakingCard(composer: composer, making: making)
                        } else {
                            MakingMenu(app: app, composer: composer)
                        }
                    }
                    .offset(x: composer.makingFrame.maxX - unit.maxX, y: composer.makingFrame.minY - unit.maxY - 6)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if composer.open == .checks, let cluster = pulls?.cluster, let checks = cluster.checks {
                    ChecksList(composer: composer, number: cluster.number, checks: checks)
                        .offset(x: composer.checksFrame.maxX - unit.maxX, y: composer.checksFrame.minY - unit.maxY - 4)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if let cluster = pulls?.cluster, let asking = cluster.asking,
                    composer.open == .merging(cluster.number)
                {
                    MergeCard(composer: composer, cluster: cluster, asking: asking)
                        .offset(x: composer.mergeFrame.maxX - unit.maxX, y: composer.mergeFrame.minY - unit.maxY - 6)
                }
            }
    }
}

private struct Sheet<Content: View>: View {
    let composer: ComposerModel
    let width: CGFloat
    var radius: CGFloat = 8
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(width: width - 2, alignment: .leading)
            .onCard(radius: radius, look.theme.color.surface.popover, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.42), y: -8, blur: 28)], radius: radius)
            .isOpen(in: composer)
            .fixedSize(horizontal: false, vertical: true)
            .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
    }
}

private struct PullList: View {
    private static let row: CGFloat = 30
    private static let tallest: CGFloat = 320

    let composer: ComposerModel
    let rows: [PullRow]

    @Environment(\.look) private var look

    var body: some View {
        Sheet(composer: composer, width: 300) {
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(rows, id: \.number) { row in line(row) }
                }
            }
            .frame(height: min(CGFloat(rows.count) * Self.row, Self.tallest - 10))
            .padding(4)
        }
    }

    private func line(_ row: PullRow) -> some View {
        let color = row.standing.color(look)
        return ZStack(alignment: .trailing) {
            Press("#\(row.number) \(row.name)", radius: 5) {
                composer.pick { composer.act { $0.pickPull(number: row.number) } }
            } content: { isHovered in
                HStack(spacing: 8) {
                    Circle().fill(color).frame(width: 6, height: 6)
                    Text(verbatim: "#\(row.number)")
                        .font(.code(Typography.Size.s11_5))
                        .foregroundStyle(look.med)
                        .fixedSize()
                    badge(row)
                    Line(row.name, Typography.Size.s11_5)
                        .foregroundStyle(look.low)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if row.isShown { Icon(.check, 11, stroke: 2.5).foregroundStyle(look.med) }
                }
                .padding(.leading, 8)
                .padding(.trailing, 30)
                .frame(height: Self.row)
                .background(box(5).fill(look.ink(isHovered ? 0.06 : 0)))
            }
            let title = "Open #\(row.number) on GitHub"
            Press(title, radius: 4, hint: title) {
                composer.pick { composer.act { $0.openPull(number: row.number) } }
            } content: { isHovered in
                Icon(.externalLink, 10)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .padding(2)
            }
            .padding(.trailing, 8)
        }
    }

    private func badge(_ row: PullRow) -> some View {
        Line(row.isDraft ? "DRAFT" : "OPEN", 9.5, .semibold, spacing: 0.04)
            .foregroundStyle(row.isDraft ? look.low : green)
            .padding(.vertical, 1)
            .padding(.horizontal, 5)
            .background(box(4).fill(row.isDraft ? look.ink(0.08) : green.opacity(0.13)))
            .fixedSize()
    }
}

private struct ChecksList: View {
    private static let row: CGFloat = 30
    private static let tallest: CGFloat = 320

    let composer: ComposerModel
    let number: UInt64
    let checks: PullChecks

    @Environment(\.look) private var look

    var body: some View {
        let feet = (checks.canRunAgain ? 1 : 0) + (checks.page == nil ? 0 : 1)
        let rest = 38 + 8 + (feet == 0 ? 0 : CGFloat(feet) * Self.row + 9)
        Sheet(composer: composer, width: 256, radius: 9) {
            counts
            look.line.frame(height: 1)
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(Array(checks.all.enumerated()), id: \.offset) { line($0.element) }
                }
            }
            .frame(height: min(CGFloat(checks.all.count) * Self.row, Self.tallest - rest))
            .padding(4)
            if feet > 0 {
                look.line.frame(height: 1)
                VStack(spacing: 0) {
                    if checks.canRunAgain {
                        foot("Re-run failed checks", .rotate) {
                            composer.act { $0.runAgain(number: number, check: nil) }
                        }
                    }
                    if let page = checks.page {
                        foot("Open checks on GitHub", .externalLink) { composer.pick { openPage(page) } }
                    }
                }
                .padding(4)
            }
        }
    }

    private var counts: some View {
        let all: [(Int, String, Color)] = [
            (checks.passed, "passed", green), (checks.failed, "failing", look.theme.color.error.text),
            (checks.running, "running", look.med),
        ]
        let there = all.filter { $0.0 > 0 }
        return HStack(spacing: 7) {
            ForEach(there, id: \.1) { count, word, color in
                if word != there.first?.1 { Line("·", Typography.Size.s11_5).foregroundStyle(look.ghost) }
                Line("\(count) \(word)", Typography.Size.s11_5, .semibold).foregroundStyle(color)
            }
        }
        .padding(.horizontal, 12)
        .frame(height: 36)
    }

    private func line(_ check: PullCheck) -> some View {
        let page = check.url ?? checks.page
        let title =
            if check.url != nil {
                "Open “\(check.name)” on GitHub"
            } else if page != nil {
                "“\(check.name)” has no direct link yet — open the PR's checks on GitHub"
            } else {
                check.name
            }
        return ZStack(alignment: .trailing) {
            Press(check.name, radius: 6, hint: title) {
                if let page { composer.pick { openPage(page) } }
            } content: { isHovered in
                HStack(spacing: 9) {
                    switch check.outcome {
                    case .passed: Icon(.check, 13, stroke: 2.5).foregroundStyle(green)
                    case .failed: Icon(.x, 13, stroke: 2.5).foregroundStyle(look.theme.color.error.text)
                    case .running: Loader(size: 12, stroke: 2, color: look.med).fixedSize()
                    }
                    Line(check.name, Typography.Size.s12)
                        .foregroundStyle(check.outcome == .running ? look.med : look.high)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Icon(.externalLink, 11, stroke: 1.85)
                        .foregroundStyle(look.dim)
                        .opacity(check.canRunAgain || page == nil ? 0 : isHovered ? 0.95 : 0.45)
                }
                .padding(.horizontal, 9)
                .frame(height: Self.row)
                .background(box(6).fill(isHovered && page != nil ? look.ghost : .clear))
            }
            if check.canRunAgain {
                let title = "Re-run “\(check.name)”"
                Press(title, radius: 4, hint: title) {
                    composer.act { $0.runAgain(number: number, check: check.name) }
                } content: { isHovered in
                    Icon(.rotate, 11, stroke: 2)
                        .foregroundStyle(isHovered ? look.high : look.dim)
                        .padding(2)
                }
                .padding(.trailing, 7)
            }
        }
    }

    private func foot(_ says: String, _ icon: Glyph, action: @escaping @MainActor () -> Void) -> some View {
        Press(says, radius: 6, action: action) { isHovered in
            HStack(spacing: 9) {
                Icon(icon, 12)
                Line(says, Typography.Size.s12)
                Spacer(minLength: 0)
            }
            .foregroundStyle(look.med)
            .padding(.horizontal, 9)
            .frame(height: Self.row)
            .background(box(6).fill(isHovered ? look.ghost : .clear))
        }
    }
}

// MARK: Making one

/// Has the session's agent review what the branch changes.
struct ReviewButton: View {
    let app: AppModel
    let agent: String
    let isTight: Bool

    @Environment(\.look) private var look

    var body: some View {
        Press("Review changes", radius: 6, hint: "Review with \(agent)") {
            app.reviewChanges(by: agent)
        } content: { isHovered in
            Group {
                if isTight { Icon(.scanEye, 12) } else { Line("Review", Typography.Size.s11_5) }
            }
            .foregroundStyle(isHovered ? look.high : look.low)
            .padding(.horizontal, 8)
            .frame(height: 24)
            .background(box(6).fill(look.ink(isHovered ? 0.06 : 0)))
        }
        .fixedSize()
        .modifier(ComesFromRight())
    }
}

/// Makes a pull request of the session's branch. Once there are changes to be
/// seen beside it, it is the row's one button that has a ground.
struct MakingButton: View {
    let composer: ComposerModel
    let making: MakingPull
    let hasCounts: Bool
    let isTight: Bool

    @Environment(\.look) private var look

    var body: some View {
        let (button, isEnabled) = (making.button, making.button.canPress)
        HStack(spacing: 0) {
            Press(button.says, radius: 7, hint: composer.open == .making ? "" : button.hint) {
                composer.turn(.making)
            } content: { isHovered in
                HStack(spacing: 5) {
                    if button.isBusy { Loader(size: 10, stroke: 2, color: look.low).fixedSize() }
                    if isTight, !button.isBusy { Icon(.gitPullRequest, 12) }
                    if !isTight { Line(button.says, Typography.Size.s11_5, hasCounts ? .medium : .regular) }
                }
                .foregroundStyle(isHovered || hasCounts ? look.high : look.low)
                .padding(.horizontal, 8)
                .frame(height: 24)
                .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
            }
            if making.hasMore {
                let isOpen = composer.open == .moreMaking
                Press("More create options", radius: 7, hint: isOpen ? "" : "More create options") {
                    composer.turn(.moreMaking)
                } content: { isHovered in
                    Icon(.chevronDown, 11, stroke: 2.25)
                        .rotationEffect(.degrees(isOpen ? 180 : 0))
                        .foregroundStyle(isHovered ? look.high : hasCounts ? look.low : look.dim)
                        .padding(.horizontal, 4)
                        .frame(height: 24)
                        .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
                        .overlay(alignment: .leading) {
                            if hasCounts { look.ink(0.08).frame(width: 1) }
                        }
                }
            }
        }
        .background(box(7).fill(look.ink(hasCounts ? 0.08 : 0)))
        .disabled(!isEnabled)
        .opacity(button.isBusy ? 0.7 : isEnabled ? 1 : 0.5)
        .fixedSize()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { composer.makingFrame = $0 }
        .opens(composer.open == .moreMaking ? .moreMaking : .making, in: composer)
        .modifier(ComesFromRight())
    }
}

/// Asks before one is made.
private struct MakingCard: View {
    let composer: ComposerModel
    let making: MakingPull

    var body: some View {
        AskingCard(
            composer: composer, title: "Create a pull request?", name: nil, branches: making.branches,
            says: making.says, agrees: "Create PR", color: rgb(0x6ea2e4), ink: rgb(0x0b0b0b)
        ) {
            composer.act { $0.makePull() }
        }
    }
}

private struct MakingMenu: View {
    let app: AppModel
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        Sheet(composer: composer, width: 220) {
            VStack(spacing: 0) {
                row("Create with custom title…") { app.writePull(isDraft: false) }
                row("Create draft PR") { app.writePull(isDraft: true) }
            }
            .padding(4)
        }
    }

    private func row(_ name: String, action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 5) {
            composer.pick(action)
        } content: { isHovered in
            HStack(spacing: 9) {
                Icon(.gitPullRequest, 12)
                Line(name, Typography.Size.s12_5)
                Spacer(minLength: 0)
            }
            .foregroundStyle(look.high)
            .padding(.horizontal, 10)
            .frame(height: 31)
            .background(box(5).fill(look.ink(isHovered ? 0.06 : 0)))
        }
    }
}

/// Asks before it is merged.
private struct MergeCard: View {
    let composer: ComposerModel
    let cluster: PullCluster
    let asking: MergeAsking

    @Environment(\.look) private var look

    var body: some View {
        AskingCard(
            composer: composer, title: asking.title, name: asking.name, branches: asking.branches,
            says: asking.says, agrees: asking.agrees, color: PullActions.purple(look),
            ink: look.isDark ? rgb(0x0b0b0b) : .white
        ) {
            composer.act {
                if cluster.resolves { $0.resolvePull() } else { $0.mergePull(number: cluster.number) }
            }
        }
    }
}

/// A question over the row, and what is done on a yes.
private struct AskingCard: View {
    let composer: ComposerModel
    let title: String
    let name: String?
    let branches: String
    let says: String
    let agrees: String
    let color: Color
    let ink: Color
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Sheet(composer: composer, width: 300) {
            VStack(alignment: .leading, spacing: 8) {
                Line(title, Typography.Size.s12, .medium).foregroundStyle(look.high)
                VStack(alignment: .leading, spacing: 2) {
                    if let name { Paragraph(name, Typography.Size.s11_5).foregroundStyle(look.med) }
                    Text(verbatim: branches)
                        .font(.code(Typography.Size.s11_5))
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(branches)
                    Paragraph(says, Typography.Size.s11_5)
                }
                .foregroundStyle(look.low)
                HStack(spacing: 6) {
                    Spacer(minLength: 0)
                    Press("Cancel", radius: 6) {
                        composer.close()
                    } content: { isHovered in
                        Line("Cancel", Typography.Size.s12)
                            .foregroundStyle(isHovered ? look.high : look.low)
                            .padding(.horizontal, 10)
                            .frame(height: 26)
                            .overlay(box(6).strokeBorder(look.line, lineWidth: 1))
                    }
                    Press(agrees, radius: 6) {
                        composer.pick(action)
                    } content: { _ in
                        Line(agrees, Typography.Size.s12, .medium)
                            .foregroundStyle(ink)
                            .padding(.horizontal, 10)
                            .frame(height: 26)
                            .background(box(6).fill(color))
                    }
                }
            }
            .padding(.vertical, 10)
            .padding(.horizontal, 12)
        }
    }
}
