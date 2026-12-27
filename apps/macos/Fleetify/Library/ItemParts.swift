import FleetifyCore
import SwiftUI

// What the forms of the library are made of (`library/create-item-dialog.tsx`).

/// A form over the library. What it is filled in with scrolls where the window
/// is too low for it.
struct ItemSheet<Content: View>: View {
    let form: LibraryFormModel
    let title: String
    let width: CGFloat
    /// How high the window is.
    let window: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.45)
                .contentShape(Rectangle())
                .onTapGesture { form.pressedBeside() }
                .accessibilityHidden(true)
            AtMost(height: window * 0.9 - 2) {
                VStack(alignment: .leading, spacing: 14) {
                    head
                    content
                    if let error = form.error { LibraryWrong(why: error, size: 12) }
                    buttons
                }
                .padding(.vertical, 20)
                .padding(.horizontal, 22)
            }
            .frame(maxWidth: width - 2)
            .onCard(radius: 12, look.theme.color.surface.card, line: look.line)
            // A press on the form isn't one on what is around it.
            .contentShape(box(12))
            .onTapGesture {}
            .padding(24)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }

    private var head: some View {
        HStack(spacing: 0) {
            Line("\(form.isNew ? "New" : "Edit") \(title)", 16, .semibold)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            Press("Close", radius: 2) {
                form.close()
            } content: { _ in
                Icon(.x, 16).foregroundStyle(look.dim)
            }
        }
    }

    private var buttons: some View {
        let says = form.isNew ? (form.isSaving ? "Creating…" : "Create") : form.isSaving ? "Saving…" : "Save"
        let canSave = form.look.isReady && !form.isSaving
        // As high as the one with a line around it.
        let agree = ToolButton<Line>.Style(
            text: canSave ? look.theme.color.surface.card : look.dim, fill: canSave ? look.high : look.srf,
            above: 7, beside: 14
        )
        return HStack(spacing: 8) {
            Spacer(minLength: 0)
            ToolButton("Cancel", .init(text: look.med, edge: look.line, above: 6, beside: 14)) {
                form.close()
            } content: {
                Line("Cancel", 12.5, .semibold)
            }
            ToolButton(says, agree) { form.save() } content: { Line(says, 12.5, .semibold) }
                .disabled(!canSave)
        }
        .padding(.top, 2)
    }
}

/// A part of a form: what it is called, what is to know about it, and what it is
/// filled in with.
struct ItemPart<Content: View>: View {
    let name: String
    let hint: String
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String, _ hint: String = "", @ViewBuilder content: () -> Content) {
        self.name = name
        self.hint = hint
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .top, spacing: 6) {
                Line(name, 12, .semibold).foregroundStyle(look.med).fixedSize()
                if !hint.isEmpty { Paragraph(hint, 12).foregroundStyle(look.dim) }
            }
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// What is said under a field.
struct ItemRemark: View {
    let text: String
    var isWrong = false

    @Environment(\.look) private var look

    init(_ text: String, isWrong: Bool = false) {
        self.text = text
        self.isWrong = isWrong
    }

    var body: some View {
        // Its part has more room between what is in it.
        Paragraph(text, 11).foregroundStyle(isWrong ? libraryRed : look.dim).padding(.top, -1)
    }
}

/// A part with a field for one line. A press on its name leads into the field.
struct ItemField: View {
    let name: String
    var about = ""
    var hint = ""
    var isCode = false
    /// It can't be changed.
    var isFixed = false
    /// It has the keyboard as soon as it is there.
    var startsFocused = false
    /// What is wrong with it.
    var wrong: String?
    /// What else there is to say of it.
    var remark: String?
    /// What stays of what is typed.
    var keeps: @MainActor (String) -> String = { $0 }
    @Binding var text: String

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        ItemPart(name, about) {
            field
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: 19.5)
                .modifier(ItemBox(isWrong: wrong != nil))
            if let wrong { ItemRemark(wrong, isWrong: true) }
            if let remark { ItemRemark(remark) }
        }
        .contentShape(Rectangle())
        .onTapGesture { if !isFixed { isFocused = true } }
        .onAppear { if startsFocused { isFocused = true } }
    }

    @ViewBuilder private var field: some View {
        if isFixed {
            Line(text, 13, isCode: isCode).accessibilityLabel(name).accessibilityValue(text)
        } else {
            TextField("", text: $text, prompt: Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5)))
                .textFieldStyle(.plain)
                .font(isCode ? .code(13) : .geist(13))
                .tint(look.high)
                .focused($isFocused)
                .accessibilityLabel(name)
                .onChange(of: text) {
                    let kept = keeps(text)
                    if kept != text { text = kept }
                }
        }
    }
}

