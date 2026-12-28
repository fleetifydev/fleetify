import AppKit
import FleetifyCore

/// The keys and presses that are the window's rather than one view's
/// (`hooks/use-keyboard-shortcuts.ts`). They aren't in the menu bar, as today.
extension AppModel {
    /// Whether the window did something with a key, which then goes no further.
    func takes(key event: NSEvent) -> Bool {
        let held = event.modifierFlags.intersection([.command, .control, .option, .shift])
        let key = event.charactersIgnoringModifiers?.lowercased() ?? ""
        let isEscape = event.keyCode == 53
        // While a word is being composed, its keys are the input method's.
        let field = event.window?.firstResponder as? NSTextView
        if field?.hasMarkedText() == true { return false }
        // Whatever lies over the page.
        if held == [.command, .shift], key == "a" {
            if !event.isARepeat { stopEverything() }
            return true
        }

        if let dialog {
            // Return, or Enter on a number pad.
            if held.isEmpty, event.keyCode == 36 || event.keyCode == 76 {
                if event.isARepeat { return true }
                let part = dialog.focus ?? dialog.firstFocus
                if part == .cancel { cancelDialog() } else { agree() }
                return true
            }
            if isEscape {
                cancelDialog()
                return true
            }
            // The keyboard stays in the dialog. Buttons take part only where the
            // user has it reach them, in the system's settings.
            let reachesButtons = NSApplication.shared.isFullKeyboardAccessEnabled
            if event.keyCode == 48, held.isEmpty || held == .shift {
                if reachesButtons { dialog.turnFocus(back: held == .shift) }
                return true
            }
            if key == " ", held.isEmpty, dialog.focus == nil || !reachesButtons && !dialog.hasField { return true }
            guard dialog.hasField else {
                // A field under it may still have the keyboard: ssh's question
                // whether to trust a server comes while the user types.
                let isPress = key == " " && held.isEmpty
                let isQuit = key == "q" && held.contains(.command)
                return !isPress && !isQuit
            }
            // Editing keys are the field's; the rest does nothing under a dialog.
            let isEditing = ["a", "c", "v", "x", "z"].contains(key) || key.isEmpty
            return held.contains(.command) && !isEditing && key != "q"
        }
        // It can only be answered.
        if syncQuestion != nil { return false }
        if let tour { return takes(event, key, held, isEscape: isEscape, in: tour) }
        if let palette { return takes(event, key, held, isEscape: isEscape, in: palette) }
        if let menu, takes(key, held, isEscape: isEscape, in: menu) { return true }
        if let terminal { return terminal.swallows(key, held) }
        if let feedback, held == .command, event.keyCode == 36 || event.keyCode == 76 {
            if !event.isARepeat { feedback.send() }
            return true
        }
        if let pullForm, held == .command, event.keyCode == 36 || event.keyCode == 76 {
            if !event.isARepeat { pullForm.make() }
            return true
        }
        if let prompts, held.isEmpty, takes(event, in: prompts) { return true }
        if let form = pageForm {
            if isEscape, held.isEmpty {
                form.close()
                return true
            }
            // It would throw the form away. The rest is the fields' and macOS's.
            return key == "," && held == .command
        }
        if settings != nil {
            // What is under them doesn't hear of the keyboard.
            if isEscape, held.isEmpty { closeSettings() } else if key == ",", held == .command {
                openSettings()
            } else if key == "k", held == .command {
                if !event.isARepeat { turnPalette() }
            } else {
                return false
            }
            return true
        }
        if library != nil {
            if isEscape, held.isEmpty { closeLibrary() } else if key == ",", held == .command {
                openSettings()
            } else if key == "k", held == .command {
                if !event.isARepeat { turnPalette() }
            } else {
                return false
            }
            return true
        }
        if isEscape, held.isEmpty, showsPlugins, let plugins {
            if let form = plugins.form {
                form.close()
                return true
            }
            if let review = plugins.review {
                plugins.refuse(review)
                return true
            }
        }
        if held.isEmpty, chat == nil, let routines, routines.question != nil {
            // Return, or Enter on a number pad. A field beside the page keeps it.
            let isReturn = event.keyCode == 36 || event.keyCode == 76
            if isEscape || isReturn && field == nil {
                if !event.isARepeat { routines.answer(agrees: isReturn) }
                return true
            }
        }
        if chat == nil, let form = routines?.form {
            if isEscape, held.isEmpty, form.showsFolders {
                form.closeFolders()
                return true
            }
            if key == "i", held == .command, form.writesInstructions {
                if !event.isARepeat { form.enhance() }
                return true
            }
        }
        if isEscape, held.isEmpty, composer?.leaveBase() == true { return true }
        if isEscape, held.isEmpty, let shells, shells.renamed != nil, field != nil {
            shells.leaveName()
            return true
        }
        if isEscape, held.isEmpty, let details, details.rules != nil, composer?.holds(field) != true {
            // It is for nothing in the chat beside.
            details.rules = nil
            return true
        }
        if !isCovered { turnToPane(with: event.window?.firstResponder as? NSView) }
        if event.window?.firstResponder is TerminalSurface, menu == nil {
            // Every key is the terminal's, Escape among them, but the app's own.
            guard held.contains(.command), !["a", "c", "k", "v"].contains(key) else { return false }
            return shortcut(key, held, isRepeat: event.isARepeat)
        }
        // Every key is the page's while it has the keyboard, as in a browser.
        if menu == nil, workspace.browser?.page?.holdsKeyboard == true { return false }
        if isEscape, held.isEmpty, let chat, chat.isRenaming {
            chat.newName = nil
            return true
        }
        if isEscape, held.isEmpty, let cockpit = fleetMap?.cockpit, cockpit.isRenaming, composer?.holds(field) != true {
            cockpit.newName = nil
            fleetMap?.surface?.window?.makeFirstResponder(fleetMap?.surface)
            return true
        }
        if showsPanel, let panel = fleetMap?.panel, panel.holds(field) {
            // What is typed there is for nothing on the page beside it.
            guard isEscape, held.isEmpty else { return shortcut(key, held, isRepeat: event.isARepeat) }
            panel.stopCorrecting()
            return true
        }
        if held == .command, showsWorkspace, workspace.now.front == .files, composer?.holds(field) != true,
            let files = workspace.files, ["p", "s", "f"].contains(key)
        {
            switch key {
            case "p": files.goToFilter()
            case "s": files.save()
            default: files.find()
            }
            return true
        }
        if workspaceHolds(field) {
            let editor = workspace.now.front == .memories ? workspace.memories?.writing : nil
            if isEscape, held.isEmpty {
                // It is for nothing in the chat beside.
                if let editor { workspace.memories?.cancel(editor) }
                if workspace.now.front == .files, let files = workspace.files {
                    // The bar that finds closes itself.
                    if files.writer?.isFinding == true { return false }
                    if files.query.isEmpty { event.window?.makeFirstResponder(nil) } else { files.query = "" }
                }
                if workspace.now.front == .browser { workspace.browser?.leaveField(in: event.window) }
                if workspace.now.front == .changes, let changes = workspace.changes, changes.isSearching {
                    changes.turnSearch()
                }
                return true
            }
            if held == .command, event.keyCode == 36 || event.keyCode == 76, let editor {
                if !event.isARepeat { workspace.memories?.save(editor) }
                return true
            }
        }
        let writes = composer?.holds(field) == true
        // Fleet's chat has its page to itself, as every other.
        let isInChat = chat != nil || showsFleet && fleetKind == .talk
        if let composer, writes || isInChat, composer.takes(event, key, held, typedIn: field) { return true }
        if isOnMap, let control = fleetMap?.dock.control, control.takes(event, key, held, typedIn: field) {
            return true
        }
        if let composer, !writes, !isInChat, composer.takes(event, key, held, typedIn: field) { return true }
        // The rows of the files beside an agent's page have keys of their own.
        let isOnFiles = showsWorkspace && workspace.now.front == .files && workspace.files?.isOnRows == true
        if showsMap, menu == nil, let fleetMap, field == nil, !isOnFiles || isEscape || key == "i",
            takes(event, held, on: fleetMap)
        { return true }
        if isEscape, held.isEmpty, showsFleet, !isInChat, field != nil {
            // The keyboard goes back to the map from a field on it, or under it.
            event.window?.makeFirstResponder(fleetMap?.surface)
            if writes { fleetMap?.tookKeyboard() }
            return true
        }
        if isEscape, held.isEmpty { return leaveChat() }
        return shortcut(key, held, isRepeat: event.isARepeat)
    }

