import FleetifyCore
import SwiftUI

extension View {
    /// Notes where in the window the button is that opens `what`.
    func opens(_ what: ComposerModel.Open, in composer: ComposerModel) -> some View {
        background {
            if composer.open == what {
                Color.clear.onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    composer.openerFrame = $0
                }
            }
        }
    }

    /// Notes where in the window what is open is.
    func isOpen(in composer: ComposerModel) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
            composer.openFrame = $0
        }
    }
}

// MARK: The buttons after the field

/// A button that is quiet until the pointer is on it, or its menu is open.
struct Tool<Menu: View>: View {
    let composer: ComposerModel
    let which: ComposerModel.Open
    let title: String
    let icon: Glyph
    @ViewBuilder let menu: Menu
    private var moved: CGFloat = 0
    private var isSmall = false
    /// Whether one of the MCP servers needs the user, and whether it failed.
    private var trouble: Bool?

    @Environment(\.look) private var look

    init(
        composer: ComposerModel, which: ComposerModel.Open, title: String, icon: Glyph,
        @ViewBuilder menu: () -> Menu
    ) {
        self.composer = composer
        self.which = which
        self.title = title
        self.icon = icon
        self.menu = menu()
    }

    /// Its menu stands so far from where it would.
    func menuMoved(by way: CGFloat) -> Tool {
        var tool = self
        tool.moved = way
        return tool
    }

    /// Has a dot while one of these needs the user.
    func marked(_ troubles: [ServerTrouble]) -> Tool {
        var tool = self
        tool.trouble = troubles.isEmpty ? nil : troubles.contains { $0.hasFailed }
        return tool
    }

    /// As it is in the row under the field, on Fleet's map.
    func small() -> Tool {
        var tool = self
        tool.isSmall = true
        return tool
    }

    var body: some View {
        let isOpen = composer.open == which
        let (size, radius): (CGFloat, CGFloat) = isSmall ? (26, 7) : (28, 8)
        Press(title, radius: radius, ring: .soft, hint: isOpen ? nil : title) {
            composer.turn(which)
        } content: { isHovered in
            let isOn = isOpen || isHovered
            Icon(icon, isSmall ? 15 : 16, stroke: 1.9)
                .foregroundStyle(isOn ? look.high : isSmall ? look.low : look.dim)
                .frame(width: size, height: size)
                .background(box(radius).fill(look.ink(isOn ? 0.07 : 0)))
                .moves(Motion.Easing.ease.animation(0.15), with: isOn)
                .overlay(alignment: .topTrailing) {
                    if let trouble {
                        TroubleDot(hasFailed: trouble, size: 5, ground: look.theme.color.surface.sidebar)
                            .padding(6)
                    }
                }
        }
        .opens(which, in: composer)
        .overlay(alignment: which == .attach ? .bottomLeading : .bottomTrailing) {
            if isOpen { menu.offset(x: moved, y: -size - 6) }
        }
    }
}

/// What the button at the end of the row does: it sends, queues or stops, and
/// with nothing to send it listens.
struct PrimaryButton: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        let does = composer.state.does
        let mic = composer.state.dictation.mic
        // Without dictation it is Send, at rest.
        let isIdle = mic == nil && (does == .listen || does == .nothing)
        Press(mic?.name ?? name(does), radius: 8, ring: .soft, hint: mic?.title ?? title(does)) {
            if mic == nil { composer.act { $0.submit() } } else { composer.dictate() }
        } content: { isHovered in
            let isOn = isHovered && !isIdle
            Group {
                if let mic {
                    Dictates(does: mic.does, isOn: isOn)
                } else {
                    shown(does, isOn)
                        .foregroundStyle(color(does, isOn))
                        .frame(width: 28, height: 28)
                        .background { ground(does, isOn) }
                }
            }
            .moves(Motion.Easing.ease.animation(0.18), with: isOn)
        }
        .disabled(isIdle)
    }

    /// In the light theme the arrow stands on a dark key.
    private func isKey(_ does: ComposerDoes) -> Bool { !look.isDark && (does == .send || does == .queue) }

    private func name(_ does: ComposerDoes) -> String {
        switch does {
        case .queue: "Queue"
        case .stop: "Stop"
        default: "Send"
        }
    }

    private func title(_ does: ComposerDoes) -> String {
        switch does {
        case .queue: "Queue (Enter): sends when this turn ends"
        case .stop: "Stop (Esc)"
        default: "Send (Enter)"
        }
    }

    private func color(_ does: ComposerDoes, _ isOn: Bool) -> Color {
        switch does {
        case .listen, .nothing: look.dim
        case .stop: isOn ? Self.red : look.high
        case .send, .queue: isKey(does) ? .white : look.high
        }
    }

    fileprivate static let red = rgb(0xf06e6e)

    @ViewBuilder
    private func shown(_ does: ComposerDoes, _ isOn: Bool) -> some View {
        switch does {
        case .stop:
            ZStack {
                box(10).strokeBorder(isOn ? Self.red.opacity(0.45) : look.ink(0.18), lineWidth: 1.5)
                    .frame(width: 20, height: 20)
                box(0.67).fill(isOn ? Self.red : look.high).frame(width: 6, height: 6)
            }
        case .queue: Icon(.clock, 16, stroke: 1.9).modifier(TurnsIn()).id(Glyph.clock)
        default: Icon(.arrowUp, 16, stroke: 1.9).modifier(TurnsIn()).id(Glyph.arrowUp)
        }
    }

    @ViewBuilder
    private func ground(_ does: ComposerDoes, _ isOn: Bool) -> some View {
        if isKey(does) {
            let colors = isOn ? [rgb(0x2e2e30), rgb(0x1d1d20)] : [rgb(0x2c2c2e), rgb(0x1c1c1e)]
            box(8)
                .fill(LinearGradient(colors: colors, startPoint: .top, endPoint: .bottom))
                .shadows(
                    [TokenShadow(.white.opacity(0.14), y: 1, inset: true), TokenShadow(.black.opacity(0.25), y: 1, blur: 2)],
                    radius: 8
                )
        } else {
            box(8).fill(does == .stop ? Self.red.opacity(isOn ? 0.08 : 0) : look.ink(isOn ? 0.07 : 0))
        }
    }
}

