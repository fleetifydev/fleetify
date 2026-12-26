import FleetifyCore
import SwiftUI

/// The sign-in screen (`onboarding/welcome-screen.tsx`): what Fleetify is, the
/// button to sign in, and what it works with.
///
/// As the app starts, Fleetify's mark comes in alone, large and in the middle. It
/// rests a moment, then dissolves towards the user, and the page fades in behind
/// it, one part after the other.
struct WelcomeView: View {
    /// When the mark goes, and how long after that the page begins to come.
    private static let goes = 0.79
    private static let after = 0.09

    let launch: LaunchModel
    /// It comes with the launch's own motion.
    let isLaunch: Bool

    /// The page is there, or comes.
    @State private var isThere = false
    @State private var hasMark = true
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var texts: WelcomeTexts { LaunchModel.texts }

    var body: some View {
        ZStack {
            // It is moved by all of it but the buttons.
            DragArea()
            if isLaunch, hasMark { OpeningMark(goes: Self.goes) }
            VStack(spacing: 0) {
                hero.frame(maxHeight: .infinity)
                foot.modifier(part(4))
            }
            .padding(EdgeInsets(top: 56, leading: 40, bottom: 24, trailing: 40))
            .offset(y: isThere || isLaunch || reduceMotion ? 0 : 8)
        }
        .opacity(launch.isLeaving ? 0 : 1)
        .animation(reduceMotion ? nil : Motion.Easing.leave.animation(LaunchModel.leaves), value: launch.isLeaving)
        .task {
            // Without the launch's motion it comes at once, all together.
            if !isLaunch, !reduceMotion { _ = await rest(0.06) }
            withAnimation(reduceMotion || isLaunch ? nil : .timingCurve(0.16, 1, 0.3, 1, duration: 0.7)) {
                isThere = true
            }
            if isLaunch, await rest(2) { hasMark = false }
        }
    }

    /// How the part `nth` of the page comes in.
    private func part(_ nth: Int) -> some ViewModifier {
        let after = Self.goes + Self.after + (nth == 0 ? 0 : 0.07 + 0.05 * Double(nth - 1))
        return PageComes(isThere: isThere, after: isLaunch ? after : nil)
    }

    private var hero: some View {
        VStack(spacing: 0) {
            Lockup(mark: 26, name: 22).padding(.bottom, 22).modifier(part(0))
            Text(verbatim: texts.promise)
                .font(.system(size: 15, weight: .medium))
                .tracking(-0.15)
                .foregroundStyle(look.theme.color.text.page.opacity(0.88))
                .frame(height: 21)
                .accessibilityAddTraits(.isHeader)
                .modifier(part(1))
            Text(verbatim: texts.whatItDoes)
                .font(.system(size: 12.5))
                .lineSpacing(12.5 * (1.55 - 1.19))
                .multilineTextAlignment(.center)
                .foregroundStyle(look.theme.color.text.pageSecondary)
                .fixedSize(horizontal: false, vertical: true)
                // Both lines are about as long.
                .frame(maxWidth: 280)
                .padding(.top, 8)
                .modifier(part(2))
            VStack(spacing: 0) {
                SignInButton(isBusy: launch.isBusy) { launch.signIn() }
                if let error = launch.error { wrong(error).padding(.top, 14) }
            }
            .padding(.top, 28)
            .modifier(part(3))
        }
        .frame(maxWidth: 340)
        .padding(.bottom, 36)
    }

    private func wrong(_ error: String) -> some View {
        HStack(spacing: 8) {
            Icon(.circleAlert, 13)
            Text(verbatim: error).font(.system(size: 12.5)).lineSpacing(3.9)
                .fixedSize(horizontal: false, vertical: true)
        }
        .foregroundStyle(rgb(0xef4444))
        .frame(maxWidth: 360)
    }

    /// What it works with, and what signing in accepts.
    private var foot: some View {
        let text = look.theme.color.text
        return VStack(spacing: 12) {
            HStack(spacing: 12) {
                Text(verbatim: "Works with")
                HStack(spacing: 11) {
                    ForEach(texts.worksWith, id: \.self) { Logo(tool: $0, size: 13) }
                }
                .foregroundStyle(text.page)
                Text(verbatim: "& more")
            }
            .font(.system(size: 11))
            .frame(height: 16.5)
            .opacity(0.75)
            HStack(spacing: 0) {
                ForEach(Array(texts.accepts.enumerated()), id: \.offset) { _, term in
                    if let page = term.page {
                        Press(term.says, radius: 2, ring: .own) { openPage(page) } content: { _ in
                            Text(verbatim: term.says).underline()
                        }
                        .foregroundStyle(text.pageSecondary)
                        .accessibilityAddTraits(.isLink)
                    } else {
                        Text(verbatim: term.says)
                    }
                }
            }
            .font(.system(size: 10.5))
            .fixedSize()
        }
        .foregroundStyle(text.pageTertiary)
    }
}

/// Fades a part of the page in, in its turn.
private struct PageComes: ViewModifier {
    let isThere: Bool
    /// How long after the start it begins to. Without one it comes with the page.
    let after: Double?

    func body(content: Content) -> some View {
        let fades = after.map { Motion.Easing.emphasized.animation(0.52).delay($0) }
        content
            .opacity(isThere ? 1 : 0)
            .transaction(value: isThere) { if let fades { $0.animation = fades } }
    }
}

/// Fleetify's mark with its name.
struct Lockup: View {
    /// How large the mark is, and the letters of the name.
    let mark: CGFloat
    let name: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 9) {
            Mark(size: mark)
            Text(verbatim: "Fleetify").font(.geist(name, .bold)).tracking(-0.025 * name).frame(height: name)
        }
        .foregroundStyle(look.theme.color.text.page)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Fleetify")
    }
}

