import FleetifyCore
import Observation
import SwiftUI

/// Who can see a session, and a copy of it for others, while that is open.
@MainActor
@Observable
final class ShareModel: PageForm {
    let session: String
    /// While the button says so.
    private(set) var hasCopied = false
    @ObservationIgnored private let core: Core
    @ObservationIgnored private let failed: @MainActor (String) -> Void
    @ObservationIgnored private let closed: @MainActor () -> Void
    @ObservationIgnored private var says: Task<Void, Never>?

    init(
        core: Core, session: String, failed: @escaping @MainActor (String) -> Void,
        closed: @escaping @MainActor () -> Void
    ) {
        (self.core, self.session, self.failed, self.closed) = (core, session, failed, closed)
    }

    func close() { closed() }

    func copy() {
        Task {
            let copy = await core.sessionMarkdown(sessionId: session)
            if let why = copy.why { return failed(why) }
            guard let text = copy.text else { return }
            copyToPasteboard(text)
            hasCopied = true
            says?.cancel()
            says = Task {
                try? await Task.sleep(for: .milliseconds(1400))
                if !Task.isCancelled { hasCopied = false }
            }
        }
    }
}

/// Who can see a session, and a copy of it for others.
struct ShareDialog: View {
    let app: AppModel
    let share: ShareModel
    /// How wide the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.32)
                .contentShape(Rectangle())
                .onTapGesture { share.close() }
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                head
                option(.shieldCheck, "Private", "Only you have access") {
                    Icon(.check, 17).foregroundStyle(rgb(0x4c8dff))
                }
                .background(box(10).fill(look.ink(0.08)))
                option(.linkHorizontal, "Public", "Anyone with the link can view · not available yet") {}
                    .opacity(0.5)
                    .help("Share links aren't available yet")
                copies
                Paragraph(
                    "Don’t share personal information or other people’s content without their permission.", 12.5,
                    leading: 1.5
                )
                .foregroundStyle(look.dim)
                .padding(.horizontal, 2)
                .padding(.top, 14)
                warning
            }
            .padding(.top, 18)
            .padding(.horizontal, 16)
            .padding(.bottom, 16)
            .frame(width: min(500, window - 48))
            .background(box(16).fill(look.theme.color.surface.float))
            .shadows(
                look.theme.shadow.floatRing + [TokenShadow(.black.opacity(0.6), y: 30, blur: 70, spread: -18)],
                radius: 16
            )
            .comesIn(Motion.Easing.settle.animation(0.18), from: CGSize(width: 0, height: 3))
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }

    private var head: some View {
        HStack(spacing: 0) {
            Line("Share session", 15, .semibold).foregroundStyle(look.high).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            Press("Close", radius: 7) {
                share.close()
            } content: { isHovered in
                Icon(.x, 16)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 28, height: 28)
                    .background(box(7).fill(look.ink(isHovered ? 0.08 : 0)))
            }
        }
        .padding(.bottom, 12)
    }

    /// Who can see the session.
    private func option(
        _ icon: Glyph, _ name: String, _ says: String, @ViewBuilder mark: () -> some View
    ) -> some View {
        HStack(spacing: 12) {
            Icon(icon, 17).foregroundStyle(look.med)
            VStack(alignment: .leading, spacing: 2) {
                Line(name, 14, .medium).foregroundStyle(look.high)
                Line(says, 13).foregroundStyle(look.dim)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            mark()
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }

    private var copies: some View {
        HStack(spacing: 6) {
            Line("Export a copy", 13).foregroundStyle(look.med)
            Spacer(minLength: 4)
            button(share.hasCopied ? "Copied" : "Copy as Markdown") { share.copy() }
            button("Markdown") { app.export(share.session, as: .markdown) }
            button("JSON") { app.export(share.session, as: .json) }
        }
        .padding(.horizontal, 2)
        .padding(.top, 14)
    }

    private func button(_ name: String, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 7, action: action) { isHovered in
            Line(name, 12.5, .medium)
                .foregroundStyle(look.high)
                .padding(.horizontal, 10)
                .frame(height: 26)
                .background(box(7).fill(look.ink(isHovered ? 0.13 : 0.08)))
        }
    }

    private var warning: some View {
        HStack(alignment: .top, spacing: 12) {
            Icon(.triangleAlert, 17).foregroundStyle(rgb(0xd29922)).padding(.top, 1)
            Paragraph(
                """
                A session can show files and paths from anywhere on your computer, and anything the agent read, \
                secrets included. Read it through before you pass it on.
                """, 13, leading: 1.5
            )
            .foregroundStyle(look.high)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(box(12).fill(rgb(0xd29922, 0.16)))
        .padding(.top, 14)
    }
}
