import AppKit
import FleetifyCore
import SwiftUI

/// The terminals of a session (`workspace/panes/terminal-view.tsx`).
struct TerminalsPane: View {
    let app: AppModel
    let shells: ShellsModel
    /// How large their letters are.
    let letters: UInt8

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            if shells.all.count > 1 || shells.renamed != nil { strip }
            if let shown = shells.shown {
                TerminalPane(terminal: shown, startsFocused: shells.takesKeyboard, letters: letters)
                    // Another session's doesn't take it from the composer.
                    .onAppear { shells.takesKeyboard = false }
                    .id(ObjectIdentifier(shown))
                    .overlay(alignment: .bottom) {
                        if shells.ended.contains(shells.front) { again.padding(.bottom, 18) }
                    }
            }
        }
    }

    /// The terminals as chips, once there are several.
    private var strip: some View {
        HStack(spacing: 4) {
            ForEach(shells.all, id: \.id) { shell in
                if shells.renamed == shell.id {
                    ShellName(shells: shells)
                } else {
                    ShellChip(app: app, shells: shells, shell: shell)
                }
            }
            Press("New terminal", radius: 7, hint: "New terminal") {
                shells.add()
            } content: { isHovered in
                Icon(.plus, 13)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 26, height: 26)
                    .background(box(7).fill(look.ink(isHovered ? 0.085 : 0)))
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .frame(height: 37)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private var again: some View {
        Press("Restart terminal", radius: 15) {
            shells.restart()
        } content: { _ in
            HStack(spacing: 7) {
                Icon(.rotate, 13)
                Line("Restart terminal", 12.5, .medium)
            }
            .foregroundStyle(look.high)
            .padding(.horizontal, 12)
            .frame(height: 30)
            .background(box(15).fill(look.theme.color.surface.float))
            .shadows(look.theme.shadow.floatRing, radius: 15)
        }
    }
}

private struct ShellChip: View {
    let app: AppModel
    let shells: ShellsModel
    let shell: TerminalShell

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        let isFront = shells.front == shell.id
        let isLit = isFront || isHovered
        HStack(spacing: 7) {
            Circle()
                .fill(shells.ended.contains(shell.id) ? look.ghost : rgb(0x5fbf7a))
                .frame(width: 6, height: 6)
            Line(shell.name, 13)
            if isLit {
                Press("Close terminal", radius: 4) {
                    app.closeShell(shell.id, of: shells)
                } content: { isHovered in
                    Icon(.x, 11).foregroundStyle(isHovered ? look.high : look.dim)
                }
            }
        }
        .foregroundStyle(isLit ? look.high : look.dim)
        .padding(.horizontal, 9)
        .frame(height: 26)
        .background(box(7).fill(look.ink(isFront ? 0.085 : 0)))
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { shells.startRenaming(shell.id) }
        .onTapGesture { shells.show(shell.id) }
        .onHover { isHovered = $0 }
        .modifier(AsWideAs(most: 200))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(shell.name)
        .accessibilityAddTraits(.isButton)
    }
}

/// The name of a terminal while it is changed.
private struct ShellName: View {
    @Bindable var shells: ShellsModel

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        // With the keyboard, AppKit selects all of it.
        TextField("", text: $shells.typed)
            .textFieldStyle(.plain)
            .font(.geist(13))
            .foregroundStyle(look.high)
            .focused($isFocused)
            .padding(.horizontal, 6)
            .frame(width: 140, height: 22)
            .overlay(box(5).strokeBorder(look.theme.color.border.strong))
            .onAppear { isFocused = true }
            .onSubmit { shells.keepName() }
            .onChange(of: isFocused) { if !isFocused { shells.keepName() } }
            .accessibilityLabel("Terminal name")
    }
}

/// What can be done with the terminals.
struct TerminalMenu: View {
    static let width: CGFloat = 250

    let app: AppModel

    var body: some View {
        if let shells = app.shells {
            if app.menuPage == .letters {
                letters
            } else {
                main(shells)
            }
        }
    }

    private var letters: some View {
        MenuPageView {
            MenuRow.back("Font size") { app.menuPage = .main }
            ForEach(terminalSizes(), id: \.self) { size in
                MenuRow(
                    "\(size) pt\(size == 13 ? " (default)" : "")",
                    ends: size == app.workspace.letters ? [.tick] : []
                ) {
                    app.closeMenu()
                    app.setLetters(size)
                }
            }
        }
    }

    private func main(_ shells: ShellsModel) -> some View {
        MenuPageView {
            row("New terminal") { shells.add() }
            MenuLine()
            ForEach(shells.all, id: \.id) { shell in
                row(shell.name, ends: shell.id == shells.front ? [.tick] : []) { shells.show(shell.id) }
            }
            MenuLine()
            row("Rename terminal") { shells.startRenaming(shells.front) }
            row("Clear", ends: [.key("⌘K")]) { shells.shown?.screen?.clear() }
            row("Select all") { shells.shown?.screen?.selectAll() }
            row("Copy all output") {
                if let screen = shells.shown?.screen { copyToPasteboard(screen.text()) }
            }
            MenuLine()
            MenuRow("Font size", ends: [.note("\(app.workspace.letters) pt"), .more]) { app.menuPage = .letters }
            row("Restart terminal") { shells.restart() }
            if let folder = app.core.terminalFolder(sessionId: shells.session) {
                row("Reveal folder in Finder") { app.core.showFolder(folder: folder) }
            }
            MenuLine()
            row(shells.all.count > 1 ? "Close terminal" : "Close", isDanger: true) {
                app.closeShell(shells.front, of: shells)
            }
        }
    }

    private func row(
        _ name: String, ends: [MenuRow.End] = [], isDanger: Bool = false,
        _ action: @escaping @MainActor () -> Void
    ) -> MenuRow {
        MenuRow(name, ends: ends, isDanger: isDanger) {
            app.closeMenu()
            action()
        }
    }
}

extension AppModel {
    /// The terminals of the session that shows, while their view is in front.
    var shells: ShellsModel? {
        guard workspace.now.front == .terminal, let chat = beside else { return nil }
        return workspace.shells[chat.session]
    }

    func turnTerminalMenu(by button: CGRect) {
        if case .terminal = menu { return closeMenu() }
        open(.terminal(by: button))
    }

    /// Closes a terminal. The last one takes the view along.
    func closeShell(_ id: UInt32, of shells: ShellsModel) {
        if shells.close(id) { workspace.letGo(of: shells) }
    }
}
