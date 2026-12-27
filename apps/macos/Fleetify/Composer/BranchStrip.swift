import FleetifyCore
import SwiftUI

/// The branches the session works on (`git/branch-strip.tsx`), what they
/// change, and the button that brings the base up to its remote.
struct BranchStrip: View {
    let app: AppModel
    let composer: ComposerModel
    let place: WorkPlace
    let width: CGFloat

    /// The buttons show only their icons, for the names of the branches to have
    /// room, and then only the session's own branch and what matters most.
    private var isTight: Bool { width < 760 }
    private var isTighter: Bool { width < 480 }

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            if let chip = place.pulls.chip {
                PullChipButton(composer: composer, chip: chip, isTight: isTight)
            } else {
                Icon(.gitBranch, 12, stroke: 1.85).opacity(0.55)
            }
            HStack(spacing: 4) {
                if let own = place.own {
                    BranchName(composer: composer, side: .own, branch: own, color: look.low, opens: place.hasMenus)
                    if !isTighter {
                        Icon(.arrowRight, 10, stroke: 1.75).foregroundStyle(look.ghost).opacity(0.35)
                    }
                }
                if place.own == nil || !isTighter {
                    BranchName(
                        composer: composer, side: .base, branch: place.base, color: look.dim, opens: place.hasMenus
                    )
                }
            }
            .padding(.vertical, 1)
            .padding(.horizontal, 2)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                composer.branchesFrame = $0
            }
            .opens(.workBranches, in: composer)
            if let counts = place.counts, !isTighter { counted(counts) }
            if place.isWorktree {
                Icon(.folderGit, 12, stroke: 1.9)
                    .opacity(0.7)
                    .help(
                        """
                        This session works in an isolated git worktree — its file edits are separate from \
                        the source repo's working tree
                        """
                    )
            }
            Spacer(minLength: 0)
            if let sync = place.sync, !isTighter { button(sync).padding(.trailing, 2) }
            if let reviewer = place.pulls.reviewer, !isTighter {
                ReviewButton(app: app, agent: reviewer, isTight: isTight)
            }
            if let making = place.pulls.making {
                MakingButton(composer: composer, making: making, hasCounts: place.counts != nil, isTight: isTight)
            }
            PullActions(
                composer: composer, pulls: place.pulls, isTight: isTight, hasOpen: !isTighter || place.isWorktree
            )
        }
        .foregroundStyle(look.dim)
        .frame(minHeight: 24)
        .padding(.leading, 11)
        .overlay(alignment: .leading) { Rectangle().fill(look.ink(0.08)).frame(width: 1, height: 24) }
    }

    /// The lines the branch changes, which open the changes.
    private func counted(_ counts: WorkCounts) -> some View {
        Press(counts.hint, radius: 6, hint: counts.hint) {
            app.showBranchChanges()
        } content: { isHovered in
            HStack(spacing: 4) {
                if let added = counts.added { Text(verbatim: added).foregroundStyle(rgb(0x4abe7d)) }
                if let removed = counts.removed { Text(verbatim: removed).foregroundStyle(rgb(0xf06e6e)) }
            }
            .font(.geist(Typography.Size.s11_5))
            .monospacedDigit()
            .padding(.horizontal, 5)
            .frame(height: 22)
            .background(box(6).fill(look.ink(isHovered ? 0.06 : 0)))
        }
        .fixedSize()
        .padding(.horizontal, -1)
        .modifier(ComesFromRight())
    }

    private func button(_ sync: SyncButton) -> some View {
        Press(sync.says, radius: 4, hint: sync.hint) {
            composer.act { $0.syncBase() }
        } content: { isHovered in
            HStack(spacing: 5) {
                if sync.isRunning {
                    Loader(size: 11, stroke: 2, color: look.low).fixedSize()
                } else {
                    Icon(.refresh, 11, stroke: 1.85)
                }
                if !isTight { Line(sync.says, Typography.Size.s12) }
            }
            .foregroundStyle(isHovered ? look.high : look.low)
        }
        .disabled(!sync.isEnabled)
        .opacity(sync.isEnabled ? 1 : 0.5)
        .fixedSize()
        .modifier(ComesFromRight())
    }
}