/// The box that a field is in.
struct ItemBox: ViewModifier {
    var isWrong = false

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(.vertical, 7)
            .padding(.horizontal, 10)
            .onCard(radius: 7, look.theme.color.surface.sidebar, line: isWrong ? libraryRed : look.line)
    }
}

/// The field of what an item says, which its corner makes higher or lower.
struct ItemBody: View {
    let form: LibraryFormModel
    /// How many lines it has room for at first.
    let lines: Int
    /// It gets the keyboard whenever this changes.
    var calls = 0

    private static let line: CGFloat = 19.5

    /// How high the user made it.
    @State private var height: CGFloat?
    @Environment(\.look) private var look

    var body: some View {
        @Bindable var form = form
        let height = height ?? CGFloat(lines) * Self.line
        CodeArea(
            text: $form.openBody, name: "Body", size: 13, line: Self.line, rows: nil, startsFocused: false,
            calls: calls, color: look.high, wash: look.ink(0.2)
        )
        .id(form.written)
        .frame(height: height)
        .modifier(ItemBox())
        .overlay(alignment: .bottomTrailing) {
            HeightCorner(height: $height, now: height, least: Self.line)
        }
    }
}

/// The corner of a field, which makes it higher or lower.
struct HeightCorner: View {
    @Binding var height: CGFloat?
    /// How high the text's part of the field is, and at least.
    let now: CGFloat
    let least: CGFloat

    /// How high it was as the user took the corner.
    @State private var before: CGFloat?

    var body: some View {
        Grip()
            .contentShape(Rectangle())
            .pointer(.row)
            .gesture(
                // It moves along with the corner, whose own place is no measure.
                DragGesture(minimumDistance: 0, coordinateSpace: .named(Shell.space))
                    .onChanged { drag in
                        let start = before ?? now
                        before = start
                        height = max(least, start + drag.translation.height)
                    }
                    .onEnded { _ in before = nil }
            )
            .padding(1)
            .accessibilityHidden(true)
    }

    /// The two lines that a browser draws in the corner, each with a dark one
    /// beside it.
    private struct Grip: View {
        var body: some View {
            Canvas { context, size in
                func dot(_ from: Int, _ nth: Int, _ color: Color) {
                    let at = CGPoint(x: size.width + CGFloat(nth - from), y: size.height - CGFloat(3 + nth))
                    context.fill(Path(CGRect(origin: at, size: CGSize(width: 1, height: 1))), with: .color(color))
                }
                // How far each starts from the end, and how long it is.
                for (from, long) in [(8, 6), (4, 2)] {
                    for nth in 0...long { dot(from + 1, nth, .black.opacity(0.6)) }
                    for nth in 0..<long { dot(from, nth, .white.opacity(0.6)) }
                }
            }
            .frame(width: 15, height: 15)
        }
    }
}

/// One of a few values beside each other.
struct ItemSegments: View {
    struct Option {
        let name: String
        let isOn: Bool
        var isFree = true
        var pick: @MainActor () -> Void = {}
    }

    let options: [Option]
    /// As wide as the form, not as what it holds.
    var isWide = false

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 2) {
            ForEach(options, id: \.name) { option in
                Press(option.name, radius: 6, action: option.pick) { _ in
                    Line(option.name, 12, .semibold)
                        .foregroundStyle(option.isOn ? look.high : look.med)
                        .padding(.vertical, 5)
                        .padding(.horizontal, 14)
                        .background {
                            if option.isOn {
                                box(6)
                                    .fill(look.theme.color.surface.card)
                                    .shadows([TokenShadow(.black.opacity(0.12), y: 1, blur: 2)], radius: 6)
                            }
                        }
                }
                .fixedSize()
                .disabled(!option.isFree)
                .opacity(option.isFree ? 1 : 0.4)
                .accessibilityAddTraits(option.isOn ? .isSelected : [])
            }
        }
        .padding(2)
        .frame(maxWidth: isWide ? .infinity : nil, alignment: .leading)
        .onCard(radius: 8, look.srf, line: look.line)
    }
}

/// A button that has the user pick something of theirs.
struct ItemPicker<Content: View>: View {
    let name: String
    var hint: String?
    let pick: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 7, hint: hint, action: pick) { _ in
            HStack(spacing: 6) { content }
                .foregroundStyle(look.med)
                .padding(.vertical, 5)
                .padding(.horizontal, 10)
                .onCard(radius: 7, look.theme.color.surface.sidebar, line: look.line)
        }
    }
}

/// Where something is written to: for every project, or for the one in a folder.
struct ItemScope: View {
    let form: LibraryFormModel
    /// What there is to say of the first.
    var note: String?

