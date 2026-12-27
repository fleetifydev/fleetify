import AppKit
import FleetifyCore
import SwiftUI

// The small parts of the control centre: its colours, signs and keys, and the
// tiles that change how an agent works.

enum DeskInk {
    /// The colour of what calls for the user.
    @MainActor
    static func alarm(_ tone: FleetDeskTone, _ look: Look) -> Color? {
        switch tone {
        case .warning: FleetInk.amber
        case .bad: look.theme.color.error.text
        case .plain, .active: nil
        }
    }
}

/// A key to press (`.fr-kbd`).
struct DeskKey: View {
    let key: String
    var isFilled = false
    /// Colours of its own.
    var color: Color?
    var fill: Color?
    var edge: Color?

    @Environment(\.look) private var look

    var body: some View {
        Words(key, 10, .semibold)
            .foregroundStyle(color ?? look.dim)
            .fixedSize()
            .padding(.horizontal, 4)
            .frame(minWidth: 14, minHeight: 14, maxHeight: 14)
            .onCard(radius: 4, fill ?? (isFilled ? look.srf : .clear), line: edge ?? look.theme.color.border.strong)
            .accessibilityHidden(true)
    }
}

// MARK: Signs

/// The icon of a row, or of its details.
struct DeskSign: View {
    enum Place {
        case row
        /// Over the details of a row.
        case head
        /// Over its figures, where a logo is as large as in the row.
        case report
    }

    let sign: FleetDeskSign
    let place: Place

    @Environment(\.look) private var look

    var body: some View {
        switch sign {
        case .state(let standing): DeskState(standing: standing, across: place == .row ? 12 : 13)
        case .tool(let id): Logo(tool: id, size: place == .head ? 14 : 13)
        case .fleet:
            LogoMark(size: place == .head ? 14 : 12).foregroundStyle(place == .row ? look.dim : look.high)
        case .command: Icon(.cornerDownLeft, place == .row ? 11 : 13)
        case .new: Icon(.plus, 13)
        case .message: Icon(.messageSquare, 13)
        case .stop: Icon(.square, 13)
        case .archive: Icon(.archive, 13)
        case .fit: Icon(.maximize, 13)
        case .camera: Icon(.crosshair, 13)
        case .rules: Icon(.fileText, 13)
        case .effort: Icon(.gauge, 13)
        case .mode, .defaultModel, .model: Icon(.sparkles, 13)
        case .settings: Icon(.settings2, 13)
        case .project: Icon(.folderGit, 13)
        case .server: Icon(.plug, 13)
        case .key: Icon(.circleDot, 13)
        }
    }
}

/// How an agent stands, as the sidebar has it: a ring with what is in it
/// (`AgentStatusIcon`).
struct DeskState: View {
    let standing: FleetStanding
    let across: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let size = max(across - 2, 10)
        let unit = size / 16
        Group {
            switch standing {
            case .working: Spinner(size: size, stroke: 1.7, color: look.med)
            case .done: ring(unit, look.dim.opacity(0.42))
            case .failed:
                ring(unit, FleetInk.red).overlay {
                    Path { path in
                        path.move(to: CGPoint(x: 5.75 * unit, y: 5.75 * unit))
                        path.addLine(to: CGPoint(x: 10.25 * unit, y: 10.25 * unit))
                        path.move(to: CGPoint(x: 10.25 * unit, y: 5.75 * unit))
                        path.addLine(to: CGPoint(x: 5.75 * unit, y: 10.25 * unit))
                    }
                    .stroke(FleetInk.red, style: StrokeStyle(lineWidth: 1.7 * unit, lineCap: .round))
                }
            case .needs: ring(unit, FleetInk.amber).overlay { WaitingDot(size: size, color: FleetInk.amber) }
            }
        }
        .frame(width: size, height: size)
        .frame(width: across, height: across)
        .accessibilityHidden(true)
    }

    private func ring(_ unit: CGFloat, _ color: Color) -> some View {
        Circle()
            .stroke(color, lineWidth: 1.7 * unit)
            .frame(width: 13.3 * unit, height: 13.3 * unit)
            .frame(width: 16 * unit, height: 16 * unit)
    }
}

