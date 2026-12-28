import FleetifyCore
import SwiftUI

/// What a routine's own session is made with (`NewSessionConfig`).
struct RoutineNewSession: View {
    let app: AppModel
    @Bindable var form: RoutineFormModel

    /// Where the button of the models is in the window.
    @State private var button = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            RoutineNamed("Project folder", isRequired: true) {
                HStack(alignment: .top, spacing: 6) {
                    folder
                    PluginButton(
                        name: "Browse", skin: .outline(look.med, look.cardLine, radius: 7), above: 3.375, beside: 9
                    ) {
                        form.browse()
                    } content: {
                        Icon(.folderOpen, 11)
                        Line("Browse", 11.5, .medium)
                    }
                }
            }
            // The folders lie over what is below.
            .zIndex(1)
            RoutineNamed("Model") { model }
            worktree
            if !form.look.personas.isEmpty { personas.padding(.top, 2) }
        }
        .padding(12)
        // Its corners don't cut off the folders.
        .padding(1)
        .background(box(8).fill(look.theme.color.surface.sidebar))
        .overlay(box(8).strokeBorder(look.cardLine, lineWidth: 1).allowsHitTesting(false))
    }

    // MARK: The folder

    private var folder: some View {
        RoutineBox(
            name: "Project folder", hint: "/Users/you/projects/myapp", isCode: true, size: 11.5, text: $form.folder
        ) { form.folderFocused($0) }
        .overlay(alignment: .topLeading) {
            if form.showsFolders {
                // Right under the field.
                GeometryReader { field in
                    folders.frame(width: field.size.width).offset(y: field.size.height + 4)
                }
            }
        }
    }

    private var folders: some View {
        AtMost(height: 198) {
            VStack(spacing: 0) {
                ForEach(form.look.folders, id: \.self) { path in
                    Press(path, radius: 5) {
                        form.take(folder: path)
                    } content: { isHovered in
                        Line(path, 11, isCode: true)
                            .foregroundStyle(isHovered ? look.high : look.low)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.vertical, 6)
                            .padding(.horizontal, 8)
                            .background(box(5).fill(look.srf.opacity(isHovered ? 1 : 0)))
                    }
                }
            }
            .padding(3)
        }
        .onCard(radius: 7, look.theme.color.surface.popover, line: look.theme.color.border.strong)
        .shadows(
            [
                TokenShadow(.black.opacity(0.35), y: 8, blur: 24),
                TokenShadow(.black.opacity(0.18), y: 2, blur: 8),
            ],
            radius: 7
        )
    }

    // MARK: The model

    private var model: some View {
        let isOpen = if case .routineModels = app.menu { true } else { false }
        let shown = form.look
        return Press("Model: \(shown.model)", radius: 7, ring: .own) {
            if isOpen { return app.closeMenu() }
            form.picking.open()
            app.open(.routineModels(by: button))
        } content: { _ in
            HStack(spacing: 7) {
                Logo(tool: shown.agent, size: 14)
                Line(shown.model, 12.5)
                if let effort = shown.effort {
                    Line("·", 11).foregroundStyle(look.dim)
                    Line(effort, 11.5).foregroundStyle(look.low).fixedSize()
                }
                Spacer(minLength: 0)
                Icon(.chevronDown, 13).foregroundStyle(look.dim)
            }
            .foregroundStyle(look.high)
            .frame(height: 18.75)
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .onCard(radius: 7, look.srf, line: isOpen ? look.theme.color.border.strong : look.cardLine)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { button = $0 }
    }

    // MARK: The worktree

    private var worktree: some View {
        let isOn = form.look.usesWorktree
        return Press("Run in a git worktree", radius: 3, ring: .own) {
            form.turnWorktree()
        } content: { _ in
            HStack(alignment: .top, spacing: 8) {
                ZStack {
                    box(3).fill(look.med.opacity(isOn ? 1 : 0))
                    box(3).strokeBorder(isOn ? look.med : look.ghost, lineWidth: 1)
                    if isOn { Icon(.check, 9, stroke: 3).foregroundStyle(look.theme.color.surface.card) }
                }
                .frame(width: 14, height: 14)
                .moves(Motion.Easing.ease.animation(0.08), with: isOn)
                .padding(.top, 1)
                VStack(alignment: .leading, spacing: 1) {
                    Line("Run in a git worktree", 12, leading: 1.35).foregroundStyle(look.high)
                    Line("Isolates the routine's changes from your working tree.", 10.5, leading: 1.35)
                        .foregroundStyle(look.dim)
                }
            }
        }
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
    }

    // MARK: The ready-made agents

    private var personas: some View {
        VStack(alignment: .leading, spacing: 8) {
            Press("Quick agent template", radius: 2, ring: .own) {
                form.turnPersonas()
            } content: { _ in
                HStack(spacing: 5) {
                    Icon(.chevronDown, 10)
                    Line("Quick agent template", 11)
                    if let persona = form.look.persona { Line("· \(persona)", 11).foregroundStyle(look.high) }
                }
                .foregroundStyle(look.low)
                .padding(.vertical, 3)
            }
            .accessibilityValue(form.showsPersonas ? "Expanded" : "Collapsed")
            if form.showsPersonas {
                RoutineGrid(least: 160, gap: 6) { ForEach(form.look.personas, id: \.id) { persona($0) } }
            }
        }
    }

    private func persona(_ persona: RoutinePersona) -> some View {
        Press(persona.name, radius: 7, ring: .own, hint: persona.brief) {
            form.turn(persona: persona.id)
        } content: { isHovered in
            HStack(spacing: 7) {
                Text(verbatim: persona.icon).font(.geist(13)).fixedSize()
                VStack(alignment: .leading, spacing: 0) {
                    Line(persona.name, 11.5, .medium).foregroundStyle(look.high)
                    Line(persona.brief, 10).foregroundStyle(look.dim)
                }
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                if persona.isOn { Icon(.check, 10).foregroundStyle(look.high) }
            }
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .background(box(7).fill(persona.isOn || isHovered ? look.srf2 : look.srf))
            .overlay {
                box(7).strokeBorder(persona.isOn ? look.theme.color.border.strong : look.cardLine, lineWidth: 1)
            }
            .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
        }
        .accessibilityAddTraits(persona.isOn ? .isSelected : [])
    }
}