/// The same button while it has to do with dictation.
private struct Dictates: View {
    let does: Mic
    let isOn: Bool

    @Environment(\.look) private var look

    var body: some View {
        switch does {
        case .rests:
            Icon(.mic, 16, stroke: 1.9)
                .modifier(TurnsIn())
                .foregroundStyle(isOn ? look.high : look.dim)
                .on(look.ink(isOn ? 0.07 : 0))
        case .listens: Wave(color: PrimaryButton.red).on(rgb(0xe85454, 0.12))
        case .writes: Loader(size: 16, stroke: 1.9, color: look.med).on(.clear)
        }
    }
}

extension View {
    /// In the middle of the button, over its `fill`.
    fileprivate func on(_ fill: Color) -> some View {
        fixedSize()
            .frame(width: 28, height: 28)
            .background(box(8).fill(fill))
    }
}

/// An icon that takes the place of the one before: it grows and turns in.
private struct TurnsIn: ViewModifier {
    @State private var isThere = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let shown = isThere || reduceMotion
        content
            .scaleEffect(shown ? 1 : 0.6)
            .rotationEffect(.degrees(shown ? 0 : -20))
            .opacity(shown ? 1 : 0)
            .onAppear { withAnimation(Motion.Easing.glide.animation(0.22)) { isThere = true } }
    }
}

// MARK: The menus

/// What the composer's menus are on. They come in over their button.
struct ComposerMenu<Content: View>: View {
    static var width: CGFloat { 300 }

    let composer: ComposerModel
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .padding(5)
            .composerFloat(width: Self.width)
            .isOpen(in: composer)
            .fixedSize(horizontal: false, vertical: true)
            .comesIn(Motion.Easing.glide.animation(0.18), from: CGSize(width: 0, height: 5))
    }
}

extension View {
    /// The surface of the composer's menus and of the run panel.
    func composerFloat(width: CGFloat) -> some View { modifier(ComposerFloat(width: width)) }
}

private struct ComposerFloat: ViewModifier {
    let width: CGFloat

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .frame(width: width - 2, alignment: .leading)
            .onCard(radius: 12, look.theme.color.surface.popover, line: look.ink(0.1))
            .shadows([TokenShadow(.black.opacity(0.6), y: 18, blur: 44, spread: -14)], radius: 12)
    }
}

/// A row of the menus, with a key at its end.
private struct ComposerItem: View {
    let name: String
    var icon: Glyph?
    var key = ""
    /// A colour of its own.
    var color: Color?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Press(name, radius: 7, action: action) { isHovered in
            HStack(spacing: 9) {
                if let icon { Icon(icon, 12, stroke: 1.75).foregroundStyle(look.dim) }
                Line(name, Typography.Size.s12_5)
                    .foregroundStyle(color ?? (isHovered ? look.high : look.med))
                    .frame(maxWidth: .infinity, alignment: .leading)
                Line(key, Typography.Size.s12_5).foregroundStyle(look.dim)
            }
            .padding(.horizontal, 9)
            .frame(minHeight: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
        }
        .opacity(isEnabled ? 1 : 0.5)
    }
}