/// Its three bars, on a grid of 24.
private struct Mark: View {
    private static let bars: [(y: CGFloat, width: CGFloat, strength: Double)] = [(4, 18, 1), (10.5, 11, 0.85), (17, 7, 0.7)]

    let size: CGFloat

    var body: some View {
        let unit = size / 24
        ZStack(alignment: .topLeading) {
            ForEach(Self.bars, id: \.y) { bar in
                box(1.5 * unit)
                    .frame(width: bar.width * unit, height: 3 * unit)
                    .offset(x: 3 * unit, y: bar.y * unit)
                    .opacity(bar.strength)
            }
        }
        .frame(width: size, height: size, alignment: .topLeading)
    }
}

/// The mark that the launch begins with, on a glow of its own.
private struct OpeningMark: View {
    /// When it goes.
    let goes: Double

    private enum Stage { case before, there, gone }

    @State private var stage = Stage.before
    @State private var glow = Stage.before
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Circle()
                .fill(
                    RadialGradient(
                        stops: [
                            .init(color: look.theme.color.brand.opacity(0.5), location: 0),
                            .init(color: look.theme.color.brand.opacity(0.16), location: 0.45),
                            .init(color: look.theme.color.brand.opacity(0), location: 1),
                        ],
                        center: .center, startRadius: 0, endRadius: 260
                    )
                )
                .frame(width: 520, height: 520)
                .scaleEffect(glow == .before ? 0.7 : glow == .there ? 1 : 1.12)
                .opacity(glow == .there ? 0.38 : 0)
            Mark(size: 64)
                .foregroundStyle(look.theme.color.text.page)
                .blur(radius: stage == .gone ? 8 : 0)
                .opacity(stage == .there ? 1 : 0)
                .scaleEffect(stage == .before ? 0.82 : stage == .there ? 1 : 1.16)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task {
            withAnimation(.spring(response: 0.62, dampingFraction: 0.8)) { stage = .there }
            guard await rest(goes) else { return }
            withAnimation(.timingCurve(0.33, 0, 0.67, 1, duration: 0.3)) { stage = .gone }
        }
        .task {
            // The glow comes a little faster, and goes on a little longer.
            let whole = goes + 0.52
            withAnimation(Motion.Easing.emphasized.animation(0.42 * whole)) { glow = .there }
            guard await rest(0.42 * whole) else { return }
            withAnimation(Motion.Easing.standard.animation(0.58 * whole)) { glow = .gone }
        }
    }
}

/// The button to sign in, a capsule that gives under the press.
private struct SignInButton: View {
    let isBusy: Bool
    let action: @MainActor () -> Void

    @State private var isHovered = false
    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        let says = isBusy ? LaunchModel.texts.signingIn : LaunchModel.texts.signIn
        Button(action: action) {
            HStack(spacing: 7) {
                if isBusy { Loader(size: 13, stroke: 2, color: look.theme.color.text.pageTertiary) }
                Text(verbatim: says).font(.system(size: 14, weight: .semibold)).tracking(-0.17)
            }
        }
        .buttonStyle(Capsuled(isBusy: isBusy, isHovered: isHovered, isFocused: isFocused, look: look))
        .focused($isFocused)
        .focusEffectDisabled()
        .disabled(isBusy)
        .onHover { isHovered = $0 }
        .pointer(isBusy ? .arrow : .hand)
        .accessibilityLabel(says)
    }

    private struct Capsuled: ButtonStyle {
        let isBusy: Bool
        let isHovered: Bool
        let isFocused: Bool
        let look: Look

        func makeBody(configuration: Configuration) -> some View {
            let isDown = configuration.isPressed && !isBusy
            configuration.label
                .foregroundStyle(
                    isBusy ? look.theme.color.text.pageTertiary : look.pick(dark: rgb(0x0b0b0c), light: .white)
                )
                .padding(.horizontal, 24)
                .frame(minWidth: 196)
                .frame(height: 40)
                .background { if isBusy { waits } else { ready } }
                .brightness(isBusy ? 0 : isDown ? -0.05 : isHovered ? 0.05 : 0)
                .animation(Motion.Easing.ease.animation(0.18), value: isHovered)
                .scaleEffect(isDown ? 1 - 0.035 : 1)
                .animation(Motion.Easing.glide.animation(0.22), value: isDown)
                .contentShape(Capsule())
        }

        private var waits: some View {
            Capsule()
                .fill(look.ink(look.pick(dark: 0.07, light: 0.05)))
                .overlay(Capsule().strokeBorder(look.ink(0.08), lineWidth: 1))
        }

        private var ready: some View {
            let colors = look.pick(dark: [rgb(0xffffff), rgb(0xebebef)], light: [rgb(0x2c2c2e), rgb(0x1c1c1e)])
            let light = TokenShadow(.white.opacity(look.pick(dark: 0.9, light: 0.14)), y: 1, inset: true)
            let shadows =
                isFocused
                ? [
                    TokenShadow(look.pick(dark: .black.opacity(0.2), light: .white.opacity(0.6)), spread: 1),
                    TokenShadow(look.theme.color.brand.opacity(0.55), spread: 4), light,
                ]
                : [
                    TokenShadow(.black.opacity(look.pick(dark: 0.35, light: 0.25)), y: 1, blur: 2),
                    TokenShadow(.black.opacity(look.pick(dark: 0.7, light: 0.45)), y: 8, blur: 22, spread: -10),
                    TokenShadow(.black.opacity(look.pick(dark: 0.07, light: 0)), y: -1, inset: true), light,
                ]
            return box(20)
                .fill(LinearGradient(colors: colors, startPoint: .top, endPoint: .bottom))
                .shadows(shadows, radius: 20)
        }
    }
}