/// The user's sessions, to pick the one that a routine goes on in
/// (`SessionPicker`).
struct RoutineSessions: View {
    @Bindable var form: RoutineFormModel

    @Environment(\.look) private var look

    var body: some View {
        if !form.look.hasSessions {
            VStack(spacing: 3) {
                Line("No sessions to resume.", 11.5).foregroundStyle(look.low)
                Line("Create one from the sidebar first, then come back.", 10.5).foregroundStyle(look.ghost)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 18)
            .padding(.horizontal, 14)
            .onCard(radius: 8, look.theme.color.surface.sidebar, line: look.cardLine)
        } else {
            VStack(spacing: 4) {
                RoutineSearch(says: "Search sessions", query: $form.query)
                if form.look.sessions.isEmpty {
                    Line("No matches.", 11).foregroundStyle(look.ghost).padding(.vertical, 16)
                } else {
                    ThinScroll {
                        LazyVStack(spacing: 0) {
                            ForEach(form.look.sessions, id: \.id) { session in
                                row(session)
                            }
                        }
                        .padding(.vertical, 2)
                    }
                    .frame(height: min(CGFloat(form.look.sessions.count) * 25 + 4, 240))
                }
            }
        }
    }

    private func row(_ session: RoutineResumed) -> some View {
        Press(session.title, radius: 5) {
            form.resume(session.id)
        } content: { isHovered in
            HStack(spacing: 8) {
                Logo(tool: session.agent, size: 11).foregroundStyle(look.high)
                Line(session.title, 12.5, session.isOn ? .medium : .regular, leading: 17 / 12.5)
                    .foregroundStyle(session.isOn ? look.high : look.med)
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                Line(session.folder, 10.5, isCode: true, leading: 1)
                    .foregroundStyle(look.ghost)
                    .modifier(AsWideAs(most: 180))
                    .layoutPriority(1)
                if session.isOn { Icon(.check, 10).foregroundStyle(look.low).padding(.leading, 4) }
            }
            .padding(.vertical, 4)
            .padding(.horizontal, 9)
            .background {
                box(5).fill(session.isOn ? look.srf2 : look.srf.opacity(isHovered ? 1 : 0))
            }
            .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
        }
        .accessibilityAddTraits(session.isOn ? .isSelected : [])
    }
}
