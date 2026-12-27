import AppKit
import SwiftUI

/// What can be done with a text that is selected in a chat
/// (`chat/selection-menu.tsx`).
struct SelectionMenu: View {
    /// Its size, by which it stays in the window.
    static let size = CGSize(width: 200, height: 206)

    let model: AppModel
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("\"\(quoted)\"", Typography.Size.s11, .medium)
                .foregroundStyle(look.ghost)
                .padding(EdgeInsets(top: 5, leading: 8, bottom: 6, trailing: 8))
            Rectangle().fill(look.line).frame(height: 1).padding(.bottom, 3)
            row("Copy", .copy) { copyToPasteboard(text) }
            line
            // These put the text in the composer, with what they ask.
            row("Explain this", .sparkles) { write("Explain the following:\n\n> \(text)") }
            row("Ask about this", .circleHelp) { write("> \(text)\n\n") }
            row("Summarize", .scissors) { write("Summarize the following in one sentence:\n\n> \(text)") }
            line
            row("Search online", .globe) { search() }
        }
        .padding(4)
        .frame(width: Self.size.width - 2)
        .onCard(radius: 10, look.theme.color.surface.popover, line: look.theme.color.border.strong)
        .shadows(
            [
                TokenShadow(.black.opacity(0.18), y: 8, blur: 24),
                TokenShadow(.black.opacity(0.1), y: 2, blur: 8),
            ],
            radius: 10
        )
    }

    /// How it starts, on one line.
    private var quoted: String {
        let start = String(text.prefix(60)) + (text.count > 60 ? "…" : "")
        return start.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private var line: some View {
        Rectangle().fill(look.line).frame(height: 1).padding(.vertical, 3)
    }

    private func row(_ name: String, _ icon: Glyph, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 6) {
            model.closeMenu()
            action()
        } content: { isHovered in
            HStack(spacing: 8) {
                Icon(icon, 11).foregroundStyle(look.ghost)
                Line(name, Typography.Size.s12).foregroundStyle(isHovered ? look.high : look.med)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .background(box(6).fill(look.srf.opacity(isHovered ? 1 : 0)))
        }
    }

    private func write(_ text: String) {
        guard let composer = model.chat?.composer else { return }
        composer.act { $0.takeIn(text: text) }
        composer.focus()
    }

    private func search() {
        guard var page = URLComponents(string: "https://www.google.com/search") else { return }
        page.queryItems = [URLQueryItem(name: "q", value: text)]
        // A plus sign stays one there only when it is written out.
        let query = page.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        page.percentEncodedQuery = query
        if let url = page.url { NSWorkspace.shared.open(url) }
    }
}
