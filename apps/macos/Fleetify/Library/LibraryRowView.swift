import AppKit
import FleetifyCore
import SwiftUI

/// A box of the list, whose edge is stronger under the pointer.
private struct RowFrame: ViewModifier {
    let above: CGFloat

    @State private var isHovered = false
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(.vertical, above)
            .padding(.horizontal, 14)
            .padding(1)
            .background(box(9).fill(look.theme.color.surface.card))
            .overlay {
                box(9)
                    .strokeBorder(isHovered ? look.theme.color.border.strong : look.line, lineWidth: 1)
                    .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
                    .allowsHitTesting(false)
            }
            .hovers($isHovered)
    }
}

/// An item of the library.
struct LibraryRowView: View {
    let app: AppModel
    let library: LibraryModel
    let row: LibraryRow

    /// Where the button of its menu is in the window.
    @State private var button = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Line(row.name, 13, .medium).foregroundStyle(look.high)
                    Line(row.slug, 10.5, .medium, isCode: true).foregroundStyle(look.ghost).fixedSize()
                    Line(row.origin.uppercased(), 9.5, .bold, spacing: 0.04, leading: 14 / 9.5)
                        .foregroundStyle(look.med)
                        .padding(.vertical, 1)
                        .padding(.horizontal, 5)
                        .background(box(4).fill(look.srf))
                        .fixedSize()
                }
                .frame(height: 19.5)
                if let about = row.about {
                    Line(about, 11.5).foregroundStyle(look.dim).padding(.top, 2)
                }
                if !row.agents.isEmpty { agents }
                if let rule = row.rule { place(of: rule) }
            }
            // A long slug is cut off before it reaches the button.
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            .clipped()
            if row.isEditable || row.path != nil { more }
        }
        .modifier(RowFrame(above: 11))
    }

    /// The agents that it is written for.
    private var agents: some View {
        Wrapped(gap: 6) {
            ForEach(Array(row.agents.enumerated()), id: \.offset) { nth, agent in
                if nth > 0 { Line("·", 11).foregroundStyle(look.ghost) }
                HStack(spacing: 5) {
                    Logo(tool: agent.id, size: 12)
                    Line(agent.title, 11)
                }
                .foregroundStyle(look.med)
            }
        }
        .padding(.top, 6)
    }

    /// Where a rule goes.
    private func place(of rule: LibraryRulePlace) -> some View {
        Wrapped(gap: 6) {
            Line(rule.format, 10.5)
            Line("·", 10.5).foregroundStyle(look.ghost)
            Line(rule.place, 10.5)
            if let globs = rule.globs { Line(globs, 10.5, isCode: true).foregroundStyle(look.ghost) }
        }
        .foregroundStyle(look.low)
        .padding(.top, 5)
    }

    private var more: some View {
        let isOpen = if case .item(let open, _) = app.menu { open.id == row.id } else { false }
        return Press("Actions for \(row.name)", radius: 6, hint: "Actions") {
            if isOpen { return app.closeMenu() }
            library.menuOpened()
            app.open(.item(row, by: button))
        } content: { _ in
            Icon(.ellipsis, 15)
                .foregroundStyle(look.dim)
                .frame(width: 28, height: 28)
                .background(box(6).fill(isOpen ? look.srf : .clear))
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { button = $0 }
    }
}

/// What can be done with an item.
struct LibraryMenu: View {
    static let width: CGFloat = 190
    /// One of its rows, the line between them, and what is around them.
    private static let act: CGFloat = 12.5 * 1.5 + 14
    private static let line: CGFloat = 9
    private static let around: CGFloat = 5

    let app: AppModel
    let library: LibraryModel
    let row: LibraryRow

    @Environment(\.look) private var look

    private var acts: [LibraryAct] { LibraryAct.all(for: row) }
    /// There is something to do with its file and with itself.
    private var hasLine: Bool { row.path != nil && row.isEditable }

    var height: CGFloat { CGFloat(acts.count) * Self.act + (hasLine ? Self.line : 0) + 2 * Self.around }

    var body: some View {
        VStack(spacing: 0) {
            ForEach(Array(acts.enumerated()), id: \.element) { nth, act in
                if act == .edit, hasLine {
                    look.line.frame(height: 1).padding(.vertical, 4).padding(.horizontal, 2)
                }
                line(act, isLit: library.lit == nth)
            }
        }
        .padding(Self.around - 1)
        .frame(width: Self.width - 2)
        .onCard(radius: 8, look.theme.color.surface.card, line: look.line)
        .shadows(
            [
                TokenShadow(.black.opacity(0.45), y: 10, blur: 28),
                TokenShadow(.black.opacity(0.3), y: 2, blur: 6),
            ],
            radius: 8
        )
        .comesIn(Motion.Easing.easeOut.animation(0.12), from: CGSize(width: 0, height: -3))
    }

    private func line(_ act: LibraryAct, isLit: Bool) -> some View {
        Press(act.rawValue, radius: 6) {
            app.act(act, onItem: row)
        } content: { isHovered in
            let isDelete = act == .delete
            HStack(spacing: 9) {
                Icon(act.icon, 13).foregroundStyle(isDelete ? libraryRed : look.dim)
                Line(act.rawValue, 12.5).foregroundStyle(isDelete ? libraryRed : look.high)
            }
            .padding(.horizontal, 9)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: Self.act)
            .background(box(6).fill(look.srf2.opacity(isHovered || isLit ? 1 : 0)))
        }
    }
}

