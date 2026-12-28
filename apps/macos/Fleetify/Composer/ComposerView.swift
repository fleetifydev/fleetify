import AppKit
import FleetifyCore
import SwiftUI

/// Where a message is written (`chat/chat-input.tsx`): the field with its
/// buttons, over it what the agent asks and what goes with the message, and
/// under it what the message runs with.
struct ComposerView: View {
    let app: AppModel
    let composer: ComposerModel
    /// What the session is going to be, while it isn't started yet.
    var draft: DraftModel?
    /// Fleet's map, if it stands under that, and how large the window is.
    var map: FleetMapModel?
    var window = CGSize.zero
    /// How large the page is, and how much of its width there is for this.
    let page: CGSize
    let room: CGFloat
    /// The widest that it is.
    var column = Typography.Chat.Clean.column
    /// How much of the page's height is for what else stands over and under it.
    var beside: CGFloat = 0

    /// What is free around it.
    private static let side: CGFloat = 16

    /// How high the unit is.
    @State private var height: CGFloat = 0
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var width: CGFloat { max(0, min(room - 2 * Self.side, column)) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            // The session is open outside the app (`chat/external-status-line.tsx`).
            if let says = composer.state.elsewhere {
                Words(says, Typography.Size.s12)
                    .foregroundStyle(look.low)
                    .frame(height: 18)
                    .padding(.horizontal, 4)
                    .frame(width: width, alignment: .leading)
                    .padding(.bottom, 6)
            }
            if let draft {
                SetupRow(app: app, composer: composer, draft: draft, window: page.height)
                    .frame(width: width, alignment: .leading)
                    .padding(.bottom, 8)
            }
            // What opens over the unit lies over it.
            if let onMap = composer.state.onMap, !app.planner.isIdle || onMap.plansNext != nil {
                // Where the unit is at the moment says nothing of the room for it:
                // before anything was said, it goes down as this gets higher.
                let end = page.height - beside - Self.side - height
                FleetPlanned(planner: app.planner, plansNext: onMap.plansNext, end: end)
                    .modifier(OverMap(map: map, cover: .plan))
                    .frame(width: width)
                    .padding(.bottom, 8)
            }
            unit
        }
        .padding(.bottom, Self.side)
        .frame(maxWidth: .infinity)
        // Its texts aren't the page's.
        .environment(\.pageTexts, nil)
    }

    private var unit: some View {
        let bar = map?.talk.bar
        // On the map the box with the field lies over the line under it. Its
        // shadow falls on that, and on the edge.
        let isUnderMap = map != nil && app.fleetKind != .talk
        let isRaised = isUnderMap && (app.activity.isOnMap || composer.state.onMap?.hasSpoken == true)
        let edge = composer.isDropping ? look.ink(0.3) : look.theme.color.border.control
        let hasStroke = !isRaised || composer.isDropping
        return VStack(alignment: .leading, spacing: 0) {
            upper(bar)
                .modifier(Raised(isOn: isRaised))
                .zIndex(1)
            Tray(app: app, composer: composer, width: width)
                .background(isRaised ? look.theme.color.surface.sidebar : .clear)
                .clipShape(UnevenRoundedRectangle(
                    bottomLeadingRadius: isRaised ? 11 : 0, bottomTrailingRadius: isRaised ? 11 : 0,
                    style: .continuous
                ))
        }
        .padding(1)
        // In a very narrow pane it is cut at its end, not at both.
        .frame(width: width, alignment: .leading)
        .background(box(12).fill(hasStroke ? look.theme.color.surface.sidebar : edge))
        .overlay {
            box(12)
                .strokeBorder(
                    hasStroke ? edge : .clear,
                    style: StrokeStyle(lineWidth: 1, dash: composer.isDropping ? [3, 3] : [])
                )
                .allowsHitTesting(false)
        }
        .dropDestination(for: URL.self) { files, _ in
            composer.attach(files)
            return true
        } isTargeted: {
            composer.isOverUnit = $0
        }
        // What opens over the unit stands on its upper edge.
        .overlay(alignment: .top) {
            Color.clear
                .frame(height: 0)
                .overlay(alignment: .bottomLeading) {
                    OverComposer(app: app, composer: composer, width: width, window: page.height)
                }
        }
        // The menu of a branch stands over its name, which is in the line below.
        .overlay(alignment: .bottomLeading) {
            if composer.open == .workBranches, let menu = composer.state.place?.menu {
                let (names, unit) = (composer.branchesFrame, composer.place)
                BranchMenuView(composer: composer, menu: menu)
                    .offset(x: names.minX - unit.minX, y: names.minY - unit.maxY - 6)
            }
        }
        .modifier(OverPulls(app: app, composer: composer, pulls: composer.state.place?.pulls))
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
            composer.place = $0
            height = $0.height
        }
        .tourSpot(.composer, in: app.spots)
        .modifier(OverMap(map: map, cover: .composer))
    }

    /// What is over the line at the unit's end.
    private func upper(_ bar: FleetBar?) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if let map, let bar { FleetBarView(app: app, map: map, bar: bar, window: window) }
            Chips(composer: composer, width: width)
            if composer.isDropping { DropHint() }
            if let question = composer.state.question {
                Opening { QuestionPanel(composer: composer, question: question) }
                    .id(question.id)
            }
            if let permission = composer.state.permission {
                Opening { PermissionPanel(composer: composer, permission: permission, window: page.height) }
                    .id(permission.id)
            }
            row
            if let onMap = composer.state.onMap { FleetHubRow(app: app, composer: composer, onMap: onMap) }
        }
    }

    private var row: some View {
        HStack(alignment: .bottom, spacing: 2) {
            PresenceButton(composer: composer)
                .padding(.bottom, 2)
            let isOnMap = composer.isOnMap
            let choices = composer.choices
            let servers = composer.state.servers == nil ? 0 : composer.serversWidth
            let sandbox = choices.sandbox == nil ? 0 : composer.sandboxWidth
            let tools = choices.toolRules == nil ? 0 : composer.toolsWidth
            let rest = (isOnMap ? 92 : 152) + composer.arrow + servers + sandbox + tools
            ComposerField(composer: composer, width: max(0, width - rest))
            if !isOnMap {
                if let sandbox = choices.sandbox { SandboxButton(composer: composer, sandbox: sandbox) }
                if let rules = choices.toolRules { ToolsButton(composer: composer, rules: rules) }
                if let servers = composer.state.servers { ServersButton(composer: composer, servers: servers) }
                // A menu that is wider than what is free beside it moves back.
                let free = (page.width - width) / 2 + 89
                Tool(composer: composer, which: .attach, title: "Attach, mention a file, run a command", icon: .plus) {
                    AttachMenu(composer: composer)
                }
                .menuMoved(by: min(0, free - ComposerMenu<EmptyView>.width))
                .padding(.bottom, 2)
                Tool(composer: composer, which: .more, title: "More actions", icon: .ellipsis) {
                    MoreMenu(app: app, composer: composer)
                }
                .marked(app.troubles)
                .padding(.bottom, 2)
            }
            EndButton(composer: composer, page: page, free: (page.width - width) / 2 + 9)
                .padding(.leading, 4)
        }
        .padding(8)
        // Without a dictation to start the arrow is gone at once.
        .animation(
            composer.hasArrow && !reduceMotion ? Motion.Easing.glide.animation(0.18) : nil, value: composer.arrow
        )
    }
}

