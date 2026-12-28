import AppKit
import FleetifyCore
import SwiftUI

/// Says at the window's corner that an agent waits for the user's word where no
/// chat shows it (`waiting-notice.tsx`).
struct WaitingNotice: View {
    let app: AppModel

    @State private var book: WaitingBook?
    @State private var now = WaitingLook(rows: [], more: nil, calls: false)
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .trailing, spacing: 8) {
            ForEach(now.rows, id: \.session) { row($0) }
            if let more = now.more {
                card { Line(more, 12).foregroundStyle(look.med).frame(maxWidth: .infinity, alignment: .leading) }
            }
        }
        .frame(width: 380)
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
        .onChange(of: Seen(app: app), initial: true) { read() }
        .onChange(of: app.list.entries) { read() }
        .onChange(of: app.activity) { read() }
    }

    /// What decides which chats the user sees.
    private struct Seen: Equatable {
        let open: [String]
        let isHere: Bool

        @MainActor
        init(app: AppModel) {
            // What lies over the chats hides them.
            open = app.isAway ? [] : app.shownSessions
            isHere = app.isInFront
        }
    }

    private func read() {
        let book = book ?? app.core.waiting()
        if self.book == nil { self.book = book }
        let seen = Seen(app: app)
        let next = book.look(open: seen.open, isHere: seen.isHere)
        if next.calls { NSApplication.shared.requestUserAttention(.criticalRequest) }
        if next != now { now = next }
    }

    private func row(_ row: WaitingRow) -> some View {
        card {
            Icon(.hourglass, 14).foregroundStyle(look.med)
            Line(row.says, 12).foregroundStyle(look.high).frame(maxWidth: .infinity, alignment: .leading)
            Press("Open", radius: 7) {
                app.closeSettings()
                app.closeLibrary()
                app.openChat(row.session)
            } content: { _ in
                Line("Open", 11.5, .medium)
                    .foregroundStyle(look.high)
                    .padding(.horizontal, 10)
                    .frame(height: 26)
                    .background(box(7).fill(look.theme.color.surface.active))
                    .overlay(box(7).strokeBorder(look.theme.color.border.sidebar))
            }
            .fixedSize()
            Press("Dismiss", radius: 7, hint: "Dismiss") {
                book?.dismiss(sessionId: row.session)
                read()
            } content: { isHovered in
                Icon(.x, 13)
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .frame(width: 26, height: 26)
                    .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
            }
            .fixedSize()
        }
        .accessibilityElement(children: .contain)
    }

    private func card(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(spacing: 10) { content() }
            .padding(EdgeInsets(top: 6, leading: 12, bottom: 6, trailing: 6))
            .frame(maxWidth: .infinity)
            .background(box(8).fill(look.theme.color.surface.sidebar))
            .overlay(box(8).strokeBorder(look.line))
            .shadows([TokenShadow(.black.opacity(0.25), y: 4, blur: 12)], radius: 8)
    }
}