/// How something new in the row comes in.
struct ComesFromRight: ViewModifier {
    func body(content: Content) -> some View {
        content.comesIn(
            Motion.Easing.glide.animation(0.34), from: CGSize(width: 6, height: 0), scale: 0.86, anchor: .trailing
        )
    }
}

/// A branch's name, which opens its menu and can be copied.
private struct BranchName: View {
    let composer: ComposerModel
    let side: BranchSide
    let branch: WorkBranch
    let color: Color
    let opens: Bool

    @State private var isHovered = false
    @State private var copied = 0
    @State private var isCopied = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            if opens {
                let what = side == .own ? "Switch working branch" : "Switch base branch"
                Press("\(what): \(branch.name)", radius: 5, hint: branch.name) {
                    composer.turnBranches(side)
                } content: { _ in
                    name
                }
            } else {
                name.help(branch.name)
            }
            if isHovered || isCopied {
                let title = isCopied ? "Copied" : "Copy \(branch.name)"
                Press(title, radius: 3, hint: title) {
                    copyToPasteboard(branch.name)
                    isCopied = true
                    copied += 1
                } content: { _ in
                    Icon(isCopied ? .check : .copy, 10, stroke: isCopied ? 2.2 : 1.85)
                        .foregroundStyle(isCopied ? look.high : look.low)
                        .padding(1)
                }
            }
        }
        .padding(.horizontal, 2)
        .background(box(5).fill(look.ink(opens && isHovered ? 0.04 : 0)))
        .modifier(AsWideAs(most: 320))
        .opacity(branch.isFaint ? 0.55 : 1)
        .hovers($isHovered)
        .task(id: copied) {
            guard isCopied, await rest(1.4) else { return }
            isCopied = false
        }
    }

    private var name: some View {
        Line(branch.short, Typography.Size.s11_5, .medium).foregroundStyle(color)
    }
}

// MARK: The menus

/// The branches to pick from (`git/branch-picker-menu.tsx`). It stands over the
/// names.
struct BranchMenuView: View {
    private static let tallest: CGFloat = 380
    private static let row: CGFloat = 30
    /// What is over the rows and under them, with the menu's own edge.
    private static let rest: CGFloat = 78.5
    private static let field: CGFloat = 10

    let composer: ComposerModel
    let menu: WorkBranchMenu

    @State private var troubleHeight: CGFloat = 0
    @Environment(\.look) private var look

    var body: some View {
        ComposerMenu(composer: composer) {
            Line(menu.title, Typography.Size.s11, .medium)
                .foregroundStyle(look.dim)
                .padding(EdgeInsets(top: 6, leading: 9, bottom: 5, trailing: 9))
            if let rows = menu.rows, !rows.isEmpty {
                let whole = CGFloat(rows.count) * Self.row
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(rows, id: \.name) { row in line(row) }
                    }
                }
                .frame(height: min(whole, room))
            } else {
                HStack(spacing: 6) {
                    if menu.rows == nil { Loader(size: 12, stroke: 2, color: look.low).fixedSize() }
                    Line(menu.rows == nil ? "Loading branches…" : menu.empty, Typography.Size.s12)
                }
                .foregroundStyle(look.low)
                .padding(.vertical, 12)
                .padding(.horizontal, 14)
            }
            look.ink(0.07).frame(height: 1).padding(.top, 4)
            foot.padding(.top, 4)
            if let why = menu.trouble {
                Paragraph(why, Typography.Size.s11)
                    .foregroundStyle(rgb(0xf87171, 0.92))
                    .padding(EdgeInsets(top: 6, leading: 10, bottom: 8, trailing: 10))
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { troubleHeight = $0 }
            }
        }
    }

    /// How high the rows can get.
    private var room: CGFloat {
        let trouble = menu.trouble == nil ? 0 : troubleHeight
        let field = composer.namesBase ? Self.field : 0
        return max(Self.row * 2, Self.tallest - Self.rest - trouble - field)
    }

    private func line(_ row: WorkBranchRow) -> some View {
        // The one that is on only closes the menu.
        let waits = menu.side == .own && !row.isCurrent ? menu.waits : nil
        return BranchLine(name: row.name, isCurrent: row.isCurrent, pull: row.pull) {
            // The others come from the base: nobody goes to it from here.
            if menu.side == .base || row.isCurrent {
                composer.close()
            } else {
                composer.act { $0.switchBranch(name: row.name) }
            }
        } icon: {
            if row.isComing {
                Loader(size: 11, stroke: 2, color: look.dim).fixedSize()
            } else {
                Icon(row.isBase ? .gitMerge : .gitBranch, 11)
            }
        }
        .disabled(menu.isBusy || waits != nil)
        .help(waits ?? "")
    }

    @ViewBuilder private var foot: some View {
        switch menu.side {
        case .own:
            BranchLine(name: menu.isCreating ? "Creating branch…" : "Create new branch") {
                composer.act { $0.createBranch() }
            } icon: {
                if menu.isCreating {
                    Loader(size: 11, stroke: 2, color: look.dim).fixedSize()
                } else {
                    Icon(.plus, 12, stroke: 2.2)
                }
            }
            .disabled(menu.isBusy || menu.waits != nil)
            .help(menu.waits ?? "")
        case .base:
            if composer.namesBase {
                BaseField(composer: composer, isBusy: menu.isBusy)
            } else {
                BranchLine(name: "Create new main branch") {
                    composer.nameBase()
                } icon: {
                    Icon(.plus, 13, stroke: 2.2)
                }
                .disabled(menu.isBusy)
            }
        }
    }
}