/// Keeps the pointer from Fleet's map where the composer, or what stands on it,
/// is over that.
private struct OverMap: ViewModifier {
    let map: FleetMapModel?
    let cover: FleetCover

    func body(content: Content) -> some View {
        if let map {
            content
                // Only behind it: around it, the shape would keep presses from
                // what opens over the composer.
                .background(Color.clear.contentShape(box(12)).onTapGesture {})
                .pointer(.arrow)
                .liesOver(map, as: cover)
        } else {
            content
        }
    }
}

/// The box with the field while it lies over the line under it. That turns
/// without a branch, which would make the field anew, without the keyboard.
private struct Raised: ViewModifier {
    let isOn: Bool

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        let shadows = [
            TokenShadow(.black.opacity(0.6), y: 18, blur: 50, spread: -12),
            TokenShadow(.black.opacity(0.25), y: 2, blur: 6),
        ]
        content
            .background(
                UnevenRoundedRectangle(topLeadingRadius: 11, topTrailingRadius: 11, style: .continuous)
                    .fill(isOn ? look.theme.color.surface.sidebar : .clear)
                    // The light on its edge is under what is in it: a menu that
                    // opens from there lies over both.
                    .shadows(isOn ? [TokenShadow(look.ink(0.07), y: 1, inset: true)] : [], radius: 11)
            )
            .shadows(isOn ? shadows : [], radius: 11)
    }
}