struct AttachMenu: View {
    private static let sources: [(DraftSource, String)] = [
        (.local, "Local folder"), (.git, "Clone from Git"), (.remote, "Remote SSH"), (.container, "Docker container"),
    ]

    let composer: ComposerModel
    /// Starts a session from one of the sources, where that can be done here.
    var starts: (@MainActor (DraftSource) -> Void)?

    @Environment(\.look) private var look

    var body: some View {
        let canWrite = !composer.state.isLocked
        ComposerMenu(composer: composer) {
            ComposerItem(name: "Attach a file or image…") {
                composer.pick { composer.askForFiles() }
            }
            if canWrite, composer.choices.hasFolder {
                ComposerItem(name: "Mention a file", key: "@") { start { $0.mention() } }
            }
            if canWrite {
                ComposerItem(name: "Run a command", key: "/") { start { $0.command() } }
            }
            if let starts {
                look.ink(0.07)
                    .frame(height: 1)
                    .padding(.vertical, 4)
                    .padding(.horizontal, 6)
                ForEach(Self.sources, id: \.0) { source, name in
                    ComposerItem(name: name) { composer.pick { starts(source) } }
                }
            }
        }
    }

    private func start(_ action: (Composer) -> Void) {
        composer.pick {
            composer.act(action)
            composer.focus()
        }
    }
}

/// How an MCP server stands that needs the user.
private struct TroubleDot: View {
    let hasFailed: Bool
    let size: CGFloat
    /// What it is on, which parts it from what is under it.
    let ground: Color

    var body: some View {
        Circle()
            .fill(rgb(hasFailed ? 0xe86e6e : 0xd6aa5a))
            .frame(width: size, height: size)
            .background(Circle().fill(ground).padding(-2))
            .accessibilityHidden(true)
    }
}

struct MoreMenu: View {
    let app: AppModel
    let composer: ComposerModel

    @Environment(\.look) private var look

    private static let views: [(ChatView, String)] = [
        (.normal, "Normal"), (.thinking, "Thinking"), (.verbose, "Verbose"), (.summary, "Summary"),
    ]
    private static let styles: [(ChatStyle, String)] = [
        (.reading, "Reading"), (.clean, "Clean"), (.focused, "Focused"),
    ]

    var body: some View {
        ComposerMenu(composer: composer) {
            if !app.troubles.isEmpty {
                ForEach(app.troubles, id: \.name) { row($0) }
                look.line.frame(height: 1).padding(.vertical, 3).padding(.horizontal, 8)
            }
            if composer.choices.hasEnhancer { enhance }
            let reads = app.chatReads
            choice("Transcript view", Self.views, reads.view) { app.read(as: ChatReads(style: reads.style, view: $0)) }
            choice("Chat style", Self.styles, reads.style) { app.read(as: ChatReads(style: $0, view: reads.view)) }
        }
    }

    /// A server that needs the user. It leads to the settings.
    private func row(_ trouble: ServerTrouble) -> some View {
        Press(trouble.says, radius: 7, hint: trouble.hint) {
            composer.pick { app.openSettings(.tools) }
        } content: { isHovered in
            HStack(spacing: 8) {
                DetailSign(icon: trouble.mark, size: 14)
                    .frame(width: 12)
                    .overlay(alignment: .bottomTrailing) {
                        TroubleDot(hasFailed: trouble.hasFailed, size: 6, ground: look.theme.color.surface.float)
                            .offset(x: 3, y: 2)
                    }
                Line(trouble.says, Typography.Size.s12_5)
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Line(trouble.act, Typography.Size.s11_5)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .fixedSize()
            }
            .padding(.horizontal, 9)
            .frame(minHeight: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.05 : 0)))
        }
    }

    @ViewBuilder private var enhance: some View {
        let isUnderway = composer.state.enhanced == .underway
        ComposerItem(
            name: isUnderway ? "Enhancing…" : "Enhance prompt", icon: .wand, key: "⌘I",
            color: isUnderway ? rgb(0x60a5fa, 0.95) : nil
        ) {
            composer.pick { composer.act { $0.enhance() } }
        }
        .disabled(!composer.state.canEnhance && !isUnderway)
        .help(composer.choices.isLinked ? "Enhance isn't available for a session from a terminal." : "")
    }

    private func choice<Value: Equatable>(
        _ name: String, _ options: [(Value, String)], _ picked: Value, pick: @escaping (Value) -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Line(name, Typography.Size.s11).foregroundStyle(look.dim)
            Segments(options: options.map { Segment(id: $0.1, name: $0.1, isPicked: $0.0 == picked) }) { option in
                if let option = options.first(where: { $0.1 == option.id }) { pick(option.0) }
            }
            .padding(.horizontal, -2)
        }
        .padding(.top, 6)
        .padding(.horizontal, 6)
        .padding(.bottom, 4)
    }
}