    /// The tour's keys. The rest does nothing under it, but for what is pressed
    /// with the keyboard.
    private func takes(
        _ event: NSEvent, _ key: String, _ held: NSEvent.ModifierFlags, isEscape: Bool, in tour: TourModel
    ) -> Bool {
        if held == .command, key == "q" { return false }
        guard held.isEmpty else { return held != .shift || event.keyCode != 48 }
        if isEscape {
            tour.close()
            return true
        }
        switch event.keyCode {
        case 36, 76, 124: tour.go(forward: true)
        case 123: tour.go(forward: false)
        // Tab and the space bar go to its buttons.
        case 48, 49: return false
        default: break
        }
        return true
    }

    /// The palette's keys. The rest is its field's.
    private func takes(
        _ event: NSEvent, _ key: String, _ held: NSEvent.ModifierFlags, isEscape: Bool, in palette: PaletteModel
    ) -> Bool {
        if key == "k", held == .command {
            if !event.isARepeat { closePalette() }
            return true
        }
        if held.contains(.command) {
            // So are the arrows, and what deletes.
            let isEditing = ["a", "c", "v", "x", "z"].contains(key) || key.first?.isLetter == false
            return !isEditing && key != "q"
        }
        guard held.isEmpty || held == .shift else { return false }
        switch event.keyCode {
        case 36, 76: if !event.isARepeat { palette.enter() }
        case 126: palette.step(down: false)
        case 125: palette.step(down: true)
        // The keyboard stays in the field.
        case 48: break
        default:
            guard isEscape else { return false }
            if !palette.leaveTask() { closePalette() }
        }
        return true
    }

