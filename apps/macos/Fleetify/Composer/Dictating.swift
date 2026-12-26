import AppKit
import FleetifyCore
import SwiftUI

/// The button at the end of the row. With nothing to send it starts a
/// dictation, and then an arrow beside it picks the microphone.
struct EndButton: View {
    let composer: ComposerModel
    /// How large the page is.
    let page: CGSize
    /// What is free between the row's end and the page's.
    let free: CGFloat

    @State private var isHovered = false
    @FocusState private var isOnButton: Bool
    @FocusState private var isOnArrow: Bool

    var body: some View {
        let isOpen = composer.open == .microphones
        HStack(spacing: 0) {
            PrimaryButton(composer: composer)
                .focused($isOnButton)
            if composer.hasArrow {
                Arrow(composer: composer)
                    .focused($isOnArrow)
                    .frame(width: composer.arrow)
                    .clipped()
                    .opacity(composer.arrow > 0 ? 1 : 0)
            }
        }
        .onHover { isHovered = $0 }
        .onChange(of: isHovered || isOnButton || isOnArrow) { _, isNear in composer.isNearMic = isNear }
        .onDisappear { composer.isNearMic = false }
        .overlay(alignment: .bottomTrailing) {
            if isOpen { MicrophoneMenu(composer: composer, height: page.height - 120).offset(y: -34) }
        }
        .overlay(alignment: .bottomLeading) {
            if let why = composer.state.dictation.failed, !isOpen {
                // The button is at the page's end when that is narrow.
                let room = free + 28 + composer.arrow - WhyNot.width - 8
                WhyNot(composer: composer, why: why).offset(x: min(0, room), y: -34)
            }
        }
    }
}

private struct Arrow: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        let title = "Choose input device"
        let isOpen = composer.open == .microphones
        Press(title, radius: 5, ring: .soft, hint: isOpen ? nil : title) {
            composer.turn(.microphones)
        } content: { isHovered in
            Icon(.chevronDown, 9, stroke: 2.25)
                .rotationEffect(.degrees(isOpen ? 180 : 0))
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: ComposerModel.arrowWidth, height: 28)
                .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
                .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
        }
        .opens(.microphones, in: composer)
    }
}

// MARK: The microphones

private struct MicrophoneMenu: View {
    let composer: ComposerModel
    /// The most that it is high.
    let height: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let dictation = composer.state.dictation
        let system = dictation.microphones.first(where: \.isDefault)
        ComposerMenu(composer: composer) {
            // A sound system can list dozens.
            AtMost(height: height) {
                VStack(alignment: .leading, spacing: 0) {
                    Line("Input device", Typography.Size.s11, .medium)
                        .foregroundStyle(look.dim)
                        .padding(EdgeInsets(top: 6, leading: 9, bottom: 5, trailing: 9))
                    row("System Default", system?.name, nil, dictation.microphone)
                    if dictation.microphones.isEmpty {
                        Line("No input devices found.", Typography.Size.s11_5)
                            .foregroundStyle(look.dim)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 8)
                    }
                    ForEach(dictation.microphones, id: \.id) { one in
                        row(one.name, nil, one.id, dictation.microphone)
                    }
                }
            }
        }
    }

    private func row(_ name: String, _ more: String?, _ id: String?, _ picked: String?) -> some View {
        MicrophoneRow(name: name, more: more, isPicked: id == picked) {
            composer.pick { composer.act { $0.pickMicrophone(id: id) } }
        }
    }
}

private struct MicrophoneRow: View {
    let name: String
    /// What the system's own is called.
    let more: String?
    let isPicked: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 7, hint: name, action: action) { isHovered in
            HStack(spacing: 0) {
                Icon(.check, 11, stroke: 2.5)
                    .foregroundStyle(look.high)
                    .opacity(isPicked ? 1 : 0)
                    .padding(.trailing, 9)
                Line(name, Typography.Size.s12_5, isPicked ? .medium : .regular)
                    .foregroundStyle(isPicked || isHovered ? look.high : look.med)
                    .layoutPriority(1)
                if let more {
                    Line("\u{a0}· \(more)", Typography.Size.s12_5, isPicked ? .medium : .regular)
                        .foregroundStyle(isPicked ? look.high : look.dim)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 9)
            .frame(minHeight: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
        }
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }
}

/// Why a dictation didn't work, over the button. A press closes it.
private struct WhyNot: View {
    static let width: CGFloat = 280

    let composer: ComposerModel
    let why: String

    @Environment(\.look) private var look

    var body: some View {
        Press(why, radius: 8, hint: "Dismiss") {
            composer.act { $0.forgetWhy() }
        } content: { _ in
            Paragraph(why, Typography.Size.s11_5, leading: 1.45)
                .foregroundStyle(look.high)
                .frame(width: Self.width - 22, alignment: .leading)
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .onCard(radius: 8, look.theme.color.surface.popover, line: rgb(0xfacc15, 0.35))
                .shadows([TokenShadow(.black.opacity(0.42), y: -8, blur: 28)], radius: 8)
        }
        .fixedSize()
        .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
    }
}

// MARK: The wave

/// Four bars that go up and down while the app listens. Core Animation moves
/// them, so the app has nothing to do for it.
struct Wave: NSViewRepresentable {
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> WaveView { WaveView() }

    func updateNSView(_ view: WaveView, context _: Context) {
        view.show(color: NSColor(color), isStill: reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: WaveView, context _: Context) -> CGSize? {
        CGSize(width: WaveView.size, height: WaveView.size)
    }
}

final class WaveView: NSView {
    static let size: CGFloat = 14
    private static let wide: CGFloat = 2
    private static let (low, high): (CGFloat, CGFloat) = (3, 12)
    private static let (period, delay) = (0.8, 0.12)

    private let bars = (0..<4).map { _ in CALayer() }
    private var isStill = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        for (nth, bar) in bars.enumerated() {
            bar.position = CGPoint(x: (2 * CGFloat(nth) + 0.5) * Self.wide, y: Self.size / 2)
            bar.cornerRadius = Self.wide / 2
            layer?.addSublayer(bar)
        }
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(color: NSColor, isStill: Bool) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let height = isStill ? (Self.low + Self.high) / 2 : Self.low
        for bar in bars {
            bar.backgroundColor = color.cgColor
            bar.bounds = CGRect(x: 0, y: 0, width: Self.wide, height: height)
        }
        CATransaction.commit()
        guard isStill != self.isStill else { return }
        self.isStill = isStill
        move()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A layer forgets its animations when it leaves a window.
        move()
    }

    private func move() {
        for bar in bars { bar.removeAnimation(forKey: "move") }
        guard window != nil, !isStill else { return }
        let now = CACurrentMediaTime()
        let easeInOut = CAMediaTimingFunction(controlPoints: 0.42, 0, 0.58, 1)
        for (nth, bar) in bars.enumerated() {
            let move = CAKeyframeAnimation(keyPath: "bounds.size.height")
            move.values = [Self.low, Self.high, Self.low]
            move.keyTimes = [0, 0.5, 1]
            move.timingFunctions = [easeInOut, easeInOut]
            move.duration = Self.period
            move.repeatCount = .infinity
            // As if it had begun before: none waits for its turn.
            move.beginTime = now - Self.period + Double(nth) * Self.delay
            bar.add(move, forKey: "move")
        }
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}