/// The dot of what waits for the user. It fades and comes back: Core Animation
/// sees to it, so the app has nothing to do for it.
private struct WaitingDot: NSViewRepresentable {
    let size: CGFloat
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> WaitingDotView { WaitingDotView() }

    func updateNSView(_ view: WaitingDotView, context _: Context) {
        view.show(size: size, color: NSColor(color), waits: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: WaitingDotView, context _: Context) -> CGSize? {
        CGSize(width: size, height: size)
    }
}

private final class WaitingDotView: NSView {
    private let dot = CALayer()
    private var waits = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(dot)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(size: CGFloat, color: NSColor, waits: Bool) {
        let radius = 2.7 * size / 16
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        dot.frame = CGRect(x: size / 2 - radius, y: size / 2 - radius, width: 2 * radius, height: 2 * radius)
        dot.cornerRadius = radius
        dot.backgroundColor = color.cgColor
        CATransaction.commit()
        self.waits = waits
        wait()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A layer forgets its animations when it leaves a window.
        wait()
    }

    private func wait() {
        guard waits, window != nil else { return dot.removeAnimation(forKey: "wait") }
        guard dot.animation(forKey: "wait") == nil else { return }
        let along = CAMediaTimingFunction(controlPoints: 0.42, 0, 0.58, 1)
        let wait = CAKeyframeAnimation(keyPath: "opacity")
        wait.values = [1, 0.4, 1]
        wait.keyTimes = [0, 0.5, 1]
        wait.timingFunctions = [along, along]
        wait.duration = 2.2
        wait.repeatCount = .infinity
        dot.add(wait, forKey: "wait")
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

// MARK: How an agent works

/// What an agent may do without asking, its effort and its budget
/// (`fleet/card-controls.tsx`).
struct DeskTiles: View {
    private static let select = ChoiceShape(
        above: 0, before: 11, after: 14, radius: 6, size: 13, arrow: 0, isWide: true, isBare: true
    )

    let app: AppModel
    let control: FleetControlModel
    @Bindable var tiles: FleetTilesModel
    let focus: FocusState<FleetControlModel.Field?>.Binding

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                if let mode = tiles.mode {
                    DeskTile(name: "Permissions") { ChoiceField(app: app, choices: mode, shape: Self.select) }
                }
                DeskTile(name: "Effort") { ChoiceField(app: app, choices: tiles.effort, shape: Self.select) }
                DeskTile(name: "Budget") { budget }
                // There is room for three, also where there are only two.
                if tiles.mode == nil { Color.clear.frame(maxWidth: .infinity, maxHeight: 0) }
            }
            if let note = tiles.note {
                Line(note.text, 11.5)
                    .foregroundStyle(note.isBad ? FleetInk.red : look.med)
                    .comesIn(Motion.Easing.ease.animation(0.2))
                    .id(note.nth)
            }
        }
    }

    private var budget: some View {
        HStack(spacing: 4) {
            Line(tiles.controls.used, 12)
                .monospacedDigit()
                .foregroundStyle(look.dim)
                .fixedSize()
            TextField("", text: $tiles.cap, prompt: Text(verbatim: "no cap").foregroundStyle(look.ghost))
                .textFieldStyle(.plain)
                .font(.geist(10.5))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused(focus, equals: .cap)
                .onSubmit { focus.wrappedValue = nil }
                .accessibilityLabel("Budget in dollars")
                .takesPresses(of: .cap, in: control)
        }
        .frame(height: 19.5)
    }
}

private struct DeskTile<Value: View>: View {
    let name: String
    @ViewBuilder let value: Value

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Line(name, 10.5, spacing: 0.02).foregroundStyle(look.ghost)
            value
        }
        .padding(EdgeInsets(top: 6, leading: 8, bottom: 7, trailing: 8))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            box(8)
                .fill(isHovered ? look.srf2 : look.srf)
                .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
        .onHover { isHovered = $0 }
    }
}

extension View {
    /// Tells the control centre where this field is in the window, so that a
    /// press there leaves it the keyboard.
    func takesPresses(of field: FleetControlModel.Field, in control: FleetControlModel) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { control.places[field] = $0 }
            .onDisappear { control.places[field] = nil }
    }
}
