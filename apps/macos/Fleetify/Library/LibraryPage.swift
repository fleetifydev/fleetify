import FleetifyCore
import SwiftUI

/// `--c-danger`, which no theme says and is `#d44` then.
let libraryRed = rgb(0xdd4444)

/// The library (`library-page.tsx`), which takes the whole window: what the user
/// wrote for the agents, and what the installed plugins bring.
struct LibraryPage: View {
    let app: AppModel
    let library: LibraryModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            WindowSidebar(app: app, title: "Library") {
                app.closeLibrary()
            } rows: {
                ForEach(library.look.parts, id: \.section) { part in
                    PageRow(part.name, isActive: part.section == library.section, count: Int(part.count)) {
                        library.show(part.section)
                    } icon: { _, _ in
                        Icon(part.section.icon, 16)
                    }
                }
            }
            .frame(width: app.sidebarWidth)
            VStack(spacing: 0) {
                DragArea().frame(height: 44)
                ThinScroll {
                    page
                        .padding(.top, 8)
                        .padding(.horizontal, 40)
                        .padding(.bottom, 56)
                        .frame(maxWidth: 760, alignment: .leading)
                        .frame(maxWidth: .infinity)
                }
            }
            .padding(.trailing, 8)
            .background(look.theme.color.surface.card)
        }
        .task { await library.follow() }
    }

    private var page: some View {
        let part = library.part
        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Line(part.name, 24, .semibold, spacing: -0.022)
                    .foregroundStyle(look.high)
                    .accessibilityAddTraits(.isHeader)
                Line(String(part.count), 14, .medium, spacing: -0.022 * 24 / 14, isCode: true)
                    .foregroundStyle(look.dim)
            }
            .padding(.bottom, 6)
            Paragraph(part.about, 12.5)
                .foregroundStyle(look.low)
                .padding(.bottom, 24)
            if let kind = part.kind {
                LibraryItems(app: app, library: library, part: part, kind: kind)
            } else if part.section == .mcp {
                servers
            } else {
                brought(part)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// Where the MCP servers are instead.
    private var servers: some View {
        LibraryNotice(
            icon: .cable, title: "MCP servers live in Settings",
            about: """
                MCP servers are shared across every agent. Add, edit, and authenticate them in Settings → Tools & \
                MCPs.
                """,
            leads: "Manage in Settings"
        ) { app.openSettings(.tools) }
    }

    /// The plugins that bring something to a section without items.
    @ViewBuilder
    private func brought(_ part: LibraryPart) -> some View {
        let kinds = part.name.lowercased()
        if let error = library.look.pluginsError { LibraryWrong(why: error).padding(.bottom, 12) }
        if !library.look.hasPlugins {
            if library.look.pluginsError == nil {
                Line("Loading installed plugins…", 12.5)
                    .foregroundStyle(look.low)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 60)
                    .padding(.horizontal, 20)
            }
        } else if library.plugins.isEmpty {
            LibraryNotice(
                icon: .package, title: "No \(kinds) installed yet.",
                about: "Install a plugin from Plugins that ships \(kinds) and they'll appear here automatically.",
                leads: "Browse plugins"
            ) { app.leave(for: .plugins) }
        } else {
            VStack(spacing: 8) {
                ForEach(library.plugins, id: \.id) { LibraryPluginView(plugin: $0) }
            }
        }
    }
}

extension LibrarySection {
    fileprivate var icon: Glyph {
        switch self {
        case .prompts: .fileText
        case .skills: .sparkles
        case .subagents: .bot
        case .hooks: .webhook
        case .rules: .scrollText
        case .workflows: .workflow
        case .templates: .layoutTemplate
        case .mcp: .cable
        }
    }
}

/// The items of a kind, with what makes a new one over them.
private struct LibraryItems: View {
    let app: AppModel
    let library: LibraryModel
    let part: LibraryPart
    let kind: LibraryKind

    @Environment(\.look) private var look

