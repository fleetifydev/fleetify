import FleetifyCore
import SwiftUI

/// What an agent says of what a session's branch changes
/// (`git/review-dialog.tsx`).
struct ReviewDialog: View {
    let app: AppModel
    let review: ReviewModel
    /// How high the window is.
    let window: CGFloat

    @State private var copied = 0
    @State private var isCopied = false
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
                .contentShape(Rectangle())
                .onTapGesture { review.close() }
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                head
                look.line.frame(height: 1)
                content
                if review.stands != .reading {
                    look.line.frame(height: 1)
                    foot
                }
            }
            .frame(maxWidth: 718)
            .onCard(radius: 10, look.theme.color.surface.popover, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.5), y: 18, blur: 48)], radius: 10)
            // A press on the dialog isn't one on what is around it.
            .contentShape(box(10))
            .onTapGesture {}
            .padding(16)
            .comesIn(Motion.Easing.easeOut.animation(0.12))
        }
        .followsLinks(of: app)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel("Code review")
        .task(id: copied) {
            guard isCopied, await rest(1.4) else { return }
            isCopied = false
        }
    }

    private var head: some View {
        HStack(spacing: 8) {
            Icon(.scanEye, 14, stroke: 1.85).foregroundStyle(look.med)
            Line("Code review", 13, .semibold)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            Text(verbatim: "base: \(review.base)\(review.by.map { " · \($0)" } ?? "")")
                .font(.code(11))
                .lineLimit(1)
                .foregroundStyle(look.low)
            Press("Close dialog", radius: 5) {
                review.close()
            } content: { isHovered in
                Icon(.x, 13, stroke: 2)
                    .foregroundStyle(look.low)
                    .frame(width: 21, height: 21)
                    .background(box(5).fill(look.ink(isHovered ? 0.08 : 0)))
            }
            .padding(.leading, 4)
        }
        .padding(.vertical, 11)
        .padding(.horizontal, 14)
    }

    @ViewBuilder private var content: some View {
        switch review.stands {
        case .reading:
            HStack(spacing: 9) {
                Loader(size: 13, stroke: 2, color: look.low).fixedSize()
                Line("Reviewing with \(review.by ?? review.asked)…", 13).foregroundStyle(look.low)
            }
            .frame(maxWidth: .infinity, minHeight: 176, alignment: .topLeading)
            .padding(.vertical, 12)
            .padding(.horizontal, 16)
        case .failed(let why):
            VStack(alignment: .leading, spacing: 8) {
                Paragraph(why, 13).foregroundStyle(look.med)
                button("Retry", .refresh, isLit: true) { review.again() }
            }
            .frame(maxWidth: .infinity, minHeight: 176, alignment: .topLeading)
            .padding(.vertical, 12)
            .padding(.horizontal, 16)
        case .written(let text):
            page(text)
        }
    }

    private func page(_ text: String) -> some View {
        ScrollView {
            Whole(flows: [markdown(text, look, .page, isKept: false)])
                .padding(.vertical, 12)
                .padding(.horizontal, 16)
                .frame(maxWidth: .infinity, minHeight: 200, alignment: .topLeading)
                .background(SelectionArea(texts: review.texts, scroll: review.page))
                .coordinateSpace(.named(PageScroll.space))
        }
        .scrollIndicators(.never)
        .overlay(alignment: .topTrailing) { PageThumb(place: review.page.place) }
        .environment(\.pageTexts, review.texts)
        // As high as it is, up to what the window has.
        .frame(maxHeight: max(200, window * 0.82 - 96))
        .fixedSize(horizontal: false, vertical: true)
    }

    private var foot: some View {
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            if case .written(let text) = review.stands {
                button(isCopied ? "Copied" : "Copy markdown", isCopied ? .check : .copy) {
                    copyToPasteboard(text)
                    isCopied = true
                    copied += 1
                }
            }
            button("Re-run", .refresh) { review.again() }
            button("Close", nil, isLit: true) { review.close() }
        }
        .padding(.vertical, 10)
        .padding(.horizontal, 14)
    }

    private func button(
        _ name: String, _ icon: Glyph?, isLit: Bool = false, action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 6, action: action) { isHovered in
            HStack(spacing: 6) {
                if let icon { Icon(icon, 11, stroke: 1.85) }
                Line(name, 12, .medium)
            }
            .foregroundStyle(isLit || isHovered ? look.high : look.med)
            .padding(.vertical, 5)
            .padding(.horizontal, 10)
            .background(box(6).fill(look.ink(isLit ? 0.06 : 0)))
            .overlay(box(6).strokeBorder(look.ink(0.1), lineWidth: 1))
        }
        .fixedSize()
    }
}
