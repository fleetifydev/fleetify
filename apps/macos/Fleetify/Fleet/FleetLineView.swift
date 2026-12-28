import FleetifyCore
import SwiftUI

/// `cubic-bezier(.2,.8,.2,1)`
private let rise = TokenCurve(x1: 0.2, y1: 0.8, x2: 0.2, y2: 1)

/// What Fleet does or said last, in one line after its name (`FleetLine`). It
/// opens the last exchange over it: while the pointer is there, or until it is
/// pressed again.
struct FleetLineView: View {
    let map: FleetMapModel
    /// How large the window is.
    let window: CGSize

    var body: some View {
        let talk = map.talk
        if let onMap = talk.composer.state.onMap {
            let isOpen = talk.peek != nil
            Group {
                if talk.hasWord {
                    let title = "The last reply (click to keep it open)"
                    Press(title, radius: 6, hint: isOpen ? nil : title) {
                        talk.turnPeek()
                    } content: { isHovered in
                        SaysRow(says: onMap.line, hasWord: true, isLit: isOpen || isHovered)
                    }
                    .onHover { talk.hovered($0) }
                    .onDisappear { talk.closePeek() }
                } else {
                    SaysRow(says: onMap.line, hasWord: false, isLit: false)
                }
            }
            .overlay(alignment: .top) {
                Color.clear
                    .frame(height: 0)
                    .overlay(alignment: .bottomLeading) {
                        if isOpen, talk.hasWord {
                            LastExchange(map: map, last: onMap.last, window: window)
                                .offset(x: -6)
                        }
                    }
            }
            .padding(.leading, 6)
        }
    }
}

private struct SaysRow: View {
    let says: FleetSays
    /// Something was said by now.
    let hasWord: Bool
    let isLit: Bool

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            line.frame(maxWidth: .infinity, alignment: .leading)
            if case .said(_, _, hasMore: true) = says {
                Line("more", 10.5)
                    .foregroundStyle(look.ghost)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .overlay { Capsule().strokeBorder(look.line, lineWidth: 1) }
            }
        }
        .foregroundStyle(isLit ? look.high : hasWord ? look.med : look.dim)
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
        .background(box(6).fill(look.srf2.opacity(isLit ? 1 : 0)))
        .moves(Motion.Easing.ease.animation(0.15), with: isLit)
    }

    @ViewBuilder private var line: some View {
        switch says {
        case .idle(let text): Line(text, 12).foregroundStyle(look.ghost)
        case .live(let text): live(text)
        case .thinks(let text): Line(text, 12).foregroundStyle(look.dim).modifier(Breathes())
        case .said(let id, let text, _):
            Line(text, 12)
                .comesIn(rise.animation(0.5), from: CGSize(width: 0, height: 5))
                .id(id)
        }
    }

    /// Its newest words stay in view, and its start fades out.
    private func live(_ text: String) -> some View {
        HStack(spacing: 3) {
            Line(text, 12).fixedSize()
            Caret()
        }
        .foregroundStyle(look.high)
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .trailing)
        .clipped()
        .mask {
            HStack(spacing: 0) {
                LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: .trailing).frame(width: 36)
                Color.black
            }
        }
    }
}

/// Where the answer is being written.
private struct Caret: View {
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.5)) { time in
            let half = Int(time.date.timeIntervalSinceReferenceDate * 2)
            box(1)
                .fill(look.high)
                .frame(width: 5, height: 11)
                .opacity(reduceMotion || half.isMultiple(of: 2) ? 1 : 0)
        }
        .accessibilityHidden(true)
    }
}

/// Fades to a third and back, for as long as something goes on.
private struct Breathes: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        if reduceMotion {
            content
        } else {
            content.phaseAnimator([1, 0.35]) { content, opacity in
                content.opacity(opacity)
            } animation: { _ in
                Motion.Easing.easeInOut.animation(0.8)
            }
        }
    }
}

/// What the user wrote last, and what Fleet answered.
private struct LastExchange: View {
    let map: FleetMapModel
    let last: FleetLast
    let window: CGSize

