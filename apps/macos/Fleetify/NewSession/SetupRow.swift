import FleetifyCore
import SwiftUI

/// What a new session is going to be, over its composer
/// (`chat/session-toolbar.tsx`): where it works, on which branch, and what it
/// goes on with.
struct SetupRow: View {
    let app: AppModel
    let composer: ComposerModel
    let draft: DraftModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        Wrapped(gap: 6) {
            source
            folder
            if let chip = draft.state.container { ContainerChipView(composer: composer, draft: draft, chip: chip) }
            if draft.state.serverId == nil {
                BranchChip(app: app, composer: composer, draft: draft, window: window)
                    .zIndex(composer.open == .branches ? 1 : 0)
            }
            HistoryChip(composer: composer, draft: draft, window: window)
                .zIndex(composer.open == .history ? 1 : 0)
            Chip("Add another folder", hint: "Add another folder") {
                draft.askForFolder()
            } content: {
                Icon(.plus, 11).foregroundStyle(look.dim)
            }
        }
    }

    private var source: some View {
        let (icon, name): (Glyph, String) =
            switch draft.state.source {
            case .local: (.monitor, "Local")
            case .git: (.github, "Git")
            case .remote: (.server, "Remote")
            case .container: (.box, "Container")
            }
        let isOpen = composer.open == .source
        return Chip(name, isOpen: isOpen, hasArrow: true) {
            draft.turn(.source)
        } content: {
            Icon(icon, 11).foregroundStyle(look.dim)
            Words(name, SetupText.size, .medium)
        }
        .setupMenu(.source, width: 340, in: composer, window: window) {
            SourceMenu(app: app, composer: composer, draft: draft, highest: $0)
        }
        // Over the card with the last folder.
        .zIndex(isOpen ? 1 : 0)
    }

    @ViewBuilder private var folder: some View {
        let state = draft.state
        let isFromMenu = state.source != .local
        let hint =
            switch state.source {
            case .git: "Select repo"
            case .remote: "Pick remote folder"
            case .local, .container: "Pick folder"
            }
        let name = state.place ?? hint
        let icon: Glyph =
            switch state.source {
            case .git: .github
            case .remote where state.place != nil: .server
            case .container: .box
            default: .folderOpen
            }
        Chip(name) {
            if isFromMenu { draft.show(.source) } else { draft.askForFolder() }
        } content: {
            Icon(icon, 11).foregroundStyle(look.dim)
            Words(name, SetupText.size, .medium).foregroundStyle(state.place == nil ? look.dim : look.high)
        }
        .overlay(alignment: .bottomLeading) {
            if state.place == nil, !isFromMenu, let last = state.lastFolder {
                LastFolder(folder: last) { draft.work(in: last.path) }
                    .fixedSize()
                    .offset(y: -30)
            }
        }
    }
}

/// The folder the user worked in last, to work in it again.
private struct LastFolder: View {
    let folder: DraftFolder
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("Last folder: \(folder.name)", radius: 8, ring: .own, hint: folder.path, action: action) { isHovered in
            HStack(spacing: 7) {
                Icon(.folderOpen, 12).foregroundStyle(look.dim)
                VStack(alignment: .leading, spacing: 0) {
                    Line("Last folder", 10, spacing: 0.03).foregroundStyle(look.dim)
                    Line(folder.name, 12).foregroundStyle(look.high)
                }
            }
            .padding(.vertical, 6)
            .padding(.horizontal, 10)
            .background(
                (isHovered ? look.srf2 : look.srf).moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            )
            .onCard(radius: 8, .clear, line: look.line)
        }
        .modifier(AsWideAs(most: 280))
    }
}

/// The branch it starts from, and whether it gets a worktree of its own.
private struct BranchChip: View {
    let app: AppModel
    let composer: ComposerModel
    let draft: DraftModel
    let window: CGFloat

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        let state = draft.state
        let isOpen = composer.open == .branches
        let wash = isOpen ? 0.1 : isHovered && state.worktree.isEnabled ? 0.06 : 0
        HStack(spacing: 0) {
            branch(state.branch, isOpen: isOpen)
            Rectangle().fill(look.ink(0.12)).frame(width: 1)
            worktree(state.worktree, isOn: state.hasWorktree)
        }
        .frame(height: 22)
        .padding(1)
        .background(box(6).fill(look.ink(wash)).moves(Motion.Easing.ease.animation(0.12), with: wash))
        .hovers($isHovered)
        .setupMenu(.branches, width: 300, in: composer, window: window) { _ in
            BranchMenu(app: app, draft: draft)
        }
    }

    private func branch(_ chip: DraftChip, isOpen: Bool) -> some View {
        Press(chip.name, radius: 5, hint: isOpen ? nil : chip.title) {
            draft.turn(.branches)
        } content: { _ in
            HStack(spacing: 5) {
                Icon(.gitBranch, 11)
                Words(chip.name, SetupText.size, .medium).modifier(AsWideAs(most: 140))
            }
            .foregroundStyle(chip.isEnabled ? look.high : look.dim)
            .padding(.leading, 8)
            .padding(.trailing, 10)
            .frame(maxHeight: .infinity)
        }
        .disabled(!chip.isEnabled)
        .opacity(chip.isEnabled ? 1 : 0.5)
    }

    private func worktree(_ chip: DraftChip, isOn: Bool) -> some View {
        Press(chip.name, radius: 5, hint: chip.title) {
            draft.act { $0.useWorktree(yes: !isOn) }
        } content: { _ in
            HStack(spacing: 5) {
                box(3)
                    .fill(look.high.opacity(isOn ? 1 : 0))
                    .overlay(box(3).strokeBorder(isOn ? look.high : look.dim, lineWidth: 1.5))
                    .frame(width: 11, height: 11)
                    .moves(Motion.Easing.ease.animation(0.12), with: isOn)
                    .overlay {
                        if isOn { Icon(.check, 8, stroke: 3.5).foregroundStyle(look.theme.color.surface.card) }
                    }
                Words(chip.name, SetupText.size, .medium)
                    .foregroundStyle(chip.isEnabled && isOn ? look.high : look.dim)
            }
            .padding(.horizontal, 9)
            .frame(maxHeight: .infinity)
        }
        .disabled(!chip.isEnabled)
        .opacity(chip.isEnabled ? 1 : 0.5)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// The conversation it goes on with, if there is one.
private struct HistoryChip: View {
    let composer: ComposerModel
    let draft: DraftModel
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let state = draft.state
        let isOpen = composer.open == .history
        Chip(
            "History", hint: isOpen ? nil : state.history.title, isOpen: isOpen || state.resumed != nil,
            isEnabled: state.history.isEnabled
        ) {
            draft.turn(.history)
        } content: {
            if let resumed = state.resumed {
                Circle().fill(rgb(0x4ade80)).frame(width: 6, height: 6)
                Words(resumed, SetupText.size, .medium).modifier(AsWideAs(most: 160))
            } else {
                Icon(.history, 11).foregroundStyle(state.conversations > 0 ? look.high : look.dim)
                Words("History", SetupText.size, .medium)
                    .foregroundStyle(state.history.isEnabled ? look.high : look.dim)
                if state.conversations > 0 {
                    Words(String(state.conversations), 10.5, .semibold)
                        .monospacedDigit()
                        .foregroundStyle(look.dim)
                        .padding(.leading, 1)
                }
            }
        }
        .setupMenu(.history, width: 440, in: composer, window: window) {
            HistoryMenu(draft: draft, highest: $0)
        }
    }
}
