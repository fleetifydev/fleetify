import AppKit
import FleetifyCore
import SwiftUI

/// The first set-up: the chat with what it asks for, and the button into the app.
struct SetUpView: View {
    /// How high the row is that the lockup is in.
    static let head: CGFloat = 52
    /// How long the lockup takes to the middle of the window.
    static let centres: TimeInterval = 0.62

    let setUp: SetUpModel
    /// The user is through: goes on into the app.
    let enter: @MainActor () -> Void

    @State private var isThere = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { window in
            ZStack {
                // It is moved by all of it but the chat.
                DragArea()
                VStack(spacing: 0) {
                    Lockup(mark: 18, name: 15)
                        .opacity(setUp.isLeaving ? 0 : 1)
                        .frame(height: Self.head)
                        .allowsHitTesting(false)
                    chat(window.size.height)
                    EnterButton(isDone: setUp.chat.isDone, enter: enter)
                        .padding([.horizontal, .bottom], SetUpLook.beside)
                        .frame(maxWidth: SetUpLook.width)
                }
                .opacity(isThere && !setUp.isLeaving ? 1 : 0)
                .animation(reduceMotion ? nil : Motion.Easing.leave.animation(LaunchModel.leaves), value: setUp.isLeaving)
                if setUp.isLeaving, !reduceMotion { GoingLockup(window: window.size) }
                if let menu = setUp.app.menu {
                    OpenMenu(model: setUp.app, menu: menu, window: window.size)
                }
            }
            .coordinateSpace(.named(Shell.space))
        }
        .onAppear {
            withAnimation(reduceMotion ? nil : Motion.Easing.emphasized.animation(0.52)) { isThere = true }
        }
    }

    private func chat(_ window: CGFloat) -> some View {
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 20) {
                ForEach(Array(setUp.chat.messages.enumerated()), id: \.offset) { _, message in
                    bubble(message, window)
                        .comesIn(Motion.Easing.arrive.animation(0.14), from: CGSize(width: 0, height: 5))
                }
            }
            .padding(EdgeInsets(top: 20, leading: SetUpLook.beside, bottom: 44, trailing: SetUpLook.beside))
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(HoldsScroll(scroll: setUp.scroll))
        }
        .scrollIndicators(.never)
        .frame(maxWidth: SetUpLook.width, maxHeight: .infinity)
        .overlay(alignment: .topTrailing) { PageThumb(scroll: setUp.scroll) }
    }

    @ViewBuilder private func bubble(_ message: SetUpMessage, _ window: CGFloat) -> some View {
        switch message {
        case .answered(let text):
            Paragraph(text, SetUpText.size, leading: SetUpText.leading)
                .foregroundStyle(look.high)
                .padding(.vertical, 9)
                .padding(.horizontal, 13)
                .background(
                    UnevenRoundedRectangle(
                        topLeadingRadius: 14, bottomLeadingRadius: 14, bottomTrailingRadius: 6, topTrailingRadius: 14,
                        style: .circular
                    )
                    .fill(look.theme.color.surface.secondary)
                )
                .frame(maxWidth: 0.75 * (SetUpLook.width - 2 * SetUpLook.beside), alignment: .trailing)
                .frame(maxWidth: .infinity, alignment: .trailing)
        case .said(let lines, let isWriting, let asks, let isAnswered):
            VStack(alignment: .leading, spacing: 0) {
                SetUpText(lines: lines)
                if isWriting { Caret() }
                if let asks { asked(asks, isAnswered, window) }
            }
        }
    }

    /// What a message asks for, or what is left of it once it was answered.
    @ViewBuilder private func asked(_ asks: SetUpAsks, _ isAnswered: Bool, _ window: CGFloat) -> some View {
        switch asks {
        case .check: SetUpCheck(setUp: setUp)
        case .gitHub where isAnswered: SetUpGitHubAnswer(answer: setUp.chat.gitHubAnswer)
        case _ where isAnswered: EmptyView()
        case .providers: SetUpPicker(setUp: setUp, window: window)
        case .first: SetUpFirst(setUp: setUp)
        case .gitHub: SetUpGitHubPanel(setUp: setUp)
        case .look: theme
        case .consent(let choices): ConsentButtons(choices: choices) { setUp.core.consent(isOn: $0) }
        }
    }

    private var theme: some View {
        VStack(alignment: .trailing, spacing: 12) {
            ModeCards(app: setUp.app)
            SetUpButton(
                name: "Continue", shape: SetUpButton.Shape(height: 28, beside: 14, radius: 6, gap: 5, size: 12),
                tones: SetUpTones(fill: look.high, text: look.theme.color.surface.page), arrow: 12
            ) { setUp.core.pickLook(mode: setUp.app.theme) }
        }
        .padding(.top, 12)
    }
}

