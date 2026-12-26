import FleetifyCore
import SwiftUI

/// What can be done with a session from its card on the map
/// (`fleet/fleet-tools.tsx`).
struct FleetCardMenu: View {
    /// What it keeps free of the map's right and bottom edges.
    static let room = CGSize(width: 220, height: 130 + 260)

    let app: AppModel
    let map: FleetMapModel
    let id: String
    var comesFrom = UnitPoint.topLeading

    @Environment(\.look) private var look

    var body: some View {
        // Read again when the cards change: a turn may end meanwhile.
        let _ = map.cards
        let facts = map.core.cardFacts(sessionId: id)
        let cast = TokenShadow(.black.opacity(0.7), y: 16, blur: 40, spread: -16)
        VStack(alignment: .leading, spacing: 0) {
            if let facts { rows(facts) }
        }
        .padding(5)
        // As wide as its longest row, and the title no wider than that.
        .modifier(AsWideAs(least: 208, most: 260))
        .onCard(radius: 11, look.theme.color.surface.sidebar, line: look.theme.color.border.strong)
        .shadows([cast], radius: 11)
        .fixedSize()
        .comesIn(Motion.Easing.settle.animation(0.14), scale: 0.96, anchor: comesFrom)
    }

    @ViewBuilder
    private func rows(_ facts: FleetCardFacts) -> some View {
        Line(facts.title, 11, .semibold)
            .foregroundStyle(look.dim)
            .padding(.top, 5)
            .padding(.horizontal, 9)
            .padding(.bottom, 6)
            .modifier(AsWideAs(most: 240))
        let turns = facts.isOpen ? "Close card" : "Open card"
        row(turns, key: "Space") {
            Icon(facts.isOpen ? .chevronsDownUp : .chevronsUpDown, 13)
        } does: {
            map.toggle(id)
        }
        row("Open the full chat", key: "↵") { Icon(.externalLink, 13) } does: {
            map.dive(into: .agent(sessionId: id))
        }
        line
        if facts.isWorking {
            row("Stop", isDanger: true) {
                box(1.25).frame(width: 8, height: 8).padding(1)
            } does: {
                app.act(.stop, onCard: id)
            }
        }
        row("Restart") { Icon(.rotateBack, 12) } does: { app.act(.restart, onCard: id) }
        row("Fork") { Icon(.gitFork, 12) } does: { app.act(.fork, onCard: id) }
        let pin: FleetDeed = facts.isPinned ? .unpin : .pin
        row(pin.name) { Icon(.pin, 12) } does: { app.act(pin, onCard: id) }
        line
        if let branch = facts.branch { copy("Copy branch", branch, "Branch") }
        if let folder = facts.folder { copy("Copy folder path", folder, "Path") }
    }

    private func copy(_ name: String, _ text: String, _ what: String) -> some View {
        row(name) { Icon(.copy, 13) } does: {
            copyToPasteboard(text)
            map.say(what: "\(what) copied")
        }
    }

    private var line: some View {
        Rectangle().fill(look.line).frame(height: 1).padding(.vertical, 4).padding(.horizontal, 6)
    }

    private func row(
        _ name: String,
        key: String? = nil,
        isDanger: Bool = false,
        @ViewBuilder icon: @escaping () -> some View,
        does: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 7) {
            app.closeMenu()
            does()
        } content: { isHovered in
            HStack(spacing: 9) {
                icon().foregroundStyle(isHovered && isDanger ? FleetInk.red : look.dim)
                Line(name, 13).foregroundStyle(!isHovered ? look.med : isDanger ? FleetInk.red : look.high)
                Spacer(minLength: 0)
                if let key { Line(key, 10.5, isCode: true).foregroundStyle(look.ghost) }
            }
            .padding(.horizontal, 9)
            .frame(height: 28)
            .background(box(7).fill(look.srf2.opacity(isHovered ? 1 : 0)))
        }
    }
}
