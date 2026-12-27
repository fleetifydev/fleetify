import AppKit
import FleetifyCore
import SwiftUI

/// The control centre (`fleet/fleet-island-panel.tsx`): the search field, the
/// sections, the list of one of them beside the picked row's details with what
/// can be done there, and the camera's buttons.
struct FleetControlView: View {
    static let size = CGSize(width: 638, height: 453)
    /// How wide the list is, with its line.
    private static let list = 0.46 * size.width
    /// How wide what is in the details is.
    static let room = size.width - list - 28

    let app: AppModel
    let map: FleetMapModel
    @Bindable var control: FleetControlModel
    /// How many things in the activity are new.
    let unread: String?

    @FocusState private var focus: FleetControlModel.Field?
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            search
            DeskTabs(control: control)
            HStack(spacing: 0) {
                DeskList(control: control)
                    .frame(width: Self.list - 1)
                look.line.frame(width: 1)
                VStack(spacing: 0) {
                    DeskDetails(app: app, control: control, focus: $focus)
                    if !control.desk.acts.isEmpty { DeskActs(control: control) }
                }
            }
            .frame(height: 340)
            DeskFoot(map: map, control: control, unread: unread)
        }
        .foregroundStyle(look.high)
        .onAppear { if control.calls > 0 { focus = .search } }
        .onChange(of: control.calls) { focus = .search }
        .onChange(of: focus) { was, now in
            if let now { control.setFocus(true, of: now) } else if let was { control.setFocus(false, of: was) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Control centre")
    }

    private var search: some View {
        HStack(spacing: 10) {
            Icon(.search, 14).foregroundStyle(look.ghost)
            TextField("", text: $control.query, prompt: Text(verbatim: fleetSearchHint()).foregroundStyle(look.ghost))
                .textFieldStyle(.plain)
                .font(.geist(13))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($focus, equals: .search)
                .accessibilityLabel("Search")
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .frame(height: 44)
        .contentShape(Rectangle())
    }
}

// MARK: The sections

private struct DeskTabs: View {
    let control: FleetControlModel

    @Environment(\.look) private var look

    var body: some View {
        let desk = control.desk
        ScrollViewReader { place in
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: 1) {
                    ForEach(Array(desk.tabs.enumerated()), id: \.offset) { nth, tab in
                        self.tab(nth, tab).id(nth)
                    }
                    if let results = desk.results {
                        HStack(spacing: 5) {
                            Icon(.search, 11)
                            Words(results, 13).fixedSize()
                        }
                        .foregroundStyle(look.low)
                        .padding(.horizontal, 7)
                        .frame(height: 26)
                    }
                }
                .padding(.horizontal, 8)
            }
            .scrollIndicators(.never)
            .onChange(of: desk.section, initial: true) {
                if let nth = desk.tabs.firstIndex(where: { $0.section == desk.section }) { place.scrollTo(nth) }
            }
        }
        .frame(height: 33, alignment: .top)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private func tab(_ nth: Int, _ tab: FleetDeskTab) -> some View {
        Press(tab.name, radius: 6, hint: "\(tab.name) (⌘\(nth + 1))") {
            control.go(to: tab.section)
        } content: { isHovered in
            HStack(spacing: 5) {
                Icon(icon(of: tab.section), 12)
                Words(tab.name, 13)
                if let badge = tab.badge {
                    Line(badge, 10.5, isCode: true)
                        .foregroundStyle(DeskInk.alarm(tab.tone, look) ?? look.ghost)
                }
            }
            .fixedSize()
            .foregroundStyle(tab.isOn || isHovered ? look.high : look.dim)
            .padding(.horizontal, 7)
            .frame(height: 26)
            .background(box(6).fill(tab.isOn ? look.srf2 : isHovered ? look.srf : .clear))
        }
        .accessibilityAddTraits(tab.isOn ? .isSelected : [])
    }

    private func icon(of section: FleetDeskSection) -> Glyph {
        switch section {
        case .overview: .layoutDashboard
        case .agents: .users
        case .projects: .folderGit
        case .performance: .gauge
        case .providers: .keyRound
        case .settings: .settings2
        case .system: .server
        }
    }
}

// MARK: The list

private struct DeskList: View {
    private static let top = "top"

    let control: FleetControlModel

    @Environment(\.look) private var look