/// What is open over the unit.
private struct OverComposer: View {
    let app: AppModel
    let composer: ComposerModel
    let width: CGFloat
    /// How high the window is.
    let window: CGFloat

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            if let picking = composer.state.picking {
                PickingPopup(composer: composer, picking: picking, width: width)
            } else if composer.open == .run {
                RunPanel(composer: composer, left: left)
                    .transition(.runPanel)
            } else if composer.open == .mode, let onMap = composer.state.onMap {
                FleetModeMenu(composer: composer, onMap: onMap)
            } else if composer.open == .agent, let card = composer.card, let lately = composer.lately {
                PresenceCardView(composer: composer, card: card, lately: lately, window: window)
            } else if composer.open == .servers, let servers = composer.state.servers, servers.refusal == nil {
                ServersMenu(app: app, composer: composer, servers: servers)
            } else if composer.open == .sandbox, let sandbox = composer.choices.sandbox, sandbox.isOn == nil {
                SandboxMenu(composer: composer, sandbox: sandbox)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .moves(Motion.Easing.easeIn.animation(0.12), with: composer.open == .run)
    }

    /// Where the run panel starts: under Fleet's map, by the button that opens it.
    private var left: CGFloat {
        guard composer.isOnMap else { return 3 }
        return max(0, min(composer.chipFrame.minX - composer.place.minX - 4, width - RunPanel.width))
    }
}

/// A panel over the field. Its height opens; it closes at once.
private struct Opening<Content: View>: View {
    @ViewBuilder let content: Content

    @State private var isOpen = false

    var body: some View {
        Unfold(isOpen: isOpen, height: Motion.Easing.arrive.animation(0.24)) { content }
            .onAppear { isOpen = true }
    }
}

private struct DropHint: View {
    @Environment(\.look) private var look

    var body: some View {
        Line("Drop files here", Typography.Size.s13)
            .foregroundStyle(look.low)
            .frame(maxWidth: .infinity)
            .padding(17.5)
            .overlay(box(9).strokeBorder(look.ink(0.18), style: StrokeStyle(lineWidth: 1.5, dash: [4.5, 4.5])))
            .padding(8)
    }
}

// MARK: What goes with the message

/// The files that go with the message, and the message that waits.
private struct Chips: View {
    let composer: ComposerModel
    let width: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let state = composer.state
        if state.question == nil, !state.files.isEmpty || state.queued != nil {
            Wrapped(gap: 6) {
                ForEach(state.files, id: \.number) { file in
                    if case .image = file.kind, let picture = composer.picture(file) {
                        ImageChip(name: file.name, picture: picture) { remove(file) }
                    } else {
                        FileChip(file: file) { remove(file) }
                    }
                }
                if let queued = state.queued {
                    QueuedChip(composer: composer, queued: queued)
                        .modifier(AsWideAs(most: min(width - 30, 420)))
                }
            }
            .padding(.top, 12)
            .padding(.horizontal, 14)
        }
    }

    private func remove(_ file: ComposerFile) {
        composer.act { $0.removeFile(file: file.number) }
    }
}

/// A file, or an element of a web page that the message is about.
private struct FileChip: View {
    let file: ComposerFile
    let remove: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let (isElement, isCode) = if case .element(let isCode) = file.kind { (true, isCode) } else { (false, false) }
        HStack(spacing: 6) {
            Icon(isElement ? .squareMousePointer : .fileText, 13, stroke: 1.8).foregroundStyle(look.dim)
            Line(file.name, isCode ? 11.5 : Typography.Size.s12, isCode: isCode).foregroundStyle(look.med)
            Cross(name: isElement ? "Remove this element" : "Remove \(file.name)", action: remove)
        }
        .chip(look.ink(0.06))
        .modifier(AsWideAs(most: 240))
        .help(file.about)
    }
}

