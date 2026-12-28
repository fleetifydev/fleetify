import FleetifyCore
import SwiftUI

/// The tour of the first launch (`onboarding/first-launch-tour.tsx`): it dims the
/// window but for the part that it speaks of, and says what that is for.
struct TourView: View {
    /// How far the light goes around a part, and the card is from that.
    nonisolated private static let around: CGFloat = 2
    nonisolated private static let apart: CGFloat = 14
    private static let radius: CGFloat = 7
    nonisolated static let width: CGFloat = 320
    /// How near the card comes to the window's edge.
    nonisolated private static let edge: CGFloat = 16
    /// How far over the middle of a part the card starts beside it.
    nonisolated private static let raised: CGFloat = 80

    let tour: TourModel
    let window: CGSize

    /// How high the card is, once it is laid out.
    @State private var height: CGFloat?
    /// It was seen somewhere, from where it moves on.
    @State private var isPlaced = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let place = tour.spots[tour.step.spot] {
                let hole = place.insetBy(dx: -Self.around, dy: -Self.around)
                Dimmed(hole: hole)
                    .fill(rgb(0x080808, 0x9e / 255), style: FillStyle(eoFill: true))
                ring
                    .frame(width: hole.width, height: hole.height)
                    .offset(x: hole.minX, y: hole.minY)
                    .animation(moves, value: hole)
                let placed = Placed(tour.step.spot, by: place, high: height ?? 0, in: window)
                TourCard(tour: tour)
                    .frame(width: Self.width)
                    .fixedSize(horizontal: false, vertical: true)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
                    .overlay(alignment: .topLeading) { arrow(placed) }
                    .offset(x: placed.at.x, y: placed.at.y)
                    .animation(moves, value: placed.at)
                    .opacity(height == nil ? 0 : 1)
            }
        }
        .frame(width: window.width, height: window.height, alignment: .topLeading)
        // What is under it isn't pressed.
        .contentShape(Rectangle())
        .onTapGesture {}
        .comesIn(Motion.Easing.ease.animation(0.25))
        .onChange(of: height) { Task { isPlaced = true } }
        .onChange(of: tour.spots[tour.step.spot] == nil, initial: true) { tour.leaveGone() }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel(tour.step.title)
    }

    private var moves: Animation? {
        isPlaced && !reduceMotion ? Motion.Easing.arrive.animation(0.28) : nil
    }

    /// The edge of the part that is lit.
    private var ring: some View {
        box(Self.radius)
            .strokeBorder(.white.opacity(0.25), lineWidth: 1)
            .background(
                box(Self.radius + 1).strokeBorder(look.theme.color.surface.secondary, lineWidth: 1).padding(-1)
            )
            .shadows([TokenShadow(.black.opacity(0.5), y: 12, blur: 36)], radius: Self.radius)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    /// The card's tip, which points at the part.
    private func arrow(_ placed: Placed) -> some View {
        let half: CGFloat = 8
        let (x, y): (CGFloat, CGFloat) =
            switch placed.side {
            case .left: (1, placed.tip + 1)
            case .right: (Self.width - 1, placed.tip + 1)
            case .top: (placed.tip + 1, 1)
            case .bottom: (placed.tip + 1, (height ?? 0) - 1)
            }
        // It covers the card's edge. Half of it is on the card, where nothing is.
        return Rectangle()
            .fill(look.theme.color.surface.card)
            .frame(width: half * 2.squareRoot(), height: half * 2.squareRoot())
            .rotationEffect(.degrees(45))
            .position(x: x, y: y)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    /// Where the card is, and which of its sides points at the part.
    private struct Placed {
        enum Side { case left, right, top, bottom }

        let at: CGPoint
        let side: Side
        /// How far along that side the tip is.
        let tip: CGFloat

        init(_ spot: TourSpot, by place: CGRect, high: CGFloat, in window: CGSize) {
            let apart = TourView.around + TourView.apart
            let (width, edge) = (TourView.width, TourView.edge)
            var at: CGPoint
            if spot == .composer {
                let above = place.minY - apart - high
                side = above < edge ? .top : .bottom
                at = CGPoint(x: place.midX - width / 2, y: above < edge ? place.maxY + apart : above)
            } else {
                let after = place.maxX + apart
                side = after + width > window.width - edge ? .right : .left
                at = CGPoint(x: side == .left ? after : place.minX - apart - width, y: place.midY - TourView.raised)
            }
            at.x = max(min(at.x, window.width - width - edge), edge)
            at.y = max(min(at.y, window.height - high - edge), edge)
            self.at = at
            tip =
                switch side {
                // Clear of the corners.
                case .left, .right: max(min(place.midY - at.y, high - 22), 14)
                case .top, .bottom: max(min(place.midX - at.x, width - 20), 20)
                }
        }
    }
}

/// All of the window but for a part of it.
private struct Dimmed: Shape {
    let hole: CGRect

    func path(in rect: CGRect) -> Path {
        var path = Path(rect)
        path.addRoundedRect(in: hole, cornerSize: CGSize(width: 7, height: 7), style: .circular)
        return path
    }
}

private struct TourCard: View {
    let tour: TourModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                let there = tour.there
                let nth = there.firstIndex(of: tour.at) ?? 0
                Line("\(nth + 1) / \(there.count)", 10.5, .semibold, spacing: 0.4 / 10.5)
                    .monospacedDigit()
                    .foregroundStyle(look.low)
                Spacer(minLength: 0)
                button("Skip tour", hint: "Skip tour", radius: 6) {
                    tour.close()
                } content: { isHovered in
                    Icon(.x, 13)
                        .foregroundStyle(isHovered ? look.high : look.low)
                        .frame(width: 22, height: 22)
                        .background(box(6).fill(isHovered ? look.theme.color.surface.secondary : .clear))
                }
            }
            .padding(.bottom, 10)
            Line(tour.step.title, 14.5, .semibold, leading: 1.35)
                .foregroundStyle(look.high)
                .padding(.bottom, 6)
                .accessibilityAddTraits(.isHeader)
            Paragraph(tour.step.body, 12.5, leading: 1.55).foregroundStyle(look.med).padding(.bottom, 14)
            HStack(spacing: 6) {
                dots
                Spacer(minLength: 0)
                back
                next
            }
        }
        .padding(17)
        .background(box(12).fill(look.theme.color.surface.card))
        .overlay(box(12).strokeBorder(look.line, lineWidth: 1).allowsHitTesting(false))
        .shadows(
            [
                TokenShadow(.black.opacity(0.55), y: 18, blur: 48),
                TokenShadow(.black.opacity(0.35), y: 2, blur: 6),
            ],
            radius: 12
        )
    }

    private func button(
        _ name: String, hint: String, radius: CGFloat, action: @escaping @MainActor () -> Void,
        @ViewBuilder content: @escaping (Bool) -> some View
    ) -> some View {
        Press(name, radius: radius, ring: .own, hint: hint, action: action) { isHovered in
            content(isHovered).moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .fixedSize()
    }

    private var dots: some View {
        HStack(spacing: 4) {
            ForEach(tour.there, id: \.self) { nth in
                let isHere = nth == tour.at
                box(3)
                    .fill(isHere ? look.high : look.line)
                    .frame(width: isHere ? 16 : 5, height: 5)
                    .moves(Motion.Easing.ease.animation(0.18), with: isHere)
            }
        }
        .accessibilityHidden(true)
    }

    private var back: some View {
        let isFirst = tour.before == nil
        return button("Back", hint: "Back (←)", radius: 7) {
            tour.go(forward: false)
        } content: { isHovered in
            HStack(spacing: 5) {
                Icon(.arrowLeft, 12)
                Line("Back", 12.5, .medium)
            }
            .foregroundStyle(isFirst ? look.dim : isHovered ? look.high : look.med)
            .padding(.vertical, 7)
            .padding(.horizontal, 11)
            .background(box(7).fill(isHovered ? look.theme.color.surface.secondary : .clear))
            .overlay(box(7).strokeBorder(look.line, lineWidth: 1))
        }
        .disabled(isFirst)
    }

    private var next: some View {
        let isLast = tour.after == nil
        return button(
            isLast ? "Got it" : "Next", hint: isLast ? "Finish (Return)" : "Next (Return / →)", radius: 7
        ) {
            tour.go(forward: true)
        } content: { isHovered in
            HStack(spacing: 6) {
                Line(isLast ? "Got it" : "Next", 12.5, .semibold)
                if !isLast { Icon(.arrowRight, 12) }
            }
            .foregroundStyle(.white)
            .padding(.vertical, 6)
            .padding(.horizontal, 12)
            .background(box(7).fill(rgb(isHovered ? 0x3f3f46 : 0x52525b)))
        }
    }
}