    var body: some View {
        let desk = control.desk
        ScrollViewReader { place in
            ThinScroll {
                VStack(spacing: 0) {
                    ForEach(Array(desk.groups.enumerated()), id: \.offset) { nth, group in
                        if !group.title.isEmpty { heading(nth, group) }
                        ForEach(group.rows, id: \.id) { row in
                            DeskRow(row: row, isOn: row.id == desk.picked, control: control).id(row.id)
                        }
                    }
                    if desk.groups.allSatisfy(\.rows.isEmpty) {
                        Paragraph(desk.nothing, 12)
                            .foregroundStyle(look.ghost)
                            .padding(.vertical, 14)
                            .padding(.horizontal, 10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(EdgeInsets(top: 4, leading: 6, bottom: 8, trailing: 6))
                .id(Self.top)
            }
            .onChange(of: control.turns) {
                if control.hasPick, let picked = control.desk.picked {
                    place.scrollTo(picked)
                } else {
                    place.scrollTo(Self.top, anchor: .top)
                }
            }
        }
        .frame(maxHeight: .infinity)
    }

    private func heading(_ nth: Int, _ group: FleetDeskGroup) -> some View {
        HStack(spacing: 6) {
            Words(group.title.uppercased(), 13, spacing: 0.06)
            Spacer(minLength: 0)
            if !group.rows.isEmpty { Line("\(group.rows.count)", 13, isCode: true) }
        }
        .foregroundStyle(look.ghost)
        .frame(height: 19.5)
        .padding(.top, 9)
        .padding(.bottom, 4)
        .padding(.horizontal, 8)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

private struct DeskRow: View {
    let row: FleetDeskRow
    let isOn: Bool
    let control: FleetControlModel

    @Environment(\.look) private var look

    var body: some View {
        Press(row.title, radius: 7) {
            control.click(row, isAgain: isPressedAgain)
        } content: { _ in
            HStack(alignment: .top, spacing: 9) {
                DeskSign(sign: row.sign, place: .row)
                    .foregroundStyle(look.dim)
                    .frame(width: 14)
                    .padding(.top, 3)
                VStack(alignment: .leading, spacing: 1) {
                    Line(row.title, 12.5, .medium)
                    if !row.sub.isEmpty {
                        Line(row.sub, 11.5).foregroundStyle(DeskInk.alarm(row.tone, look) ?? look.ghost)
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                if !row.meta.isEmpty {
                    Line(row.meta, 10.5, isCode: true)
                        .foregroundStyle(look.ghost)
                        .fixedSize()
                        .padding(.top, 3)
                }
            }
            .foregroundStyle(row.isDanger ? look.theme.color.error.text : isOn ? look.high : look.med)
            .padding(.vertical, 4)
            .padding(.horizontal, 8)
            .background(box(7).fill(ground))
        }
        .onContinuousHover { phase in
            if case .active = phase { control.pointed(at: row) }
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private var ground: Color {
        guard isOn else { return .clear }
        return control.desk.isAtActs ? look.srf : look.srf2
    }
}

// MARK: The details

private struct DeskDetails: View {
    private static let top = "top"

    let app: AppModel
    let control: FleetControlModel
    let focus: FocusState<FleetControlModel.Field?>.Binding

    /// How much of them shows.
    @State private var shown: CGFloat = 0

    var body: some View {
        ScrollViewReader { place in
            ThinScroll {
                VStack(alignment: .leading, spacing: 12) {
                    DeskBlocks(blocks: control.desk.blocks, app: app, control: control, focus: focus)
                }
                .padding(EdgeInsets(top: 14, leading: 14, bottom: 10, trailing: 14))
                // The editor takes the room that is left.
                .frame(maxWidth: .infinity, minHeight: shown, alignment: .topLeading)
                .id(Self.top)
            }
            .onChange(of: control.turns) { place.scrollTo(Self.top, anchor: .top) }
        }
        .frame(maxHeight: .infinity)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shown = $0 }
    }
}

/// What can be done with the picked row.
private struct DeskActs: View {
    let control: FleetControlModel

    @Environment(\.look) private var look

    var body: some View {
        let desk = control.desk
        VStack(spacing: 0) {
            look.line.frame(height: 1)
            Wrapped(gap: 4) {
                ForEach(Array(desk.acts.enumerated()), id: \.offset) { nth, act in
                    DeskActButton(act: act, isOn: desk.act == UInt32(nth)) { control.press(act: nth) }
                        // Its own for each action, so that a press that ends on what
                        // came in its place meanwhile doesn't count.
                        .id("\(desk.picked ?? "") \(act.label) \(nth)")
                        .onContinuousHover { phase in
                            if case .active = phase { control.pointed(atAct: nth) }
                        }
                }
                // Beside the button, as it is out of sight under the editor.
                if let trouble = desk.acts.lazy.compactMap(\.trouble).first {
                    Line(trouble, 11.5)
                        .foregroundStyle(look.theme.color.error.text)
                        .padding(.leading, 4)
                }
            }
            .padding(EdgeInsets(top: 8, leading: 10, bottom: 10, trailing: 10))
        }
    }
}

private struct DeskActButton: View {
    let act: FleetDeskAct
    /// It has the keys.
    let isOn: Bool
    let press: @MainActor () -> Void

    @Environment(\.look) private var look

    private var words: String { act.isAsked ? "\(act.label)? Again to confirm" : act.label }

    private var isSolid: Bool { act.look == .primary && !act.isAsked }

    var body: some View {
        let strong = look.theme.color.border.strong
        Press(words, radius: 6, action: press) { isHovered in
            let tones = tones(isHovered)
            HStack(spacing: 6) {
                Words(words, 13)
                if let key = act.key, !act.isAsked { DeskKey(key: key) }
            }
            .fixedSize()
            .foregroundStyle(tones.text)
            .padding(.horizontal, 9)
            .frame(height: 26)
            .background(box(6).fill(tones.ground))
            .overlay(box(6).strokeBorder(tones.edge, lineWidth: 1))
            .overlay {
                // The ring of the solid one is around it, so it moves nothing.
                if isSolid, isOn { box(8).strokeBorder(strong, lineWidth: 2).padding(-2) }
            }
        }
    }

    private func tones(_ isHovered: Bool) -> (text: Color, ground: Color, edge: Color) {
        let bad = look.theme.color.error.text
        if act.isAsked { return (bad, bad.opacity(0.14), bad.opacity(0.4)) }
        if isSolid { return (look.theme.color.surface.sidebar, look.high, .clear) }
        let edge = isOn ? look.theme.color.border.strong : look.line
        if isOn || isHovered { return (look.high, look.srf2, edge) }
        return (act.look == .danger ? bad : look.med, .clear, edge)
    }
}

// MARK: The foot

private struct DeskFoot: View {
    let map: FleetMapModel
    let control: FleetControlModel
    let unread: String?

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            look.line.frame(height: 1)
            HStack(spacing: 10) {
                // One that doesn't fit goes to the next line, which is cut off.
                Wrapped(gap: 12) {
                    ForEach(control.desk.hints, id: \.keys) { hint in
                        HStack(spacing: 4) {
                            DeskKey(key: hint.keys, isFilled: true)
                            Words(hint.does, 11)
                        }
                        .fixedSize()
                        .frame(height: 20)
                    }
                }
                .foregroundStyle(look.ghost)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: 20, alignment: .top)
                .clipped()
                .accessibilityHidden(true)
                camera
            }
            .padding(.leading, 14)
            .padding(.trailing, 8)
            .frame(height: 35)
        }
    }

    private var camera: some View {
        let foot = control.foot
        return HStack(spacing: 1) {
            button(foot.cameraHint, rest: foot.held == .following ? look.high : look.dim) {
                control.press(foot: .camera)
            } content: {
                HStack(spacing: 5) {
                    Icon(eye(foot.held), 12)
                    Words(foot.camera, 13)
                }
                .padding(.horizontal, 7)
            }
            small("Zoom out (−)", .minus, 11) { control.press(foot: .zoomOut) }
            button("Full size (1)") {
                control.press(foot: .fullSize)
            } content: {
                Line(foot.zoom, 13, isCode: true)
                    .monospacedDigit()
                    .padding(.horizontal, 7)
                    .frame(minWidth: 40)
            }
            small("Zoom in (+)", .plus, 11) { control.press(foot: .zoomIn) }
            small("Fit everything (0)", .maximize, 11) { control.press(foot: .fit) }
            small(foot.cardsHint, foot.hasOpenCard ? .chevronsDownUp : .chevronsUpDown, 12) {
                control.press(foot: .cards)
            }
            look.line
                .frame(width: 1, height: 14)
                .padding(.horizontal, 4)
            small("Activity (L)", .activity, 12) {
                control.close()
                map.toggleFeed()
            }
            .overlay(alignment: .topTrailing) {
                if let unread { badge(unread) }
            }
            small("Shortcuts (?)", .keyboard, 12) {
                control.close()
                map.toggleKeys()
            }
        }
        .fixedSize()
    }

    private func eye(_ held: FleetHeld) -> Glyph {
        switch held {
        case .still: .eyeOff
        case .steered: .crosshair
        case .following: .eye
        }
    }

    private func badge(_ count: String) -> some View {
        // 15 px, drawn at .85 around its middle.
        Text(verbatim: count)
            .font(.geist(8.5))
            .foregroundStyle(rgb(0x1a1a1a))
            .padding(.horizontal, 3.4)
            .frame(minWidth: 12.75, minHeight: 12.75, maxHeight: 12.75)
            .background(box(3.4).fill(FleetInk.amber))
            .fixedSize()
            .offset(x: 1.9, y: -0.9)
            .allowsHitTesting(false)
    }

    private func small(
        _ hint: String, _ glyph: Glyph, _ size: CGFloat, _ action: @escaping @MainActor () -> Void
    ) -> some View {
        button(hint, action: action) { Icon(glyph, size).frame(width: 24) }
    }

    private func button(
        _ hint: String,
        rest: Color? = nil,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        Press(hint, radius: 5, hint: hint, action: action) { isHovered in
            content()
                .foregroundStyle(isHovered ? look.high : rest ?? look.dim)
                .frame(height: 24)
                .background(box(5).fill(isHovered ? look.srf2 : .clear))
        }
    }
}
