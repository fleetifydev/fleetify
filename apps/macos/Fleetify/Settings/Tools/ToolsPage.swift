import FleetifyCore
import SwiftUI

/// Settings → Tools & MCPs (`settings/mcp-section.tsx`).
struct ToolsPage: View {
    let app: AppModel
    let tools: ToolsModel

    @Environment(\.look) private var look

    var body: some View {
        let now = tools.now
        VStack(alignment: .leading, spacing: 0) {
            head(isRefreshing: now.isRefreshing)
            if let error = now.error {
                ErrorBox(why: error, beside: 12, color: toolRed).padding(.bottom, 12)
            }
            if !now.servers.isEmpty {
                ForEach(now.servers, id: \.name) { ToolCard(app: app, tools: tools, server: $0) }
            } else if now.isReading {
                Line("Loading servers…", 13)
                    .foregroundStyle(look.dim)
                    .padding(.vertical, 32)
                    .frame(maxWidth: .infinity)
            } else if now.isListed {
                empty
            }
        }
        .task { await tools.follow() }
    }

    private func head(isRefreshing: Bool) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Paragraph(
                """
                Model Context Protocol servers are shared across every agent (Claude Code, Codex, Gemini CLI, …). \
                Add a server below; Fleet will probe it and inject it into every agent spawn.
                """, 13, leading: 1.5
            )
            .foregroundStyle(look.low)
            .frame(maxWidth: 520, alignment: .leading)
            Spacer(minLength: 0)
            HStack(spacing: 4) {
                HeadButton(tools.file.map { "Open raw JSON (\($0))" } ?? "Open raw JSON", .fileBraces) {
                    tools.openFile(in: app)
                }
                HeadButton(isRefreshing ? "Refreshing…" : "Refresh", .refresh, turns: isRefreshing) {
                    tools.refresh()
                }
                .disabled(isRefreshing)
                HeadButton("Install an MCP bundle (.mcpb)", .package) { tools.pickBundle(in: app) }
                HeadButton("Add server", .plus, isPrimary: true) { tools.add() }
            }
            .fixedSize()
        }
        .padding(.bottom, 14)
    }

    private var empty: some View {
        VStack(spacing: 0) {
            Line("No MCP servers yet.", 13)
            HStack(spacing: 0) {
                Line("Click ", 13)
                Line("Add Server", 13, .bold)
                Line(" to register your first one.", 13)
            }
            .accessibilityElement(children: .combine)
        }
        .foregroundStyle(look.dim)
        .padding(.vertical, 41)
        .padding(.horizontal, 21)
        .frame(maxWidth: .infinity)
        .overlay(
            box(10)
                .strokeBorder(look.theme.color.border.strong, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                .allowsHitTesting(false)
        )
    }
}

/// A square button at the top of the page.
private struct HeadButton: View {
    let name: String
    let icon: Glyph
    /// It is what the page is there for.
    let isPrimary: Bool
    /// What it does goes on.
    let turns: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(
        _ name: String,
        _ icon: Glyph,
        isPrimary: Bool = false,
        turns: Bool = false,
        action: @escaping @MainActor () -> Void
    ) {
        self.name = name
        self.icon = icon
        self.isPrimary = isPrimary
        self.turns = turns
        self.action = action
    }

    var body: some View {
        Press(name, radius: 7, hint: name, action: action) { isHovered in
            if isPrimary {
                mark
                    .foregroundStyle(look.theme.color.surface.card)
                    .background(box(7).fill(look.high))
                    // This one changes at once.
                    .opacity(isHovered ? 0.85 : 1)
            } else {
                mark
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .background(box(7).fill(look.srf2.opacity(isHovered ? 1 : 0)))
                    .overlay(box(7).strokeBorder(look.line, lineWidth: 1))
                    .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
            }
        }
        // Not under a form, which turns the whole page off.
        .opacity(turns ? 0.5 : 1)
    }

    private var mark: some View {
        Group {
            if turns { GoingRound(icon: icon) } else { Icon(icon, 14) }
        }
        .frame(width: 28, height: 28)
    }
}

/// An icon that goes round while something goes on: `spin 0.8s linear infinite`.
private struct GoingRound: View {
    let icon: Glyph

    @State private var start = Date.now
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if reduceMotion {
            Icon(icon, 14)
        } else {
            TimelineView(.animation) { time in
                let turns = time.date.timeIntervalSince(start) / 0.8
                Icon(icon, 14).rotationEffect(.degrees(360 * turns.truncatingRemainder(dividingBy: 1)))
            }
        }
    }
}
