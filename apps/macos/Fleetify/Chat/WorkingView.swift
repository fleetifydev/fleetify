import FleetifyCore
import SwiftUI

/// The line under an answer that is being written: what the agent does, for how
/// long, and what it thinks once it is pressed (`message/streaming-message.tsx`).
struct WorkingView: View {
    let now: WorkingLine

    private static let takes = 0.26

    @State private var isOpen = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if now.thinks == nil {
                line
            } else {
                let name = isOpen ? "Hide reasoning" : "Show reasoning"
                Press(name, radius: 5, hint: name) { isOpen.toggle() } content: { _ in line }
            }
            Unfold(isOpen: isOpen && now.thinks != nil, height: Motion.Easing.ease.animation(0.25)) {
                AtMost(height: 200) {
                    RichText(
                        content: RichContent(
                            now.thinks ?? "", Typography.Size.s12_5,
                            TextLook(color: look.dim, isItalic: true), leading: 1.65
                        )
                    )
                }
                .padding(.leading, 13)
                .overlay(alignment: .leading) { Rectangle().fill(look.line).frame(width: 2) }
                .padding(.leading, 2)
                .padding(.top, 7)
            }
        }
        .frame(maxWidth: 640, alignment: .leading)
    }

    private var line: some View {
        HStack(spacing: 7) {
            GlowingMark(size: 13).foregroundStyle(look.high)
            // Each word comes in anew.
            LitLine(now.says, Typography.Size.s13, .medium, spacing: -0.006)
                .frame(maxWidth: 460, alignment: .leading)
                .fixedSize(horizontal: true, vertical: false)
                .comesIn(Motion.Easing.arrive.animation(Self.takes), from: CGSize(width: 0, height: 2))
                .id(now.says)
            if now.thinks != nil {
                Turning(isOpen: isOpen, 11, Motion.Easing.ease.animation(0.15)).foregroundStyle(look.ghost)
            }
            TimelineView(.periodic(from: .now, by: 1)) { time in
                let passed = now.since.flatMap { since in
                    workingFor(since: since, now: Int64(time.date.timeIntervalSince1970 * 1000))
                }
                let facts = [now.steps, passed].compactMap { $0 }
                if !facts.isEmpty {
                    Line(facts.joined(separator: " · "), Typography.Size.s12).foregroundStyle(look.dim)
                }
            }
        }
    }
}
