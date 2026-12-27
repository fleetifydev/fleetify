import FleetifyCore
import SwiftUI

/// The line under the field: what the next message runs with, and the branches
/// the session works on (`git/branch-strip.tsx`).
struct Tray: View {
    let app: AppModel
    let composer: ComposerModel
    /// How wide the composer is.
    let width: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            // What the agents on the map run with is on their cards.
            if composer.state.onMap?.hasTarget != true { RunsWith(composer: composer) }
            if let place = composer.state.place {
                BranchStrip(app: app, composer: composer, place: place, width: width)
            } else {
                Spacer(minLength: 0)
            }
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
                if let limits = state.limits {
                    dot
                    UsageRing(limits: limits, size: 11)
                    words("\(limits.peak)%")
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
        // Elsewhere it only goes with its composer, which may be drawn anew by then.
        .onDisappear { if composer.isOnMap { composer.runsWithFrame = .zero } }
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

/// How much of the tightest limit is used, as a ring.
struct UsageRing: View {
    let limits: Limits
    let size: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        // On a grid of 16 its middle is 6 from the centre and 2.2 wide.
        let grid = size / 16
        ZStack {
            Circle().stroke(look.ink(0.16), style: StrokeStyle(lineWidth: 2.2 * grid))
            Circle()
                .trim(from: 0, to: CGFloat(min(limits.peak, 100)) / 100)
                .stroke(color, style: StrokeStyle(lineWidth: 2.2 * grid, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .padding(2 * grid)
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private var color: Color { limits.level.warning ?? look.med }
}

extension LimitLevel {
    /// What warns of a limit that is near.
    var warning: Color? {
        switch self {
        case .short: rgb(0xec6868)
        case .near: rgb(0xe2ac48)
        case .fine: nil
        }
    }
}