/// Has the scroll view that this is in be moved by `scroll`.
struct HoldsScroll: NSViewRepresentable {
    let scroll: any MovesScroll

    func makeNSView(context _: Context) -> NSView { Holder(scroll: scroll) }

    func updateNSView(_: NSView, context _: Context) {}

    private final class Holder: NSView {
        private let scroll: any MovesScroll
        /// The one it is in.
        private weak var page: NSScrollView?

        init(scroll: any MovesScroll) {
            self.scroll = scroll
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder _: NSCoder) { fatalError("made in code only") }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard window != nil else { return scroll.letGo(of: page) }
            guard let page = enclosingScrollView else { return }
            self.page = page
            scroll.hold(page)
        }
    }
}

/// Where the set-up writes. It is on a line of its own.
private struct Caret: View {
    @Environment(\.look) private var look

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.5)) { time in
            let isLit = Int(time.date.timeIntervalSinceReferenceDate * 2) % 2 == 0
            box(1)
                .fill(look.theme.color.text.page)
                .frame(width: 6, height: SetUpText.size)
                .opacity(isLit ? 0.65 : 0.325)
        }
        .padding(.leading, 2)
        .frame(height: SetUpText.size * SetUpText.leading)
        .accessibilityHidden(true)
    }
}

/// The lockup on its way from the top of the set-up to the middle of the window.
private struct GoingLockup: View {
    let window: CGSize

    @State private var along: CGFloat = 0

    var body: some View {
        FlyingLockup(
            along: along,
            from: .init(size: .setUp, at: CGPoint(x: window.width / 2, y: SetUpView.head / 2)),
            to: .init(size: .setUp.times(WayIn.larger), at: CGPoint(x: window.width / 2, y: window.height / 2))
        )
        .onAppear { withAnimation(Motion.Easing.glide.animation(SetUpView.centres)) { along = 1 } }
    }
}

/// "Enter Fleet", which can be pressed once all is said.
private struct EnterButton: View {
    let isDone: Bool
    let enter: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let tones: SetUpTones = isDone ? .lit(look) : .unlit(look)
        let seen = isDone ? 1 : 0.55
        Press("Enter Fleet", radius: 9, ring: .own, action: enter) { isHovered in
            HStack(spacing: 7) {
                Line("Enter Fleet", 13, .semibold)
                Icon(.arrowRight, 13, stroke: 2.2)
            }
            .foregroundStyle(tones.text.opacity(seen))
            .frame(maxWidth: .infinity)
            .frame(height: 40)
            .background(box(9).fill(tones.fill.opacity(seen)))
            .overlay(box(9).strokeBorder(isDone ? tones.fill : look.line.opacity(seen), lineWidth: 1))
            .shadows(
                [
                    TokenShadow(.white.opacity(isDone ? isHovered ? 0.5 : 0.4 : 0), y: 1, inset: true),
                    TokenShadow(
                        .black.opacity(isDone ? isHovered ? 0.5 : 0.4 : 0), y: isHovered ? 4 : 1,
                        blur: isHovered ? 10 : 2
                    ),
                ],
                radius: 9
            )
            .offset(y: isHovered ? -1 : 0)
            .moves(Motion.Easing.ease.animation(0.25), with: isHovered)
            .moves(Motion.Easing.ease.animation(0.25), with: isDone)
        }
        .disabled(!isDone)
    }
}
