import FleetifyCore
import SwiftUI

/// A terminal on a server, over the window
/// (`remote/remote-terminal-dialog.tsx`). Only Close closes it, which ends the
/// terminal.
struct ServerTerminalView: View {
    let form: ServerTerminalModel
    let window: CGSize

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.5).contentShape(Rectangle()).onTapGesture {}.accessibilityHidden(true)
            VStack(spacing: 0) {
                head
                TerminalPane(terminal: form.terminal, startsFocused: true)
                    .clipShape(RoundedRectangle(cornerRadius: 7))
                    .padding(1)
                    .onCard(radius: 8, look.theme.color.surface.card, line: look.line)
                    .padding(.horizontal, 16)
                HStack(spacing: 0) {
                    Spacer(minLength: 0)
                    ServerButton("Close", .outline, .init(above: 5, beside: 14), says: "Close") { form.close() }
                }
                .padding(EdgeInsets(top: 10, leading: 16, bottom: 14, trailing: 16))
            }
            .frame(width: min(860, window.width * 0.92) - 2, height: min(560, window.height * 0.84) - 2)
            .onCard(radius: 12, look.theme.color.surface.card, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.4), y: 20, blur: 60)], radius: 12)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        // Also with the window, or as the user signs out.
        .onDisappear { form.close() }
    }

    private var head: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Line(form.title, 14, .semibold).foregroundStyle(look.high).accessibilityAddTraits(.isHeader)
                Line("Close this window when you're done.", 12).foregroundStyle(look.dim)
            }
            Spacer(minLength: 0)
            ServerButton("Close", .plain, .init(above: 6, beside: 6), icon: .x, iconSize: 15, says: nil) {
                form.close()
            }
        }
        .padding(EdgeInsets(top: 14, leading: 16, bottom: 10, trailing: 16))
    }
}
