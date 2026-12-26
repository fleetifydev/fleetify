import FleetifyCore
import SwiftUI

/// What opens from the mark before the field (`PresenceCard` in
/// `chat/presence.tsx`): the agent, what it did in this chat, how often the user
/// was here lately, and what to ask next.
struct PresenceCardView: View {
    let composer: ComposerModel
    let card: PresenceCard
    let lately: PresenceCardLately
    /// How high the window is.
    let window: CGFloat

    private static let width: CGFloat = 300

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        AtMost(height: max(0, min(640, window - 160) - 2)) {
            VStack(alignment: .leading, spacing: 0) {
                who
                section { days }
                section {
                    heading(card.folder.map { "This session · \($0)" } ?? "This session")
                    tiles
                }
                if !card.work.touched.isEmpty { touched }
                if !card.work.recent.isEmpty { recent }
                section { ideas }
            }
        }
        .composerFloat(width: Self.width)
        .isOpen(in: composer)
        .comesIn(Motion.Easing.glide.animation(0.28), from: CGSize(width: 0, height: 6))
        .padding(.bottom, 8)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("The agent")
    }

    private var who: some View {
        let presence = composer.state.presence
        return HStack(spacing: 11) {
            PresenceMark(
                composer: nil,
                presence: presence,
                color: presence == .asks ? rgb(0xe2ac48) : look.med,
                isStill: reduceMotion,
                size: 22
            )
            .frame(width: 36, height: 36)
            .background(box(10).fill(look.ink(0.06)))
            VStack(alignment: .leading, spacing: 1) {
                Line(composer.choices.model, 13.5, .medium).foregroundStyle(look.high)
                Line(card.says, Typography.Size.s12).foregroundStyle(look.dim)
            }
            Spacer(minLength: 0)
        }
        .padding(EdgeInsets(top: 12, leading: 12, bottom: 10, trailing: 12))
    }

    private var days: some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 8) {
                Circle()
                    .fill(rgb(0xe2ac48))
                    .frame(width: 6, height: 6)
                    .background(Circle().fill(rgb(0xe2ac48, 0.16)).padding(-3))
                Line(card.milestone, Typography.Size.s13).foregroundStyle(look.high)
            }
            HStack(spacing: 3) {
                ForEach(Array(lately.days.enumerated()), id: \.offset) { nth, level in
                    CardDay(level: Int(level), isToday: nth == lately.days.count - 1)
                        .cardPart(after: 0.018 * Double(nth), takes: 0.45, from: 0, isGrowing: true)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Your last 14 days")
            week
        }
    }

    private var week: some View {
        HStack(spacing: 0) {
            Line("This week:\u{a0}", Typography.Size.s12)
            strong(lately.sessions)
            counted(lately.sessions, "session")
            if lately.projects > 0 {
                Line("\u{a0}in\u{a0}", Typography.Size.s12)
                strong(lately.projects)
                counted(lately.projects, "project")
            }
            if lately.prompts > 0 {
                Line("\u{a0}·\u{a0}", Typography.Size.s12)
                strong(lately.prompts)
                Line("\u{a0}prompts", Typography.Size.s12)
            }
        }
        .foregroundStyle(look.dim)
    }

    private func strong(_ count: UInt32) -> some View {
        Line("\(count)", Typography.Size.s12, .medium).monospacedDigit().foregroundStyle(look.med)
    }

    private func counted(_ count: UInt32, _ what: String) -> some View {
        Line("\u{a0}\(what)\(count == 1 ? "" : "s")", Typography.Size.s12)
    }

    /// Three in a row, each row as high as its highest.
    private var tiles: some View {
        let tiles = card.work.tiles
        return VStack(spacing: 4) {
            ForEach(Array(stride(from: 0, to: tiles.count, by: 3)), id: \.self) { first in
                HStack(spacing: 4) {
                    ForEach(first ..< first + 3, id: \.self) { nth in
                        if nth < tiles.count {
                            CardTile(tile: tiles[nth])
                                .cardPart(after: 0.04 + 0.025 * Double(nth))
                        } else {
                            Color.clear.frame(height: 0).frame(maxWidth: .infinity)
                        }
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var touched: some View {
        section {
            heading("Most touched")
            ForEach(card.work.touched, id: \.file) { touched in
                HStack(spacing: 8) {
                    Line(touched.file, Typography.Size.s12_5).foregroundStyle(look.low)
                    Spacer(minLength: 0)
                    Line("\(touched.times)×", Typography.Size.s11_5)
                        .monospacedDigit()
                        .fixedSize()
                        .foregroundStyle(look.dim)
                }
                .frame(minHeight: 22)
            }
        }
    }

    private var recent: some View {
        section {
            heading("Lately")
            ForEach(Array(card.work.recent.enumerated()), id: \.offset) { nth, did in
                HStack(spacing: 8) {
                    Icon(named: did.icon, 13, stroke: 1.8).foregroundStyle(look.dim)
                    Line(did.line, Typography.Size.s12_5).foregroundStyle(look.low)
                }
                .frame(minHeight: 24)
                .cardPart(after: 0.06 + 0.045 * Double(nth))
            }
        }
    }

    private var ideas: some View {
        Wrapped(gap: 6) {
            ForEach(Array(card.work.ideas.enumerated()), id: \.element) { nth, idea in
                Press(idea, radius: 7, ring: .soft) {
                    composer.ask(idea)
                } content: { isHovered in
                    Paragraph(idea, Typography.Size.s12)
                        .multilineTextAlignment(.center)
                        .foregroundStyle(isHovered ? look.high : look.med)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 3)
                        .frame(minHeight: 26)
                        .background(box(7).fill(look.ink(isHovered ? 0.1 : 0.06)))
                        .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
                }
                .cardPart(after: 0.1 + 0.05 * Double(nth))
            }
        }
    }

    private func heading(_ name: String) -> some View {
        Line(name, Typography.Size.s11).foregroundStyle(look.dim).padding(.bottom, 6)
    }

    private func section(@ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 0) { content() }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(EdgeInsets(top: 11, leading: 12, bottom: 10, trailing: 12))
            .overlay(alignment: .top) { Rectangle().fill(look.ink(0.07)).frame(height: 1) }
    }
}

/// How much went on in a day.
private struct CardDay: View {
    let level: Int
    let isToday: Bool

    @Environment(\.look) private var look

    var body: some View {
        let strengths = [0.06, 0.16, 0.3, 0.5, 0.75]
        box(3)
            .fill(look.ink(strengths[min(max(level, 0), 4)]))
            .frame(height: 16)
            .frame(maxWidth: .infinity)
            .background { if isToday { box(4).stroke(look.ink(0.3), lineWidth: 1).padding(-0.5) } }
    }
}

/// A number of the chat, with what belongs to it.
private struct CardTile: View {
    let tile: PresenceCardTile

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line(tile.name, 10.5).foregroundStyle(look.dim)
            Line(tile.value, Typography.Size.s15, .medium, spacing: -0.01)
                .monospacedDigit()
                .foregroundStyle(look.high)
                .padding(.top, 2)
            if let more = tile.more {
                Line(more, 10.5)
                    .monospacedDigit()
                    .foregroundStyle(tile.isBad ? rgb(0xec7878) : look.dim)
                    .padding(.top, 1)
            }
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(box(8).fill(look.ink(0.035)))
    }
}

private extension View {
    /// Lets a part of the card come in a little after what is above it.
    func cardPart(after: Double, takes: Double = 0.3, from below: CGFloat = 4, isGrowing: Bool = false) -> some View {
        modifier(CardPart(after: after, takes: takes, below: below, isGrowing: isGrowing))
    }
}

private struct CardPart: ViewModifier {
    let after: Double
    let takes: Double
    let below: CGFloat
    /// It grows from its lower edge.
    let isGrowing: Bool

    @State private var isHere = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let isThere = isHere || reduceMotion
        content
            .opacity(isThere ? 1 : 0)
            .offset(y: isThere ? 0 : below)
            .scaleEffect(x: 1, y: isThere || !isGrowing ? 1 : 0.3, anchor: .bottom)
            .animation(reduceMotion ? nil : Motion.Easing.glide.animation(takes).delay(after), value: isHere)
            .onAppear { isHere = true }
    }
}
