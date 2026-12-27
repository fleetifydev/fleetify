import FleetifyCore
import SwiftUI

/// Tells the chat where a message of the user's starts on the page.
struct PlacedAsk: ViewModifier {
    let chat: ChatModel
    let message: ChatMessage

    @ViewBuilder
    func body(content: Content) -> some View {
        if message.ask != nil {
            content.onGeometryChange(for: CGFloat.self) {
                $0.frame(in: .named(PageScroll.space)).minY
            } action: { chat.places[message.id] = $0 }
        } else {
            content
        }
    }
}

/// The marks at a transcript's top left, one for each thing the user said
/// (`TranscriptOutline` in `session-details.tsx`). Under the pointer they list
/// them, and a press goes there.
struct OutlineMarks: View {
    /// How many it lists: the last ones.
    private static let most = 16
    /// One is passed once it is this far below the page's top.
    private static let passed: CGFloat = 80

    let chat: ChatModel

    @State private var isOpen = false
    @State private var closes: Task<Void, Never>?
    @Environment(\.look) private var look

    var body: some View {
        let asks = chat.asks
        if asks.count > 1 {
            let active = asks[chat.passed(at: chat.scroll.place.offset + Self.passed)].id
            VStack(alignment: .leading, spacing: 6) {
                ForEach(asks.suffix(Self.most)) { ask in
                    let isOn = ask.id == active
                    RoundedRectangle(cornerRadius: 1)
                        .fill(look.ink(isOn ? 0.85 : isOpen ? 0.36 : 0.22))
                        .frame(width: isOn ? 20 : 12, height: 2)
                        .moves(Motion.Easing.ease.animation(0.18), with: isOn)
                }
            }
            .frame(minWidth: 20, alignment: .leading)
            .padding(EdgeInsets(top: 6, leading: 6, bottom: 8, trailing: 8))
            .contentShape(Rectangle())
            .accessibilityHidden(true)
            .onHover(perform: hover)
            .overlay(alignment: .topLeading) {
                if isOpen { list(asks.suffix(Self.most), active: active).offset(x: 34, y: -4) }
            }
            .padding(.top, 60)
            .padding(.leading, 18)
        }
    }

    private func hover(_ isOver: Bool) {
        closes?.cancel()
        if isOver {
            isOpen = true
        } else {
            closes = Task {
                try? await Task.sleep(for: .milliseconds(160))
                if !Task.isCancelled { isOpen = false }
            }
        }
    }

    private func go(to id: String?) {
        closes?.cancel()
        isOpen = false
        chat.go(to: id)
    }

    private func list(_ asks: ArraySlice<ChatModel.Ask>, active: String) -> some View {
        AtMost(height: max(120, chat.scroll.place.shown * 0.6)) {
            VStack(alignment: .leading, spacing: 0) {
                OutlineRow(text: "Session start", isOn: false) { go(to: nil) }
                ForEach(asks) { ask in
                    OutlineRow(text: ask.text, isOn: ask.id == active) { go(to: ask.id) }
                }
            }
            .padding(5)
        }
        .modifier(AsWideAs(least: 180, most: 280))
        .fixedSize()
        .background(box(11).fill(look.theme.color.surface.float))
        .shadows(
            look.theme.shadow.floatRing + [TokenShadow(.black.opacity(0.45), y: 12, blur: 30, spread: -10)], radius: 11
        )
        .onHover(perform: hover)
        .comesIn(Motion.Easing.settle.animation(0.14), from: CGSize(width: 0, height: 3))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("What you said")
    }
}

private struct OutlineRow: View {
    let text: String
    let isOn: Bool
    let go: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(text, radius: 6, action: go) { isHovered in
            HStack(spacing: 10) {
                RoundedRectangle(cornerRadius: 1)
                    .fill(look.ink(isOn ? 0.85 : 0.25))
                    .frame(width: isOn ? 12 : 9, height: 2)
                Line(text, 12.5)
                    .foregroundStyle(isOn || isHovered ? look.high : look.dim)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 8)
            .frame(height: 26)
            .background(box(6).fill(look.ink(isHovered ? 0.07 : 0)))
        }
    }
}