/// A line of the menu.
private struct BranchLine<Mark: View>: View {
    let name: String
    var isCurrent = false
    /// The open pull request from it.
    var pull: UInt64?
    let action: @MainActor () -> Void
    @ViewBuilder let icon: Mark

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Press(name, radius: 7, action: action) { isHovered in
            HStack(spacing: 9) {
                icon.foregroundStyle(look.dim)
                Line(name, Typography.Size.s12_5, isCurrent ? .medium : .regular)
                    .foregroundStyle(isHovered || isCurrent ? look.high : look.med)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if isCurrent { Icon(.check, 11).foregroundStyle(look.dim) }
                if let pull { badge(pull) }
            }
            .padding(.horizontal, 9)
            .frame(height: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
        }
        .opacity(isEnabled ? 1 : 0.5)
    }

    private func badge(_ number: UInt64) -> some View {
        HStack(spacing: 3) {
            Icon(.gitPullRequest, 9)
            Line("#\(number)", 10, .semibold)
        }
        .foregroundStyle(look.isDark ? rgb(0x4ade80) : rgb(0x1a7f37))
        .padding(.vertical, 2)
        .padding(.horizontal, 6)
        .background(box(4).fill(rgb(0x4ade80, 0.14)))
        .help("PR #\(number) · OPEN")
        .fixedSize()
    }
}

/// The field for the name of another base, with its button.
private struct BaseField: View {
    let composer: ComposerModel
    let isBusy: Bool

    @FocusState private var isInField: Bool
    @Environment(\.look) private var look

    var body: some View {
        @Bindable var composer = composer
        let canPin = !isBusy && !composer.newBase.allSatisfy(\.isWhitespace)
        HStack(spacing: 6) {
            BareField(hint: "e.g. release-v3", size: 12.5, isCode: true, text: $composer.newBase)
                .focused($isInField)
                .onSubmit { composer.pinBase() }
                .padding(.horizontal, 8)
                .frame(height: 28)
                .background(box(5).fill(look.ink(0.04)))
                .overlay(box(5).strokeBorder(look.ink(0.12), lineWidth: 1).allowsHitTesting(false))
            Press("Pin", radius: 5) {
                composer.pinBase()
            } content: { _ in
                HStack(spacing: 5) {
                    if isBusy { Loader(size: 11, stroke: 2, color: look.theme.color.surface.page).fixedSize() }
                    Line("Pin", Typography.Size.s11_5, .semibold)
                }
                .foregroundStyle(look.theme.color.surface.page)
                .padding(.horizontal, 11)
                .frame(height: 28)
                .background(box(5).fill(look.high))
            }
            .disabled(!canPin)
            .opacity(canPin ? 1 : 0.55)
            .fixedSize()
        }
        .padding(.vertical, 6)
        .padding(.horizontal, 8)
        .onAppear { isInField = true }
    }
}