private struct ImageChip: View {
    let name: String
    let picture: NSImage
    let remove: @MainActor () -> Void

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        Image(nsImage: picture)
            .resizable()
            .interpolation(.high)
            .scaledToFill()
            .frame(width: 44, height: 44)
            .background(look.ink(0.06))
            .clipShape(box(9))
            .accessibilityLabel(name)
            .overlay(alignment: .topTrailing) {
                Press("Remove \(name)", radius: 5, action: remove) { _ in
                    Icon(.x, 10, stroke: 2.2)
                        .foregroundStyle(.white)
                        .frame(width: 16, height: 16)
                        .background(box(5).fill(.black.opacity(0.65)))
                }
                .opacity(isHovered ? 1 : 0)
                .padding(3)
            }
            .hovers($isHovered)
            .help(name)
    }
}

/// The message that goes out when the turn that runs ends.
private struct QueuedChip: View {
    let composer: ComposerModel
    let queued: QueuedMessage

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            Icon(.clock, 12).foregroundStyle(look.dim)
            Press(
                "Edit the queued message", radius: 4,
                hint: "Queued, sends when this turn ends:\n\(queued.text)\n\nClick to edit"
            ) {
                composer.act { $0.editQueued() }
                composer.focus()
            } content: { isHovered in
                HStack(spacing: 6) {
                    Line("Queued", Typography.Size.s12, .medium).foregroundStyle(look.med).fixedSize()
                    Line(queued.words, Typography.Size.s12).foregroundStyle(isHovered ? look.high : look.low)
                }
            }
            Cross(name: "Drop the queued message") { composer.act { $0.dropQueued() } }
        }
        .chip(look.ink(0.045))
    }
}

/// The button that takes a chip away.
private struct Cross: View {
    let name: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 5, action: action) { isHovered in
            Icon(.x, 11)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: 18, height: 18)
                .background(box(5).fill(look.ink(isHovered ? 0.1 : 0)))
        }
    }
}

extension View {
    fileprivate func chip(_ fill: Color) -> some View {
        padding(.leading, 8)
            .padding(.trailing, 5)
            .frame(height: 26)
            .background(box(8).fill(fill))
    }
}

/// Things in a row that goes on below when it is full, each in the middle of its
/// row's height.
struct Wrapped: Layout {
    let gap: CGFloat
    /// It is as wide as what it holds, not as all the room there is.
    var isSnug = false
    /// Each row is in the middle.
    var isCentered = false
    /// The room between its rows, where that is another.
    var below: CGFloat?

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let rows = rows(of: subviews, within: proposal.width ?? .infinity)
        let height = rows.reduce(0) { $0 + $1.height } + (below ?? gap) * CGFloat(max(0, rows.count - 1))
        let widest = rows.map(\.width).max() ?? 0
        return CGSize(width: isSnug ? widest : proposal.width ?? widest, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        var y = bounds.minY
        for row in rows(of: subviews, within: bounds.width) {
            var x = bounds.minX + (isCentered ? (bounds.width - row.width) / 2 : 0)
            for (nth, size) in row.parts {
                let place = CGPoint(x: x, y: y + (row.height - size.height) / 2)
                subviews[nth].place(at: place, proposal: ProposedViewSize(size))
                x += size.width + gap
            }
            y += row.height + (below ?? gap)
        }
    }

    private struct Row {
        var parts: [(Int, CGSize)] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func rows(of subviews: Subviews, within width: CGFloat) -> [Row] {
        var rows = [Row()]
        for (nth, view) in subviews.enumerated() {
            let size = view.sizeThatFits(ProposedViewSize(width: width.isFinite ? width : nil, height: nil))
            // What it was just as wide as may have been rounded since.
            let isFull = rows.last.map { !$0.parts.isEmpty && $0.width + gap + size.width > width + 0.01 }
            if isFull == true { rows.append(Row()) }
            let at = rows.count - 1
            rows[at].width += size.width + (rows[at].parts.isEmpty ? 0 : gap)
            rows[at].height = max(rows[at].height, size.height)
            rows[at].parts.append((nth, size))
        }
        return rows
    }
}
