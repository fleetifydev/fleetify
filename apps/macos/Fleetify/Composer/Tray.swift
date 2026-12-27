import FleetifyCore
import SwiftUI

/// The line under the field: what the next message runs with, and the branches
/// the session works on (`git/branch-strip.tsx`).
struct Tray: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            // What the agents on the map run with is on their cards.
            if composer.state.onMap?.hasTarget != true { RunsWith(composer: composer) }
            if let place = composer.state.place { Branches(place: place) } else { Spacer(minLength: 0) }
        }
        .padding(.leading, 12)
        .padding(.trailing, 10)
        .frame(height: 31)
        .padding(.top, 1)
        .overlay(alignment: .top) {
            Rectangle().fill(look.theme.color.border.control).frame(height: 1)
        }
    }
}

/// The button that says what runs the next message.
private struct RunsWith: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        let title = "Model, effort, permissions and usage"
        let isOpen = composer.open == .run
        // With the panel open, its name would lie over it.
        Press(title, radius: 6, hint: isOpen ? nil : title) {
            composer.turn(.run)
        } content: { isHovered in
            let (choices, state) = (composer.choices, composer.state)
            HStack(spacing: 5) {
                words(choices.model).foregroundStyle(isHovered ? look.high : look.med)
                words(choices.effort)
                if !composer.isOnMap, let mode = choices.mode {
                    dot
                    words(mode.word)
                }
                if state.contextPercent > 0 {
                    dot
                    UsageRing(percent: state.contextPercent, size: 11)
                    words("\(state.contextPercent)%")
                }
            }
            .foregroundStyle(isHovered ? look.low : look.dim)
            .padding(.horizontal, 6)
            .frame(height: 24)
            .background(box(6).fill(look.ink(isHovered ? 0.04 : 0)))
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
        .fixedSize()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
            composer.runsWithFrame = $0
        }
        .onDisappear { composer.runsWithFrame = .zero }
        .modifier(OpensRun(composer: composer))
        .padding(.leading, -6)
    }

    private func words(_ text: String) -> Line { Line(text, Typography.Size.s12) }

    private var dot: some View { words("·").opacity(0.5) }
}

/// Under Fleet's map the panel stands by the button over the line.
private struct OpensRun: ViewModifier {
    let composer: ComposerModel

    func body(content: Content) -> some View {
        if composer.isOnMap { content } else { content.opens(.run, in: composer) }
    }
}

/// How full the context is, as a ring.
struct UsageRing: View {
    let percent: UInt64
    let size: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        // On a grid of 16 its middle is 6 from the centre and 2.2 wide.
        let grid = size / 16
        ZStack {
            Circle().stroke(look.ink(0.16), style: StrokeStyle(lineWidth: 2.2 * grid))
            Circle()
                .trim(from: 0, to: CGFloat(min(percent, 100)) / 100)
                .stroke(color, style: StrokeStyle(lineWidth: 2.2 * grid, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .padding(2 * grid)
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private var color: Color { usageColor(percent) ?? look.med }
}

/// What warns of a context that is nearly full.
func usageColor(_ percent: UInt64) -> Color? {
    switch percent {
    case 90...: rgb(0xec6868)
    case 70...: rgb(0xe2ac48)
    default: nil
    }
}

private struct Branches: View {
    let place: WorkPlace

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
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
            Icon(.gitBranch, 12, stroke: 1.85).opacity(0.55)
            HStack(spacing: 4) {
                if let own = place.own {
                    BranchName(branch: own, color: look.low)
                    Icon(.arrowRight, 10, stroke: 1.75).foregroundStyle(look.ghost).opacity(0.35)
                }
                BranchName(branch: place.base, color: look.dim)
            }
            .padding(.horizontal, 2)
            Spacer(minLength: 0)
        }
        .foregroundStyle(look.dim)
        .frame(minHeight: 24)
        .padding(.leading, 11)
        .overlay(alignment: .leading) { Rectangle().fill(look.ink(0.08)).frame(width: 1, height: 24) }
    }
}

/// A branch's name, which can be copied.
private struct BranchName: View {
    let branch: WorkBranch
    let color: Color

    @State private var isHovered = false
    @State private var copied = 0
    @State private var isCopied = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            Line(branch.short, Typography.Size.s11_5, .medium).foregroundStyle(color)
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
        .modifier(AsWideAs(most: 320))
        .opacity(branch.isFaint ? 0.55 : 1)
        .hovers($isHovered)
        .help(branch.name)
        .task(id: copied) {
            guard isCopied, await rest(1.4) else { return }
            isCopied = false
        }
    }
}