    @Environment(\.look) private var look

    var body: some View {
        let isGlobal = form.scope == .global
        Wrapped(gap: 10) {
            ItemSegments(options: [
                .init(name: "Global", isOn: isGlobal) { form.scope = .global },
                .init(name: "Folder", isOn: !isGlobal) { form.scope = .folder },
            ])
            if !isGlobal {
                folder
            } else if let note {
                Line(note, 11.5).foregroundStyle(look.dim)
            }
        }
    }

    private var folder: some View {
        let isPicked = !form.folder.isEmpty
        return ItemPicker(name: "Choose folder", hint: isPicked ? form.folder : "Choose a folder") {
            form.pickFolder()
        } content: {
            Icon(.folderOpen, 13).foregroundStyle(look.dim)
            // A path is in the letters of one where it is all that is shown.
            Line(isPicked ? form.folder : "Choose folder…", 12, isCode: isPicked && note != nil)
                .foregroundStyle(isPicked ? look.high : look.dim)
        }
        .modifier(AsWideAs(most: 320))
    }
}

// MARK: The agents

/// The field that shows the agents which are picked, and opens the list of them.
struct AgentSelect: View {
    let app: AppModel
    let form: LibraryFormModel

    @State private var frame = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        let isOpen = if case .agents = app.menu { true } else { false }
        Press("Providers", radius: 7) {
            if isOpen { return app.closeMenu() }
            app.library?.menuOpened()
            app.open(.agents(by: frame))
        } content: { _ in
            HStack(spacing: 8) {
                Group {
                    if form.agents.isEmpty {
                        Line(form.isForOne ? "Select a provider…" : "Select providers…", 13)
                            .foregroundStyle(look.dim)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        Wrapped(gap: 5) { ForEach(form.agents, id: \.self) { chip($0) } }
                    }
                }
                Icon(.chevronDown, 15)
                    .foregroundStyle(look.dim)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
                    .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
            }
            .frame(minHeight: 20)
            .modifier(ItemBox())
        }
        .accessibilityValue(form.agents.map(title).joined(separator: ", "))
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
            frame = $0
            // It grows as more are picked.
            app.agentsMoved(to: $0)
        }
    }

    private func title(_ agent: String) -> String {
        form.offered.first { $0.id == agent }?.title ?? agent
    }

    private func chip(_ agent: String) -> some View {
        HStack(spacing: 5) {
            Logo(tool: agent, size: 13)
            Line(title(agent), 12)
        }
        .foregroundStyle(look.high)
        .padding(.vertical, 2)
        .padding(.horizontal, 7)
        .onCard(radius: 6, look.srf, line: look.line)
        .fixedSize()
    }
}

/// The agents to pick from.
struct AgentPicks: View {
    /// The most of it that shows.
    static let most: CGFloat = 240

    let app: AppModel
    let library: LibraryModel
    let form: LibraryFormModel
    let width: CGFloat
    let room: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ScrollViewReader { place in
            AtMost(height: min(Self.most, room) - 2) {
                VStack(spacing: 2) {
                    ForEach(Array(form.offered.enumerated()), id: \.element.id) { nth, agent in
                        row(agent, isLit: library.lit == nth).id(nth)
                    }
                }
                .padding(4)
            }
            .onChange(of: library.lit) { if let lit = library.lit { place.scrollTo(lit) } }
        }
        .frame(width: max(0, width - 2))
        .onCard(radius: 8, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.3), y: 10, blur: 30)], radius: 8)
    }

    private func row(_ agent: LibraryAgent, isLit: Bool) -> some View {
        let isOn = form.agents.contains(agent.id)
        return Press(agent.title, radius: 6) {
            app.pick(agent: agent.id, for: form)
        } content: { isHovered in
            HStack(spacing: 9) {
                Logo(tool: agent.id, size: 15)
                Line(agent.title, 13).frame(maxWidth: .infinity, alignment: .leading)
                if isOn { Icon(.check, 14, stroke: 2.5) }
            }
            .foregroundStyle(isOn ? look.high : look.med)
            .padding(.vertical, 7)
            .padding(.horizontal, 9)
            .background(box(6).fill(look.srf.opacity(isOn || isHovered ? 1 : 0)))
            .overlay { if isLit { box(6).strokeBorder(look.ink(0.35), lineWidth: 2) } }
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

extension AppModel {
    /// Picks an agent in the open list, which goes on unless one is all.
    func pick(agent: String, for form: LibraryFormModel) {
        form.turn(agent: agent)
        if form.isForOne { closeMenu() }
    }
}
