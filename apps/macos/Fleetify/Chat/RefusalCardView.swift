import FleetifyCore
import SwiftUI

/// A turn on a server that didn't start, and how to fix why
/// (`remote/remote-refusal-card.tsx`).
struct RefusalCardView: View {
    let refusal: TurnRefusal

    @State private var isChecking = false
    /// Why it couldn't be found out whether it is fixed.
    @State private var error: String?
    @Environment(AppModel.self) private var app
    @Environment(ChatModel.self) private var chat
    @Environment(\.look) private var look

    var body: some View {
        let shown = app.core.refusalLook(refusal: refusal)
        if let ready = shown.ready {
            HStack(spacing: 7) {
                Icon(.check, 13)
                Paragraph(ready, Typography.Size.s13, .medium)
            }
            .foregroundStyle(look.low)
        } else {
            VStack(alignment: .leading, spacing: 9) {
                HStack(alignment: .top, spacing: 8) {
                    Icon(.server, 14).foregroundStyle(look.dim).padding(.top, 2)
                    Paragraph(refusal.message, Typography.Size.s13, .semibold, leading: 1.45)
                        .foregroundStyle(look.high)
                }
                if let error { Paragraph(error, Typography.Size.s11_5).foregroundStyle(look.dim) }
                if !shown.fixes.isEmpty {
                    Wrapped(gap: 6) {
                        ForEach(shown.fixes, id: \.name) { fix in
                            button(fix, isFirst: fix == shown.fixes.first, agent: shown.agent)
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 13)
            .padding(.vertical, 11)
            .onCard(radius: 10, look.srf, line: look.line)
            .frame(maxWidth: 520)
        }
    }

    /// The first is the one that helps most.
    private func button(_ fix: RefusalFix, isFirst: Bool, agent: String) -> some View {
        let isBusy = isChecking && fix.fix == .checkAgain
        let color = isFirst ? look.theme.color.surface.card : look.med
        return Press(fix.name, radius: 6) {
            run(fix.fix, agent: agent)
        } content: { _ in
            HStack(spacing: 6) {
                if isBusy { Loader(size: 11, stroke: 2, color: color) }
                Line(fix.name, 12, isFirst ? .semibold : .medium)
            }
            .foregroundStyle(color)
            .padding(.horizontal, isFirst ? 11 : 12)
            .padding(.vertical, isFirst ? 5 : 6)
            .background {
                if isFirst {
                    box(6).fill(look.high)
                } else {
                    box(6).strokeBorder(look.theme.color.border.strong)
                }
            }
        }
        .opacity(isBusy ? 0.6 : 1)
        .disabled(isBusy)
    }

    private func run(_ fix: ServerFix, agent: String) {
        let id = refusal.agentId ?? ""
        switch fix {
        case .signIn: open(.signIn(id: id, name: agent))
        case .install: open(.install(id: id, name: agent))
        case .terminal: app.openTerminal(on: refusal.serverId, name: refusal.server, for: .shell)
        case .settings: app.openSettings(.remote)
        case .pickFolder: chat.pickPlace(in: app)
        case .serverSignIn:
            app.core.signInToServer(id: refusal.serverId)
            app.servers.look()
        case .checkAgain: check()
        }
    }

    /// Opens a terminal that looks again once it did its work.
    private func open(_ job: TerminalJob) {
        app.openTerminal(on: refusal.serverId, name: refusal.server, for: job) { code in
            if code == 0 { check() }
        }
    }

    /// Looks whether it is fixed.
    private func check() {
        // A press, or a terminal that ended, doesn't start another.
        guard !isChecking else { return }
        isChecking = true
        error = nil
        Task {
            error = await app.core.checkRefusal(refusal: refusal)
            isChecking = false
        }
    }
}
