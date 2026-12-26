import FleetifyCore
import SwiftUI

/// The agents and providers to pick from (`ProvidersWidget`).
struct SetUpPicker: View {
    /// How much of the window's height the list takes.
    private static let part: CGFloat = 0.46

    let setUp: SetUpModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let count = setUp.ticked.count
        SetUpPanel {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    section(.installed)
                    section(.installable)
                    section(.api)
                }
                .padding(EdgeInsets(top: 4, leading: 8, bottom: 8, trailing: 8))
            }
            .frame(height: (window * Self.part).rounded())
            SetUpFoot {
                Line(count == 0 ? "None selected" : "\(count) selected", 11)
                    .foregroundStyle(look.theme.color.text.pageTertiary)
                Spacer(minLength: 0)
                SetUpButton(
                    name: "Continue",
                    shape: SetUpButton.Shape(height: 26, beside: 11, radius: 5, gap: 5, size: 11.5), arrow: 10
                ) { setUp.pick() }
                .disabled(count == 0)
            }
        }
    }

    @ViewBuilder private func section(_ section: SetUpSection) -> some View {
        let offers = Array(setUp.chat.offers.enumerated()).filter { $0.element.section == section }
        if !offers.isEmpty {
            HStack(spacing: 7) {
                Icon(section.icon, 11, stroke: 2.4)
                Line(section.title, 9.5, .semibold, spacing: 0.08)
                Line("\(offers.count)", 10.5, .medium)
                Spacer(minLength: 0)
                if section == .installed {
                    Press("Select all installed", radius: 2, ring: .own) {
                        setUp.tickInstalled()
                    } content: { _ in
                        Line("Select all", 11, .medium).foregroundStyle(look.theme.color.text.pageSecondary)
                    }
                    .fixedSize()
                }
            }
            .foregroundStyle(look.theme.color.text.pageTertiary)
            .padding(EdgeInsets(top: 12, leading: 8, bottom: 6, trailing: 8))
            ForEach(offers, id: \.element.id) { nth, offer in
                OfferRow(offer: offer, isTicked: setUp.ticked.contains(offer.id)) { setUp.turn(offer.id) }
                    .comesIn(
                        Motion.Easing.ease.animation(0.22).delay(0.08 + 0.055 * Double(nth)),
                        from: CGSize(width: 0, height: 2)
                    )
            }
        }
    }
}

extension SetUpSection {
    fileprivate var title: String {
        switch self {
        case .installed: "INSTALLED ON THIS DEVICE"
        case .installable: "INSTALLABLE"
        case .api: "API"
        }
    }

    fileprivate var icon: Glyph {
        switch self {
        case .installed: .check
        case .installable: .download
        case .api: .keyRound
        }
    }

    /// What is left to do about those in it.
    fileprivate var action: String? {
        switch self {
        case .installed: nil
        case .installable: "Install"
        case .api: "Add key"
        }
    }
}

private struct OfferRow: View {
    let offer: SetUpOffer
    let isTicked: Bool
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let isCard = offer.section == .installed
        let radius: CGFloat = isCard ? 7 : 6
        Press(offer.name, radius: radius, ring: .own, action: turn) { isHovered in
            HStack(spacing: 9) {
                tick
                Logo(tool: offer.logo, size: 16)
                VStack(alignment: .leading, spacing: 1) {
                    Words(offer.name, 12, .semibold).frame(height: 15)
                    Words(offer.about, 10.5).foregroundStyle(look.theme.color.text.pageTertiary).frame(height: 12.6)
                }
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                if let action = offer.section.action {
                    HStack(spacing: 4) {
                        Icon(offer.section.icon, 11)
                        Line(action, 10.5, .medium)
                    }
                    .foregroundStyle(look.theme.color.text.pageTertiary)
                    .fixedSize()
                }
            }
            .foregroundStyle(look.high)
            .padding(.vertical, isCard ? 6 : 5)
            .padding(.horizontal, 9)
            .onCard(
                radius: radius, isTicked ? look.ink(0.06) : ground.opacity(isCard || isHovered ? 1 : 0),
                line: isTicked ? look.theme.color.border.strong : look.line.opacity(isCard ? 1 : 0)
            )
            .moves(SetUpLook.quick, with: isHovered)
            .moves(SetUpLook.quick, with: isTicked)
        }
        .padding(.vertical, isCard ? 2 : 0)
        .accessibilityAddTraits(isTicked ? [.isToggle, .isSelected] : .isToggle)
    }

    private var ground: Color { look.theme.color.surface.secondary }

    private var tick: some View {
        box(4)
            .fill(look.high.opacity(isTicked ? 1 : 0))
            .overlay(box(4).strokeBorder(isTicked ? look.high : look.ink(0.18), lineWidth: 1))
            .overlay {
                if isTicked { Icon(.check, 9.5, stroke: 3.2).foregroundStyle(look.theme.color.surface.page) }
            }
            .frame(width: 14, height: 14)
    }
}