    var body: some View {
        let kinds = "\(part.kindName ?? "")s"
        HStack(spacing: 0) {
            Line("ITEMS", 11, .semibold, spacing: 0.06)
                .foregroundStyle(look.dim)
                .padding(.bottom, 10)
            Spacer(minLength: 0)
            Press("New", radius: 7) { library.write(kind) } content: { _ in
                HStack(spacing: 6) {
                    Icon(.plus, 13)
                    Line("New", 12, .semibold)
                }
                .foregroundStyle(look.theme.color.surface.card)
                .padding(.vertical, 5)
                .padding(.horizontal, 11)
                .background(box(7).fill(look.high))
            }
        }
        .padding(.bottom, 12)
        if let error = library.look.error { LibraryWrong(why: error).padding(.bottom, 12) }
        if part.count > 0 { LibrarySearch(library: library, kinds: kinds) }
        if !library.rows.isEmpty {
            VStack(spacing: 8) {
                ForEach(library.rows, id: \.id) { LibraryRowView(app: app, library: library, row: $0) }
            }
        } else if library.look.isListed {
            // Nothing is known to be missing before it is read.
            Line(
                part.count > 0
                    ? "No \(kinds) match “\(library.query)”." : "No \(kinds) yet — create one or install a plugin.",
                12.5
            )
            .foregroundStyle(look.low)
            .frame(maxWidth: .infinity)
            .padding(25)
            .overlay { LibraryDashes() }
        }
    }
}

/// The field to look for items with.
private struct LibrarySearch: View {
    @Bindable var library: LibraryModel
    let kinds: String

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        let hint = "Search \(kinds) by name…"
        TextField("", text: $library.query, prompt: Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5)))
            .textFieldStyle(.plain)
            .font(.geist(12.5))
            .foregroundStyle(look.high)
            .tint(look.high)
            .focused($isFocused)
            .accessibilityLabel("Search \(kinds)")
            .frame(height: 12.5 * Typography.Body.leading)
            .padding(.vertical, 7)
            .padding(.leading, 30)
            .padding(.trailing, 28)
            .onCard(radius: 8, look.srf, line: look.line)
            .contentShape(Rectangle())
            .onTapGesture { isFocused = true }
            .overlay(alignment: .leading) {
                Icon(.search, 13).foregroundStyle(look.dim).padding(.leading, 11).allowsHitTesting(false)
            }
            .overlay(alignment: .trailing) {
                if !library.query.isEmpty {
                    Press("Clear search", radius: 2) {
                        library.query = ""
                        isFocused = true
                    } content: { _ in
                        Icon(.x, 13).foregroundStyle(look.dim)
                    }
                    .padding(.trailing, 8)
                }
            }
            .padding(.bottom, 12)
    }
}

/// What went wrong the last time that something was read, or saved.
struct LibraryWrong: View {
    let why: String
    var size: CGFloat = 11.5

    @Environment(\.look) private var look

    var body: some View {
        Paragraph(why, size)
            .foregroundStyle(libraryRed)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .onCard(radius: 7, look.srf, line: look.line)
    }
}

/// The edge of the box that shows in place of a list with nothing in it.
private struct LibraryDashes: View {
    @Environment(\.look) private var look

    var body: some View {
        box(10).strokeBorder(look.line, style: StrokeStyle(lineWidth: 1, dash: [3, 3])).allowsHitTesting(false)
    }
}

/// That box, with what can be done about it.
private struct LibraryNotice: View {
    let icon: Glyph
    let title: String
    let about: String
    let leads: String
    let lead: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            Icon(icon, 18)
                .foregroundStyle(look.dim)
                .frame(width: 40, height: 40)
                .background(Circle().fill(look.srf))
                .padding(.bottom, 14)
            Line(title, 14, .medium).foregroundStyle(look.high).padding(.bottom, 6)
            Paragraph(about, 12.5)
                .multilineTextAlignment(.center)
                .foregroundStyle(look.low)
                .frame(maxWidth: 380)
                .padding(.bottom, 16)
            Press(leads, radius: 7) { lead() } content: { _ in
                Line(leads, 12.5, .semibold)
                    .foregroundStyle(look.theme.color.surface.card)
                    .padding(.vertical, 6)
                    .padding(.horizontal, 14)
                    .background(box(7).fill(look.high))
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 33)
        .padding(.horizontal, 25)
        .overlay { LibraryDashes() }
    }
}