extension AppModel {
    /// Closes the menu and does what was picked in it.
    func act(_ act: LibraryAct, onItem row: LibraryRow) {
        closeMenu()
        guard let library else { return }
        guard act == .delete else { return library.act(act, on: row) }
        let kind = library.part.kindName ?? "item"
        ask(
            Dialog(
                title: "Delete \(kind) “\(row.name)”?", message: "What it wrote for your agents goes too.",
                agree: "Delete", isDestructive: true
            ) { [weak library] _ in library?.delete(row) }
        )
    }
}

// MARK: A plugin

/// A plugin that brings something to a section.
struct LibraryPluginView: View {
    let plugin: LibraryPlugin

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 12) {
            PluginTile(address: plugin.icon, size: 32, radius: 7, across: 18, mark: 14)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Line(plugin.title, 13, .medium, leading: 1.3).foregroundStyle(look.high)
                    Line("v\(plugin.version)", 11, .medium, isCode: true, leading: 1.3)
                        .foregroundStyle(look.ghost)
                        .fixedSize()
                }
                if let about = plugin.about { Line(about, 11.5, leading: 1.4).foregroundStyle(look.dim) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Line("\(plugin.count) \(plugin.count == 1 ? "item" : "items")", 11.5, .semibold)
                .foregroundStyle(look.med)
                .padding(.vertical, 3)
                .padding(.horizontal, 10)
                .padding(1)
                .background(Capsule().fill(look.srf))
                .overlay(Capsule().strokeBorder(look.line, lineWidth: 1))
                .fixedSize()
        }
        .modifier(RowFrame(above: 12))
    }
}

/// The white tile with a plugin's icon, or the mark in place of one.
struct PluginTile: View {
    /// The icon, which comes along in its address.
    let address: String?
    let size: CGFloat
    let radius: CGFloat
    /// How large the icon is, and the mark.
    let across: CGFloat
    let mark: CGFloat

    @State private var picture: NSImage?
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            // Its white lies on its edge: under a border it would show at the
            // corners.
            box(radius).fill(look.theme.color.border.sidebar)
            box(radius - 1).fill(.white).padding(1)
            if let picture {
                Image(nsImage: picture).resizable().scaledToFit().frame(width: across, height: across)
            } else {
                Icon(.package, mark).foregroundStyle(rgb(0x333333))
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
        .onChange(of: address, initial: true) { picture = address.flatMap { readPicture(in: $0, most: mostPixels) } }
    }
}

/// The most pixels of a picture that a plugin or a text of the web brings. A small
/// file can hold one that takes gigabytes once it is drawn: this one takes 128 MB.
let mostPixels = 32 * 1024 * 1024

/// The picture in a `data:` address. A drawing (SVG) that names another file isn't
/// read: what an agent writes must not make the app look at any.
func readPicture(in address: String, most: Int = .max) -> NSImage? {
    let kinds = ["png", "jpeg", "jpg", "webp", "gif", "bmp", "tiff", "svg+xml"]
    let head = address.prefix(20).lowercased()
    guard let kind = kinds.first(where: { head.hasPrefix("data:image/\($0);") }), let data = dataIn(address) else {
        return nil
    }
    guard kind == "svg+xml" else { return readPicture(data, most: most) }
    guard let svg = String(data: data, encoding: .utf8), svgNamesNoFile(svg: svg) else { return nil }
    return readDrawing(data)
}

/// A picture of the web that a text names, as far as it was loaded.
enum FetchedPicture {
    case underway
    case here(NSImage)
    /// There is none, or none that can be shown.
    case missing
}

extension Core {
    /// Loads the picture at `address`, on the web.
    @MainActor
    func fetchPicture(_ address: String) async -> FetchedPicture {
        guard let data = await picture(address: address) else { return .missing }
        // Only a drawing (SVG) isn't one of the first.
        return (readPluginPicture(data) ?? readDrawing(data)).map { .here($0) } ?? .missing
    }
}

/// The picture of a plugin, or of the web, that these bytes are.
func readPluginPicture(_ data: Data) -> NSImage? { readPicture(data, most: mostPixels) }

/// A drawing (SVG) that was looked through before.
func readDrawing(_ data: Data) -> NSImage? {
    guard let svg = String(data: data, encoding: .utf8) else { return nil }
    return NSImage(data: Data(inPoints(svg).utf8))
}

/// A drawing (SVG) that says in points how large it is. AppKit takes "0.86em" for
/// less than a point, and draws nothing then; to a browser an em is 16 of them.
private func inPoints(_ svg: String) -> String {
    guard let start = svg.range(of: "<svg")?.lowerBound, let end = svg[start...].firstIndex(of: ">") else {
        return svg
    }
    let sizes = /(\s(?:width|height)\s*=\s*)["']([0-9.]+)r?em["']/
    let head = svg[start..<end].replacing(sizes) { "\($0.1)\"\(16 * (Double($0.2) ?? 1))\"" }
    return svg.replacingCharacters(in: start..<end, with: head)
}
