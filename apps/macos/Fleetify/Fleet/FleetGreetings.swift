import FleetifyCore
import SwiftUI

/// Says beside Fleet's name that it is free for now.
struct FleetBadge: View {
    fileprivate static let free = """
        Fleet is free while it is in early access. It will move to a paid plan later; we'll let you know before \
        that happens.
        """

    @Environment(\.look) private var look

    var body: some View {
        Words("Early access · Free for now", 11)
            .foregroundStyle(look.low)
            .fixedSize()
            .padding(.horizontal, 8)
            .frame(height: 20)
            .overlay { Capsule().strokeBorder(look.theme.color.border.control, lineWidth: 1) }
            .help(Self.free)
    }
}

/// The same once at the page's top, until the user has read it.
struct FleetPlanNotice: View {
    /// How far it is from the window's top.
    static let top: CGFloat = 56

    let welcome: FleetWelcomeModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Paragraph("Fleet is free during early access", 12.5, .medium).foregroundStyle(look.high)
                Paragraph(FleetBadge.free, 12.5)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            VStack(spacing: 0) {
                Press("Got it", radius: 6) {
                    welcome.knowPlan()
                } content: { _ in
                    Line("Got it", 12)
                        .foregroundStyle(look.high)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 4)
                        .onCard(radius: 6, .clear, line: look.theme.color.border.control)
                }
                .fixedSize()
            }
            .padding(.top, 8)
            Press("Dismiss", radius: 6, hint: "Dismiss") {
                welcome.knowPlan()
            } content: { isHovered in
                Icon(.x, 14).foregroundStyle(isHovered ? look.high : look.dim).padding(2)
            }
        }
        .foregroundStyle(look.low)
        .padding(.vertical, 12)
        .padding(.horizontal, 14)
        .frame(maxWidth: 418)
        .onCard(radius: 10, look.theme.color.surface.card, line: look.theme.color.border.control)
        .shadows([TokenShadow(.black.opacity(0.25), y: 8, blur: 24)], radius: 10)
        .contentShape(box(10))
        .pointer(.arrow)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 16)
    }
}

/// Asks over the composer whether the sessions that are open in other apps
/// should show (`chat/terminal-sessions-ask.tsx`).
struct ElsewhereQuestion: View {
    let welcome: FleetWelcomeModel

    @Environment(\.look) private var look

    private var strong: Color { look.pick(dark: rgb(0xf0f0f0), light: rgb(0x1f1f1f)) }
    private var text: Color { look.pick(dark: rgb(0x909090), light: rgb(0x737373)) }
    private var quiet: Color { look.pick(dark: rgb(0x555555), light: rgb(0xb3b3b3)) }

    var body: some View {
        let count = welcome.now.elsewhere
        let isOne = count == 1
        let asks = isOne
            ? "A session is open in another app. List it here? Fleet sees it read-only and never sends it work."
            : "\(count) sessions are open in other apps. List them here? Fleet sees them read-only and never sends "
                + "them work."
        HStack(spacing: 14) {
            Text(verbatim: asks)
                .font(.system(size: 13))
                .tracking(-0.006 * 13)
                .foregroundStyle(text)
                .lineSpacing(0)
            shows(isOne ? "Show it here" : "Show them here")
            Press("Not now", radius: 6) {
                welcome.showElsewhere(false)
            } content: { isHovered in
                Text(verbatim: "Not now")
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(isHovered ? strong : quiet)
                    .padding(.horizontal, 4)
                    .frame(height: 28)
                    .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
            }
            .fixedSize()
        }
        .disabled(welcome.now.isAnswering)
        .opacity(welcome.now.isAnswering ? 0.6 : 1)
        .contentShape(Rectangle())
        .pointer(.arrow)
        .comesIn(Motion.Easing.ease.animation(0.4))
    }

    private func shows(_ name: String) -> some View {
        Press(name, radius: 14) {
            welcome.showElsewhere(true)
        } content: { isHovered in
            let colors = look.pick(dark: [rgb(0xffffff), rgb(0xebebef)], light: [rgb(0x2c2c2e), rgb(0x1c1c1e)])
            let shadows = look.pick(
                dark: [
                    TokenShadow(.white.opacity(0.9), y: 1, inset: true),
                    TokenShadow(.black.opacity(0.07), y: -1, inset: true),
                    TokenShadow(.black.opacity(0.35), y: 1, blur: 2),
                ],
                light: [
                    TokenShadow(.white.opacity(0.14), y: 1, inset: true),
                    TokenShadow(.black.opacity(0.25), y: 1, blur: 2),
                ]
            )
            Text(verbatim: name)
                .font(.system(size: 12.5, weight: .semibold))
                .tracking(-0.01 * 12.5)
                .foregroundStyle(look.pick(dark: rgb(0x0b0b0c), light: .white))
                .padding(.horizontal, 14)
                .frame(height: 28)
                .background {
                    box(14)
                        .fill(LinearGradient(colors: colors, startPoint: .top, endPoint: .bottom))
                        .shadows(shadows, radius: 14)
                }
                .brightness(isHovered ? 0.03 : 0)
        }
        .fixedSize()
    }
}
