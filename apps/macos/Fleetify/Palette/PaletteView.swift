import FleetifyCore
import SwiftUI

/// The command palette (`command-palette.tsx`): goes to a session or a page, and
/// gives an agent a task from anywhere. Its keys are the window's.
struct PaletteView: View {
    static let width: CGFloat = 640
    private static let radius: CGFloat = 14
    /// How high the field is, a task's, and what is said at the bottom.
    private static let top: CGFloat = 52
    private static let taskHeight: CGFloat = 44
    private static let foot: CGFloat = 32

    let app: AppModel
    @Bindable var palette: PaletteModel
    let window: CGSize

    private enum Field { case query, task }

    @FocusState private var focus: Field?
    @Environment(\.look) private var look

    var body: some View {
        ZStack(alignment: .top) {
            look.theme.color.surface.page.opacity(0.4)
                .contentShape(Rectangle())
                .onTapGesture { app.closePalette() }
                .accessibilityHidden(true)
                .comesIn(Motion.Easing.ease.animation(0.14))
            panel
                .padding(.top, window.height * 0.14)
                .comesIn(Motion.Easing.arrive.animation(0.16), from: CGSize(width: 0, height: -6))
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel("Command palette")
        .task { await palette.follow() }
        .onAppear { takeKeyboard() }
        .onChange(of: palette.task) { focus = current }
        .onChange(of: app.dialog == nil) {
            // The dialog had the keyboard, which this may not have noticed.
            if app.dialog == nil { takeKeyboard() }
        }
    }

    /// Not at once: what had it is turned off just now, and would take it along.
    private func takeKeyboard() {
        focus = nil
        Task { focus = current }
    }

    /// The field that is written in now.
    private var current: Field { palette.task == nil ? .query : .task }

    private var panel: some View {
        let others = 2 + Self.top + Self.foot + (palette.task == nil ? 0 : Self.taskHeight)
        let shadow = look.pick(
            dark: TokenShadow(.black.opacity(0.75), y: 30, blur: 80, spread: -24),
            light: TokenShadow(.black.opacity(0.28), y: 24, blur: 64, spread: -20)
        )
        return VStack(spacing: 0) {
            top
            if let task = palette.task { row(for: task) }
            list(room: min(window.height * 0.72, 560) - others)
            foot
        }
        .frame(width: min(window.width - 32, Self.width) - 2)
        // Today it is see-through over a blur. Without that, what is behind it would
        // be read along with the list.
        .onCard(radius: Self.radius, look.theme.color.surface.sidebar, line: look.theme.color.border.strong)
        .shadows([shadow], radius: Self.radius)
        // A press on it isn't one on what is around it.
        .contentShape(box(Self.radius))
        .onTapGesture {}
    }

    // MARK: The fields

    private var top: some View {
        HStack(spacing: 10) {
            Icon(.search, 15)
            field("Find a session or run a command…", $palette.query, 15).focused($focus, equals: .query)
            PaletteKey("esc")
        }
        .foregroundStyle(look.dim)
        .padding(.horizontal, 14)
        .frame(height: Self.top - 1)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private func field(_ hint: String, _ text: Binding<String>, _ size: CGFloat) -> some View {
        TextField("", text: text, prompt: Text(verbatim: hint).foregroundStyle(look.ghost))
            .textFieldStyle(.plain)
            .font(.geist(size))
            .foregroundStyle(look.high)
            .tint(look.high)
            .accessibilityLabel(hint)
    }

    /// Where a task is written for an agent.
    private func row(for task: PaletteModel.Task) -> some View {
        let canSend = palette.canSend
        let text = canSend ? look.theme.color.surface.sidebar : look.ghost
        return HStack(spacing: 9) {
            Icon(.send, 13)
            Line(task.name, 12.5, .medium)
                .foregroundStyle(look.high)
                .modifier(AsWideAs(most: Self.width / 2 - 10))
                .padding(.trailing, 10)
                .overlay(alignment: .trailing) { look.line.frame(width: 1) }
                .layoutPriority(1)
            field("A task for \(task.name)…", $palette.written, 13.5).focused($focus, equals: .task)
            Press("Send", radius: 7) {
                palette.send()
            } content: { _ in
                HStack(spacing: 6) {
                    Line("Send", 13)
                    PaletteKey("↵", color: text).opacity(0.7)
                }
                .foregroundStyle(text)
                .padding(.horizontal, 10)
                .frame(height: 26)
                .background(box(7).fill(canSend ? look.high : look.ink(0.08)))
            }
            .disabled(!canSend)
            .fixedSize()
        }
        .foregroundStyle(look.dim)
        .padding(.horizontal, 14)
        .frame(height: Self.taskHeight - 1)
        .padding(.bottom, 1)
        .background(look.ink(0.03))
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    // MARK: The rows

    private func list(room: CGFloat) -> some View {
        ScrollViewReader { place in
            AtMost(height: max(room, 0)) {
                VStack(alignment: .leading, spacing: 0) {
                    if palette.look.count == 0 {
                        Line("Nothing matches “\(palette.query)”", 12.5)
                            .foregroundStyle(look.dim)
                            .padding(.horizontal, 12)
                            .frame(maxWidth: .infinity)
                            .frame(height: 75.5)
                    }
                    let sections = palette.look.sections
                    ForEach(Array(sections.enumerated()), id: \.element.name) { nth, section in
                        heading(section.name).padding(.top, nth == 0 ? 0 : 4)
                        ForEach(section.rows, id: \.id) { row in
                            PaletteRowView(app: app, palette: palette, row: row).id(row.id)
                        }
                    }
                }
                .padding(6)
            }
            .onChange(of: palette.reveals) { if let lit = palette.look.lit { place.scrollTo(lit) } }
        }
    }

    private func heading(_ name: String) -> some View {
        Line(name.uppercased(), 13, spacing: 0.04)
            .foregroundStyle(look.ghost)
            .padding(.top, 8)
            .padding(.bottom, 4)
            .padding(.horizontal, 10)
            .accessibilityAddTraits(.isHeader)
    }

    // MARK: What is said of it

    private var foot: some View {
        let isTask = palette.task != nil
        return HStack(spacing: 14) {
            hint(["↑", "↓"], "move")
            hint(["↵"], isTask ? "send" : "run")
            hint(["esc"], isTask ? "back" : "close")
            Line(says, 11).frame(minWidth: 0, maxWidth: .infinity, alignment: .trailing)
        }
        .foregroundStyle(look.ghost)
        .padding(.horizontal, 14)
        .frame(height: Self.foot - 1)
        .padding(.top, 1)
        .overlay(alignment: .top) { look.line.frame(height: 1) }
    }

    private var says: String {
        if let task = palette.task { return "Sending to \(task.name)" }
        if trimmed(palette.query).isEmpty { return "Type to send a task to an agent or stop one" }
        let count = palette.look.count
        return "\(count) \(count == 1 ? "result" : "results")"
    }

    private func hint(_ keys: [String], _ says: String) -> some View {
        HStack(spacing: 4) {
            ForEach(keys, id: \.self) { PaletteKey($0) }
            Line(says, 11)
        }
        .fixedSize()
    }
}

/// A key to press.
private struct PaletteKey: View {
    let key: String
    var color: Color?

    @Environment(\.look) private var look

    init(_ key: String, color: Color? = nil) {
        self.key = key
        self.color = color
    }

    var body: some View { DeskKey(key: key, isFilled: color == nil, color: color, edge: color) }
}

/// A row, which Return runs while it is the picked one.
private struct PaletteRowView: View {
    let app: AppModel
    let palette: PaletteModel
    let row: PaletteRow

    @Environment(\.look) private var look

    var body: some View {
        let isOn = palette.task == nil && palette.look.lit == row.id
        Press(row.title, radius: 8) {
            palette.run(row)
        } content: { _ in
            HStack(spacing: 10) {
                sign.foregroundStyle(row.isDanger ? FleetInk.red : look.ghost).frame(width: 14)
                Line(row.title, 13).modifier(AsWideAs(most: 0.6 * (PaletteView.width - 34))).layoutPriority(1)
                Line(row.about, 11.5)
                    .foregroundStyle(look.ghost)
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                end(isOn).foregroundStyle(look.ghost).fixedSize()
            }
            .foregroundStyle(isOn ? look.high : look.med)
            .padding(.horizontal, 10)
            .frame(height: 34)
            .background(box(8).fill(look.ink(isOn ? 0.075 : 0)))
        }
        // Only the pointer itself picks: rows also come under it as they scroll,
        // and then it is where it was in the window.
        .onContinuousHover(coordinateSpace: .named(Shell.space)) { if case .active(let at) = $0 { moved(to: at) } }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    @State private var pointer: CGPoint?

    private func moved(to point: CGPoint) {
        defer { pointer = point }
        if pointer != nil, pointer != point { palette.point(at: row) }
    }

    @ViewBuilder private var sign: some View {
        if let status = row.status { SessionRing(status: status) } else { Icon(icon, 14, stroke: 1.75) }
    }

    private var icon: Glyph {
        switch row.does {
        case .open: .square
        case .stop(let ids): row.title == "Stop all agents" || ids.count > 1 ? .circleStop : .square
        case .task: .send
        case .go(.fleet): .layoutGrid
        case .go(.routines): .repeat
        case .go(.plugins): .plug
        case .library: .library
        case .settings: .settings
        case .new: .plus
        case .fleet(let asMap): asMap ? .network : .messageSquare
        case .sidebar: .panelLeft
        case .theme:
            switch app.theme {
            case .system: .monitor
            case .light: .sun
            case .dark: .moon
            }
        case .auto: .zap
        }
    }

    @ViewBuilder
    private func end(_ isOn: Bool) -> some View {
        switch row.does {
        case .task: Icon(.chevronRight, 13)
        case .open:
            if isOn {
                HStack(spacing: 4) {
                    PaletteKey("↵")
                    Line("open", 11)
                }
            }
        case .settings: PaletteKey("⌘,")
        case .new: PaletteKey("⌘N")
        case .sidebar: PaletteKey("⇧⌘S")
        default: EmptyView()
        }
    }
}

/// How a session stands, as a ring.
private struct SessionRing: View {
    let status: String

    private static let across: CGFloat = 10

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        switch status {
        case "running": Loader(size: Self.across, stroke: 1.7, color: look.med)
        case "starting": Loader(size: Self.across, stroke: 1.7, color: look.med).opacity(0.5)
        case "error":
            ring(FleetInk.red)
                .overlay {
                    Path { path in
                        let (near, far) = (Self.across * 5.75 / 16, Self.across * 10.25 / 16)
                        path.move(to: CGPoint(x: near, y: near))
                        path.addLine(to: CGPoint(x: far, y: far))
                        path.move(to: CGPoint(x: far, y: near))
                        path.addLine(to: CGPoint(x: near, y: far))
                    }
                    .stroke(FleetInk.red, style: StrokeStyle(lineWidth: Self.line, lineCap: .round))
                }
        case "waiting":
            ring(FleetInk.amber)
                .overlay {
                    TimelineView(.animation(minimumInterval: 1.0 / 20, paused: reduceMotion)) { time in
                        let along = time.date.timeIntervalSinceReferenceDate / 2.2
                        let gone = reduceMotion ? 0 : (1 - cos(2 * .pi * along)) / 2
                        Circle()
                            .fill(FleetInk.amber)
                            .frame(width: Self.across * 5.4 / 16, height: Self.across * 5.4 / 16)
                            .opacity(1 - 0.6 * gone)
                    }
                }
        default: ring(look.dim.opacity(0.42))
        }
    }

    private static let line = across * 1.7 / 16

    private func ring(_ color: Color) -> some View {
        Circle()
            .stroke(color, lineWidth: Self.line)
            .frame(width: Self.across * 13.3 / 16, height: Self.across * 13.3 / 16)
            .frame(width: Self.across, height: Self.across)
    }
}