    /// Return and the arrows are the list's. The rest is the field's.
    private func takes(_ event: NSEvent, in prompts: PromptsModel) -> Bool {
        switch event.keyCode {
        case 36, 76: if !event.isARepeat { prompts.send() }
        case 126: prompts.step(down: false)
        case 125: prompts.step(down: true)
        // The keyboard stays in the field.
        case 48: break
        default: return false
        }
        return true
    }

    /// Escape leads back from a page of a menu, then closes it. A letter does
    /// what its row says.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, isEscape: Bool, in menu: Menu) -> Bool {
        if isEscape {
            if menu == .account || menuPage == .main { closeMenu() } else { menuPage = .main }
            return true
        }
        if case .choices(let open, _) = menu { return takes(key, held, in: open.choices) }
        if case .server(let id, _) = menu { return takes(key, held, onServer: id) }
        if case .tool(let name, _) = menu { return takes(key, held, onTool: name) }
        if case .card(let id, _) = menu { return takes(key, held, onCard: id) }
        if case .item(let row, _) = menu { return takes(key, held, onItem: row) }
        if case .routine(let id, _) = menu { return takes(key, held, onRoutine: id) }
        if case .routineModes = menu, let form = routines?.form { return takes(key, held, inModesOf: form) }
        if case .agents = menu, let form = library?.form { return takes(key, held, inAgentsOf: form) }
        guard case .session(let session, _) = menu, menuPage == .main, held.subtracting(.shift).isEmpty else {
            return false
        }
        // Fleet's panel has a shorter one.
        let isShort = if case .panel = session.place { true } else { false }
        let facts = sessions.facts(sessionId: session.id)
        let action: SessionAction
        switch key {
        case "p" where !isShort: action = .pin
        case "r" where session.canRename: action = .rename
        case "f" where !isShort: action = .fork
        case "s" where (isShort ? facts?.isRunning : facts?.isActive) == true: action = .stop
        case "a" where !isShort: action = .archive
        case "d": action = .delete
        default: return false
        }
        act(action, on: session)
        return true
    }

    /// The keys that lead through a server's menu, and pick a row.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, onServer id: String) -> Bool {
        guard held.isEmpty, let remote, let sign = key.unicodeScalars.first else { return false }
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: remote.moveInMenu(back: true)
        case NSDownArrowFunctionKey: remote.moveInMenu(back: false)
        case 13, 3, 32:
            guard let action = remote.lit else { return false }
            act(action, onServer: id)
        default: return false
        }
        return true
    }

    /// The same in an MCP server's menu.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, onTool name: String) -> Bool {
        guard held.isEmpty, let tools, let sign = key.unicodeScalars.first else { return false }
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: tools.moveInMenu(of: name, back: true)
        case NSDownArrowFunctionKey: tools.moveInMenu(of: name, back: false)
        case 13, 3, 32:
            // The server may stand otherwise since the keyboard came there.
            guard let action = tools.lit, tools.actions(on: name).contains(action) else { return false }
            act(action, onTool: name)
        default: return false
        }
        return true
    }

    /// The same in the menu of an item of the library.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, onItem row: LibraryRow) -> Bool {
        guard held.isEmpty, let library, let sign = key.unicodeScalars.first else { return false }
        let acts = LibraryAct.all(for: row)
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: library.moveInMenu(of: acts.count, back: true)
        case NSDownArrowFunctionKey: library.moveInMenu(of: acts.count, back: false)
        case 13, 3, 32:
            guard let lit = library.lit, acts.indices.contains(lit) else { return false }
            act(acts[lit], onItem: row)
        default: return false
        }
        return true
    }

    /// The same in the menu of a routine.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, onRoutine id: String) -> Bool {
        guard held.isEmpty, let routines, let sign = key.unicodeScalars.first else { return false }
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: routines.moveInMenu(back: true)
        case NSDownArrowFunctionKey: routines.moveInMenu(back: false)
        case 13, 3, 32:
            guard let lit = routines.lit else { return false }
            act(lit, onRoutine: id)
        default: return false
        }
        return true
    }

    /// The same in the modes of a routine's agent. Its number picks one too.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, inModesOf form: RoutineFormModel) -> Bool {
        guard held.isEmpty, let sign = key.unicodeScalars.first else { return false }
        let modes = form.look.modes
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: form.moveInModes(back: true)
        case NSDownArrowFunctionKey: form.moveInModes(back: false)
        case 13, 3, 32:
            guard let lit = form.lit, modes.indices.contains(lit) else { return false }
            pick(modes[lit], for: form)
        case 49...57:
            let nth = Int(sign.value) - 49
            guard modes.indices.contains(nth) else { return false }
            pick(modes[nth], for: form)
        default: return false
        }
        return true
    }

    /// The same in the list of the agents that an item can be for.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, inAgentsOf form: LibraryFormModel) -> Bool {
        guard held.isEmpty, let library, let sign = key.unicodeScalars.first else { return false }
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: library.moveInMenu(of: form.offered.count, back: true)
        case NSDownArrowFunctionKey: library.moveInMenu(of: form.offered.count, back: false)
        case 13, 3, 32:
            // Nothing is typed in the field that had the keyboard before.
            if let lit = library.lit, form.offered.indices.contains(lit) {
                pick(agent: form.offered[lit].id, for: form)
            }
        default: return false
        }
        return true
    }

    /// The keys that the rows of a card's menu name.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, onCard id: String) -> Bool {
        guard held.isEmpty, let sign = key.unicodeScalars.first else { return false }
        switch Int(sign.value) {
        case 32:
            closeMenu()
            fleetMap?.toggle(id)
        case 13, 3:
            closeMenu()
            fleetMap?.dive(into: .agent(sessionId: id))
        default: return false
        }
        return true
    }

    /// The keys that lead through a list of values, and pick one.
    private func takes(_ key: String, _ held: NSEvent.ModifierFlags, in choices: Choices) -> Bool {
        guard held.isEmpty, let sign = key.unicodeScalars.first else { return false }
        switch Int(sign.value) {
        case NSUpArrowFunctionKey: choices.move(.up)
        case NSDownArrowFunctionKey: choices.move(.down)
        case NSHomeFunctionKey: choices.move(.first)
        case NSEndFunctionKey: choices.move(.last)
        case 13, 3, 32:
            if let on = choices.on { choices.pick(on) }
            closeMenu()
        default: return false
        }
        return true
    }

    /// The keys that work on Fleet's map, wherever the keyboard is but in a field.
    private func takes(_ event: NSEvent, _ held: NSEvent.ModifierFlags, on map: FleetMapModel) -> Bool {
        let name =
            switch event.keyCode {
            case 123: "left"
            case 124: "right"
            case 125: "down"
            case 126: "up"
            case 51: "backspace"
            case 36, 76: "enter"
            case 48: held == .shift ? "backtab" : "tab"
            case 49: "space"
            case 53: "escape"
            default: ""
            }
        let typed = name.isEmpty ? event.characters ?? "" : ""
        let isMeant = held.isEmpty || held == .shift || held == .command && (name == "enter" || typed == "f")
        guard isMeant else { return false }
        if name == "escape" { return held.isEmpty && map.escape() }
        // Whoever goes through the buttons with Tab still can: `N` does the same.
        let goesThroughButtons = NSApplication.shared.isFullKeyboardAccessEnabled
        if goesThroughButtons, event.keyCode == 48 { return false }
        if name == "enter" || name == "space" {
            // It presses the button that has the keyboard.
            let isElsewhere = goesThroughButtons
                && !(event.window?.firstResponder is FleetSurfaceView)
            if isElsewhere, held.isEmpty { return false }
            // Held, it would go on in what it led to, or open and close a card.
            if event.isARepeat { return true }
        }
        let key = map.key(typed: typed, name: name, withCommand: held == .command, repeats: event.isARepeat)
        return goOn(from: key, on: map)
    }

    /// Goes back to Fleet from a chat. A turn that goes on is Escape's to stop.
    private func leaveChat() -> Bool {
        if chat?.draft != nil {
            show(.fleet)
            return true
        }
        guard let id = here.session, sessions.facts(sessionId: id)?.isActive != true else { return false }
        show(.fleet)
        return true
    }

    /// The page of the plugins shows, and no chat over it.
    private var showsPlugins: Bool { chat == nil && plugins != nil }

    private func shortcut(_ key: String, _ held: NSEvent.ModifierFlags, isRepeat: Bool) -> Bool {
        if workspaceTakes(key, held, isRepeat: isRepeat) {
            closeMenu()
            return true
        }
        if held == [.command, .shift], key == "s" {
            if !isRepeat { toggleSidebar() }
            return true
        }
        if held == [.command, .shift], let chat, chat.draft == nil, let does = gitKey(letter: key) {
            closeMenu()
            if !isRepeat { press(does, in: chat.composer) }
            return true
        }
        guard held == .command else { return false }
        if let digit = UInt8(key), (1...9).contains(digit) {
            guard let id = sessions.byShortcut(digit: digit) else { return false }
            closeMenu()
            open(id)
            return true
        }
        switch key {
        case "n": newSession()
        case "k":
            if showsMap, let fleetMap {
                fleetMap.comeOut()
                fleetMap.dock.search()
            } else if showsPlugins, plugins?.search() == true {
                return true
            } else if !isRepeat {
                turnPalette()
            }
        case ",": openSettings()
        case "w":
            // Held, it must not go on to close the window.
            if isRepeat || chat?.draft != nil { return true }
            guard let id = here.session else { return false }
            closeMenu()
            archive(id)
        default: return false
        }
        return true
    }

    /// Does what a key of git means for the folder of the open session.
    private func press(_ key: GitKey, in composer: ComposerModel) {
        switch key {
        case .pull: composer.core.pullBase()
        case .openPull: composer.core.openPullPage()
        case .merge: if let number = composer.core.merges() { composer.show(.merging(number)) }
        case .push:
            guard let asked = composer.core.pushQuestion() else { return }
            composer.givesKeyboardAway()
            ask(
                Dialog(title: asked.title, message: asked.says, agree: asked.agrees) { [core = composer.core] _ in
                    core.commitAndPush()
                }
            )
        }
    }

    /// A press somewhere in the window, before it reaches what is there.
    func pressed(at point: CGPoint, count: Int = 1) {
        if isOnMap, !isCovered, count == 1, let fleetMap, fleetMap.place.contains(point) { fleetMap.forgetClick() }
        if isOnMap, !isAway { fleetMap?.dock.pressed(at: point) }
        if !isCovered { turnToPane(at: point) }
        if !isAway {
            // What is pressed doesn't take the keyboard from the name's field.
            if let chat, chat.isRenaming, !chat.head.contains(point) { keepName() }
            if dialog == nil, !isUnderForm { composer?.pressed(at: point) }
        }
        guard let menu, !menuFrame.contains(point) else { return }
        // The account's row closes its menu itself, and so does a button.
        if menu == .account, accountRow.contains(point) { return }
        if let button = menu.button, button.contains(point) { return }
        closeMenu()
    }

    /// The wheel turned somewhere in the window. True where it did something
    /// other than scroll.
    func scrolled(_ event: NSEvent, at point: CGPoint) -> Bool {
        // It would stay behind while its button moves.
        if menu?.button != nil, !menuFrame.contains(point) { closeMenu() }
        if case .card = menu { closeMenu() }
        guard !isCovered else { return false }
        if composer?.scrolled(event, at: point) == true { return true }
        guard isOnMap, let fleetMap else { return false }
        return fleetMap.surface?.hears(event) ?? false
    }

    /// Two fingers were moved apart or together somewhere in the window.
    func pinched(_ event: NSEvent) -> Bool {
        guard !isCovered, isOnMap, let fleetMap else { return false }
        return fleetMap.surface?.hears(event) ?? false
    }

    /// Opens the menu of what is under the pointer. False where there is none.
    func openMenu(at point: CGPoint) -> Bool {
        guard !isCovered else { return false }
        if let id = rows.session(at: point), let row = list.row(id) {
            open(.session(SessionMenuOf(row), at: point))
            return true
        }
        if rows.isHeading(at: point) {
            open(.list(at: point))
            return true
        }
        if showsPanel, let row = fleetMap?.panel?.session(at: point) {
            guard let facts = sessions.facts(sessionId: row.id) else { return false }
            open(.session(SessionMenuOf(facts, isFleets: row.isFleets), at: point))
            return true
        }
        if isOnMap, let id = fleetMap?.card(at: point) {
            open(.card(id, at: .at(point)))
            return true
        }
        if showsWorkspace, workspace.now.front == .files, let files = workspace.files {
            let (isThere, row) = files.isOnTree(point)
            if isThere {
                open(.treeRow(row, at: point))
                return true
            }
        }
        if let texts = shownChat?.texts, texts.isOnPage(point), let selected = texts.selected {
            open(.selection(selected, at: point))
            return true
        }
        return false
    }
}
