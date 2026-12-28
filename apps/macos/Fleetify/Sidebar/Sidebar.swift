import FleetifyCore
import SwiftUI

/// The sidebar (`layout/sidebar.tsx`): the row beside the window's buttons, the
/// pages, the agents, and who is signed in.
struct Sidebar: View {
    let model: AppModel

    @Environment(\.look) private var look

    /// What is in it is narrower than the sidebar by its edge.
    private var width: CGFloat { model.sidebarWidth - 1 }

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                TopRow(model: model, width: width)
                ThinScroll(edge: ResizeEdge.width) {
                    VStack(alignment: .leading, spacing: 0) {
                        Pages(model: model)
                        AgentList(model: model).padding(.top, 16)
                        OtherDevicesSection(model: model)
                    }
                    .padding(.top, 4)
                    .padding(.horizontal, 6)
                }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.rows.viewport = $0
                }
                AccountRow(model: model, spots: model.spots) {}
            }
            .frame(width: width)
            Rectangle().fill(look.sidebarLine).frame(width: 1)
        }
        .background(SidebarSurface())
        .overlay(alignment: .trailing) { ResizeEdge(model: model) }
    }
}

/// The edge that makes the sidebar wider or narrower.
private struct ResizeEdge: View {
    static let width: CGFloat = 4

    let model: AppModel

    @State private var isHovered = false
    @State private var isDragged = false
    @Environment(\.look) private var look

    var body: some View {
        Rectangle()
            .fill(isHovered || isDragged ? look.sidebarLine : .clear)
            .frame(width: Self.width)
            .contentShape(Rectangle())
            .onHover { isHovered = $0 }
            .pointer(.column)
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .named(Shell.space))
                    .onChanged { drag in
                        isDragged = true
                        model.sidebarWidth = min(max(drag.location.x, 170), 360)
                    }
                    .onEnded { _ in isDragged = false }
            )
            .accessibilityHidden(true)
    }
}

/// Where the window's buttons end, in the sidebar's top row.
let topRowLead: CGFloat = 80

/// Beside the window's buttons: hide the sidebar, back and forward, and the two
/// views of Fleet. The window moves by the rest of it.
private struct TopRow: View {
    let model: AppModel
    let width: CGFloat

    private static let trail: CGFloat = 12

    var body: some View {
        HStack(spacing: 0) {
            TopButton("Hide sidebar") { model.toggleSidebar() } label: { SidebarGlyph() }
            // In a narrow sidebar they make room for the switch.
            if width - topRowLead - Self.trail > 133 {
                TopButton("Back", isFree: model.here.canGoBack) { model.goBack() } label: {
                    Icon(.chevronLeft, 20, stroke: 1.75)
                }
                TopButton("Forward", isFree: model.here.canGoForward) { model.goForward() } label: {
                    Icon(.chevronRight, 20, stroke: 1.75)
                }
            }
            Spacer(minLength: 0)
            ViewSwitch(model: model)
        }
        .padding(.leading, topRowLead)
        .padding(.trailing, Self.trail)
        .frame(height: 44)
        .background(DragArea())
    }
}

/// One of its buttons (`.side-icon`).
struct TopButton<Label: View>: View {
    let name: String
    let hint: String
    /// It can be pressed. Under a form it can't either, but looks as it did.
    let isFree: Bool
    let action: @MainActor () -> Void
    @ViewBuilder let label: Label

    @Environment(\.look) private var look

    init(
        _ name: String,
        hint: String? = nil,
        isFree: Bool = true,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder label: () -> Label
    ) {
        self.name = name
        self.hint = hint ?? name
        self.isFree = isFree
        self.action = action
        self.label = label()
    }