    private static let beside: CGFloat = 16
    private static let zoom: CGFloat = 0.92

    @Environment(\.look) private var look
    @Environment(\.chatType) private var type

    var body: some View {
        let width = min(640, window.width * 0.7)
        VStack(spacing: 0) {
            AtMost(height: min(window.height * 0.52, 460)) {
                VStack(alignment: .leading, spacing: 10) {
                    if let asked = last.asked { own(asked, within: 0.8 * (width - 2 * Self.beside)) }
                    answer
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 14)
                .padding(.horizontal, Self.beside)
                .padding(.bottom, 6)
            }
            foot
        }
        .frame(width: width)
        .background(box(14).fill(look.theme.color.surface.page))
        .shadows(
            [TokenShadow(.black.opacity(0.45), y: 18, blur: 48, spread: -12), TokenShadow(look.line, spread: 1)],
            radius: 14
        )
        // The pointer can cross the gap to the line.
        .padding(.bottom, 16)
        .contentShape(Rectangle())
        .onHover { map.talk.hovered($0) }
        .pointer(.arrow)
        .liesOver(map, as: .peek)
        .fixedSize(horizontal: false, vertical: true)
        .comesIn(rise.animation(0.22), from: CGSize(width: 0, height: 6))
    }

    private func own(_ text: String, within room: CGFloat) -> some View {
        let shape = UnevenRoundedRectangle(
            topLeadingRadius: 12, bottomLeadingRadius: 12, bottomTrailingRadius: 4, topTrailingRadius: 12,
            style: .continuous
        )
        return Paragraph(text, 12.5, leading: 1.45)
            .foregroundStyle(look.high)
            .padding(.horizontal, 11)
            .padding(.vertical, 6)
            .background(shape.fill(look.srf2))
            .modifier(AsWideAs(most: room))
            .frame(maxWidth: .infinity, alignment: .trailing)
    }

    @ViewBuilder private var answer: some View {
        if let working = last.working {
            Zoomed(scale: Self.zoom) {
                let working = Flow(top: 8, bottom: 8) { WorkingView(now: working) }
                Whole(flows: Pieces(last.live, look, type).flows + [working])
                    .environment(map.talk.chat)
                    .scaleEffect(Self.zoom, anchor: .topLeading)
            }
        } else if last.texts.isEmpty, last.isWaiting {
            Line("Thinking…", 12).foregroundStyle(look.dim).modifier(Breathes())
        } else {
            Zoomed(scale: Self.zoom) {
                Whole(flows: last.texts.map { markdown($0, look, isKept: !last.isWaiting) })
                    .scaleEffect(Self.zoom, anchor: .topLeading)
            }
        }
    }

    private var foot: some View {
        Press("The whole conversation", radius: 0) {
            map.talk.closePeek()
            map.dive(into: .fleet)
        } content: { isHovered in
            HStack(spacing: 6) {
                Spacer(minLength: 0)
                Line("The whole conversation", 11.5)
                Text(verbatim: "↵").font(.system(size: 10, weight: .semibold))
            }
            .foregroundStyle(isHovered ? look.high : look.dim)
            .padding(.top, 8)
            .padding(.horizontal, 14)
            .padding(.bottom, 10)
            .overlay(alignment: .top) { look.line.frame(height: 1) }
        }
    }
}

/// CSS's `zoom` for what is drawn `scale` times as large as it is laid out.
private struct Zoomed: Layout {
    let scale: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let size = subviews.first?.sizeThatFits(larger(proposal)) ?? .zero
        return CGSize(width: size.width * scale, height: size.height * scale)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        let room = ProposedViewSize(width: bounds.width, height: nil)
        subviews.first?.place(at: bounds.origin, proposal: larger(room))
    }

    private func larger(_ proposal: ProposedViewSize) -> ProposedViewSize {
        ProposedViewSize(width: proposal.width.map { $0 / scale }, height: proposal.height.map { $0 / scale })
    }
}