    var body: some View {
        Press(name, radius: 7, ring: .own, hint: hint, action: action) { isHovered in
            label
                .foregroundStyle(isHovered ? look.high : look.ink(isFree ? 0.82 : 0.38))
                .frame(width: 28, height: 28)
                .background(box(7).fill(look.ink(isHovered ? 0.08 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .disabled(!isFree)
    }
}

/// Fleet's map or its chat (`.side-mode`): a thumb slides to the one that shows.
private struct ViewSwitch: View {
    let model: AppModel

    @Environment(\.look) private var look

    /// It goes a little too far, and comes back.
    private static let slide = TokenCurve(x1: 0.3, y1: 1.25, x2: 0.5, y2: 1).animation(0.34)

    var body: some View {
        HStack(spacing: 0) {
            side(.map, "Map view", .network)
            side(.chat, "Chat view", .messageSquare)
        }
        .background(alignment: .leading) {
            box(8)
                .fill(look.ink(0.14))
                .frame(width: 22, height: 22)
                .shadows(
                    [
                        TokenShadow(look.ink(0.18), spread: 0.5, inset: true),
                        TokenShadow(.black.opacity(0.35), y: 1, blur: 2),
                    ],
                    radius: 8
                )
                .offset(x: model.fleetView == .map ? 0 : 22)
                .moves(Self.slide, with: model.fleetView)
        }
        .padding(2)
        .background(box(10).fill(look.ink(0.075)))
    }

    private func side(_ view: FleetView, _ name: String, _ glyph: Glyph) -> some View {
        let isOn = model.fleetView == view
        return Press(name, radius: 8, ring: .own, hint: name) {
            model.showFleet(view)
        } content: { isHovered in
            Icon(glyph, 17, stroke: 1.7)
                .foregroundStyle(isOn ? look.high : look.ink(isHovered ? 0.8 : 0.55))
                .frame(width: 22, height: 22)
                .moves(Motion.Easing.ease.animation(0.2), with: isOn)
                .moves(Motion.Easing.ease.animation(0.2), with: isHovered)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// The pages, and what else opens from there.
private struct Pages: View {
    let model: AppModel

    /// The page that shows. In a chat none does.
    private var page: Page? { model.here.session == nil ? model.here.page : nil }

    var body: some View {
        PageRow("New session") { model.newSession() } icon: { _, _ in Icon(.plus, 16, stroke: 2.2) }
            .tourSpot(.newSession, in: model.spots)
        PageRow("Search", hint: "⌘K") { model.turnPalette() } icon: { _, _ in Icon(.search, 16) }
        PageRow("Fleet", isActive: page == .fleet, count: model.activity.agents) {
            model.show(.fleet)
        } icon: { isHovered, color in
            FleetGlyph(size: 16, color: color, isWorking: model.activity.isWorking, isHovered: isHovered)
                .frame(width: 16, height: 16)
        }
        PageRow("Routines", isActive: page == .routines) { model.show(.routines) } icon: { _, _ in Icon(.repeat, 16) }
        PageRow("Plugins", isActive: page == .plugins) { model.show(.plugins) } icon: { _, _ in Icon(.store, 16) }
        PageRow("Library") { model.openLibrary() } icon: { _, _ in Icon(.library, 16) }
    }
}

/// A row of the sidebar's top part, or of what takes the whole window.
struct PageRow<Symbol: View>: View {
    let name: String
    let isActive: Bool
    let count: Int
    let hint: String?
    let action: @MainActor () -> Void
    /// Told whether the pointer is over the row, and its colour.
    @ViewBuilder let icon: (Bool, Color) -> Symbol

    @Environment(\.look) private var look

    init(
        _ name: String,
        isActive: Bool = false,
        count: Int = 0,
        hint: String? = nil,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder icon: @escaping (Bool, Color) -> Symbol
    ) {
        self.name = name
        self.isActive = isActive
        self.count = count
        self.hint = hint
        self.action = action
        self.icon = icon
    }

    var body: some View {
        Press(name, radius: 8, action: action) { isHovered in
            let symbol = isActive ? look.high : look.dim
            HStack(spacing: 11) {
                icon(isHovered, symbol).foregroundStyle(symbol)
                Words(name, 13.5, isActive ? .medium : .regular, spacing: -0.006)
                    .foregroundStyle(isActive || isHovered ? look.high : look.med)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if count > 0 {
                    Words(String(count), 11, spacing: -0.006)
                        .monospacedDigit()
                        .foregroundStyle(isActive ? look.dim : look.ghost)
                        .fixedSize()
                }
                if let hint {
                    Words(hint, 11.5, spacing: 0.02).foregroundStyle(look.ghost).fixedSize()
                }
            }
            .padding(.horizontal, 10)
            .frame(height: 32)
            .background(box(8).fill(look.ink(isActive ? 0.085 : isHovered ? 0.05 : 0)))
        }
        .accessibilityAddTraits(isActive ? .isSelected : [])
    }
}

/// The space that a `ThinScroll` measures its content in.
private let scrollSpace = "scroll"

/// What scrolls, with the app's own thin bar, which shows under the pointer.
struct ThinScroll<Content: View>: View {
    /// How far from the edge the bar is, where something else is taken there.
    var edge: CGFloat = 0
    @ViewBuilder let content: Content

    @State private var isHovered = false
    /// The pointer has the bar.
    @State private var isHeld = false
    @State private var scroll = PageScroll(startsAtEnd: false, staysAtEnd: false)
    /// How far it is scrolled, how high its content is, and how much shows.
    @State private var offset: CGFloat = 0
    @State private var height: CGFloat = 0
    @State private var shown: CGFloat = 0
    @Environment(\.look) private var look

    var body: some View {
        ScrollView {
            content.onGeometryChange(for: CGRect.self) { $0.frame(in: .named(scrollSpace)) } action: { frame in
                offset = -frame.minY
                height = frame.height
            }
            .background(HoldsScroll(scroll: scroll))
        }
        .scrollIndicators(.never)
        .coordinateSpace(.named(scrollSpace))
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shown = $0 }
        .overlay(alignment: .topTrailing) {
            if isHovered || isHeld {
                Thumb(offset: offset, height: height, shown: shown, isHeld: $isHeld, to: scroll.hold)
                    .padding(.trailing, edge)
            }
        }
        .onHover { isHovered = $0 }
    }
}

/// The same for what scrolls to the side. It is as high as its content, and the
/// window hands the wheel's other way on (`passesOn`).
struct SidewaysScroll<Content: View>: View {
    @ViewBuilder let content: Content

    @State private var isHovered = false
    /// How far it is scrolled, how wide its content is, and how much shows.
    @State private var offset: CGFloat = 0
    @State private var width: CGFloat = 0
    @State private var shown: CGFloat = 0
    @Environment(\.look) private var look

    var body: some View {
        ScrollView(.horizontal) {
            content.onGeometryChange(for: CGRect.self) { $0.frame(in: .named(scrollSpace)) } action: { frame in
                offset = -frame.minX
                width = frame.width
            }
        }
        .scrollIndicators(.never)
        .coordinateSpace(.named(scrollSpace))
        .fixedSize(horizontal: false, vertical: true)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { shown = $0 }
        .overlay(alignment: .bottomLeading) {
            if isHovered, width > shown + 1, shown > 0 {
                let thumb = max(18, shown * shown / width)
                let way = min(max(offset / (width - shown), 0), 1)
                Capsule()
                    .fill(look.theme.color.border.strong)
                    .frame(width: thumb, height: 4)
                    .offset(x: way * (shown - thumb))
                    .allowsHitTesting(false)
            }
        }
        .onHover { isHovered = $0 }
    }
}
