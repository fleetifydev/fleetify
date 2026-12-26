import FleetifyCore
import SwiftUI

/// The form that makes a routine or changes one (`NewRoutineForm`).
struct RoutineFormView: View {
    let app: AppModel
    let routines: RoutinesModel
    @Bindable var form: RoutineFormModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            RoutineBack(name: "Back to Routines") { routines.leaveForm() }
            head
            section("Identity")
            identity
            section("Instructions")
            RoutineInstructions(app: app, form: form).padding(.bottom, 18)
            section("Target")
            RoutineChoices(
                all: [
                    RoutineChoice(name: "New session each run", isOn: !form.look.resumes) { form.set(resumes: false) },
                    RoutineChoice(name: "Resume existing session", isOn: form.look.resumes) { form.set(resumes: true) },
                ],
                above: 5, beside: 12
            )
            Group {
                if form.look.resumes { RoutineSessions(form: form) } else { RoutineNewSession(app: app, form: form) }
            }
            .padding(.top, 12)
            .padding(.bottom, 22)
            // The folders lie over what is below.
            .zIndex(1)
            section("Schedule")
            schedule.padding(.bottom, 22)
            foot
        }
        .task { await form.follow() }
    }

    private var head: some View {
        let isNew = form.id == nil
        return VStack(alignment: .leading, spacing: 4) {
            Line(isNew ? "New routine" : "Edit \(form.was ?? "")", 18, .semibold, spacing: -0.01, leading: 1.1)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            Paragraph(
                isNew
                    ? """
                    Anything an agent can do — code review, email triage, briefings, daily digests — packaged into a \
                    task that runs on its own.
                    """ : "Changes apply to the next scheduled run. The run history stays attached.",
                12, leading: 1.45
            )
            .foregroundStyle(look.dim)
        }
        .padding(.bottom, 16)
    }

    private func section(_ name: String) -> some View {
        RoutineCapitals(name, 10.5).padding(.bottom, 8).accessibilityAddTraits(.isHeader)
    }

    private var identity: some View {
        RoutineColumns(all: [(0, 1), (0, 1.4)], gap: 8) {
            RoutineNamed("Name", isRequired: true) {
                RoutineBox(name: "Name", hint: "daily-briefing", text: $form.name)
            }
            RoutineNamed("Description", isRequired: true) {
                RoutineBox(
                    name: "Description", hint: "One-line description of what this routine does", text: $form.about
                )
            }
        }
        .padding(.bottom, 18)
    }

    private var schedule: some View {
        let all: [(RoutineWhen, String)] = [
            (.manual, "Manual"), (.hourly, "Hourly"), (.daily, "Daily"), (.weekdays, "Weekdays"), (.weekly, "Weekly"),
        ]
        return VStack(alignment: .leading, spacing: 0) {
            RoutineChoices(
                all: all.map { when, name in
                    RoutineChoice(name: name, isOn: form.look.when == when) { form.set(when: when) }
                },
                above: 4, beside: 10
            )
            if form.look.hasTime {
                HStack(spacing: 8) {
                    Line("At", 12).foregroundStyle(look.low)
                    RoutineTimeField(form: form)
                }
                .padding(.top, 10)
            }
            if form.look.when != .manual { awake.padding(.top, 12) }
        }
    }

    private var awake: some View {
        HStack(alignment: .top, spacing: 9) {
            Icon(.info, 12).foregroundStyle(look.dim).padding(.top, 1)
            Paragraph(
                """
                Local routines only run while Fleet is open. For always-on schedules, enable launch on login.
                """, 11.5, leading: 1.45
            )
            .foregroundStyle(look.low)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 8)
        .padding(.horizontal, 11)
        .onCard(radius: 7, look.theme.color.surface.sidebar, line: look.cardLine)
    }

    private var foot: some View {
        let save = form.id == nil ? "Create" : "Save changes"
        return HStack(spacing: 8) {
            Spacer(minLength: 0)
            RoutinePill(name: "Cancel", kind: .outlined) {
                routines.leaveForm()
            } content: {
                Line("Cancel", 11.5, .medium)
            }
            RoutinePill(name: save, kind: .filled) {
                routines.saveForm()
            } content: {
                Line(save, 11.5, .medium)
            }
            .disabled(!form.look.isReady)
            .opacity(form.look.isReady ? 1 : 0.4)
        }
        .padding(.top, 8)
    }
}

/// What a part of the form is called, over it.
struct RoutineNamed<Content: View>: View {
    let name: String
    let isRequired: Bool
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String, isRequired: Bool = false, @ViewBuilder content: () -> Content) {
        self.name = name
        self.isRequired = isRequired
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 4) {
                Line(name, 11, .medium).foregroundStyle(look.low)
                if isRequired { Line("*", 11, .medium).foregroundStyle(settingsRed).accessibilityLabel("required") }
            }
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A field for one line.
struct RoutineBox: View {
    let name: String
    let hint: String
    var isCode = false
    var size: CGFloat = 12
    @Binding var text: String
    var focused: @MainActor (Bool) -> Void = { _ in }

    var body: some View {
        PluginField(
            name: name, hint: hint, isCode: isCode, size: size, above: 7, beside: 10, isLit: false, text: $text,
            focused: focused
        )
    }
}

// MARK: What its agent is told

/// The instructions, and what the agent may do without asking.
private struct RoutineInstructions: View {
    let app: AppModel
    @Bindable var form: RoutineFormModel

    private static let line: CGFloat = 18.6
    private static let hint = """
        What should this routine do? e.g. Summarize my unread emails and draft replies to the urgent ones. Or: post a \
        daily standup to #team based on yesterday's commits.
        """

    /// How high the user made it.
    @State private var height: CGFloat?
    /// Where the button of the modes is in the window.
    @State private var button = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        let height = height ?? 4 * Self.line
        VStack(spacing: 0) {
            CodeArea(
                text: $form.openInstructions, name: "Instructions", size: 12, line: Self.line, rows: nil,
                // One that is made anew keeps the keyboard.
                isCode: false, startsFocused: form.writesInstructions, color: look.high, wash: look.ink(0.2),
                focused: { form.writesInstructions = $0 }
            )
            .id(form.written)
            .background(alignment: .topLeading) {
                if form.instructions.isEmpty {
                    Paragraph(Self.hint, 12, leading: 1.55)
                        .foregroundStyle(look.high.opacity(0.5))
                        .accessibilityHidden(true)
                }
            }
            .frame(height: height)
            .padding(.vertical, 10)
            .padding(.horizontal, 12)
            .overlay(alignment: .bottomTrailing) { HeightCorner(height: $height, now: height, least: 64) }
            .padding(.bottom, 6)
            look.cardLine.frame(height: 1)
            HStack(spacing: 10) {
                HStack(spacing: 4) {
                    if form.look.hasEnhancer { wand }
                    result
                }
                Spacer(minLength: 0)
                if let mode = form.look.mode { modes(mode) }
            }
            .padding(.vertical, 6)
            .padding(.horizontal, 8)
        }
        .onCard(radius: 8, look.theme.color.surface.sidebar, line: look.cardLine)
        .overlay { if form.enhanced == .underway { EdgeLight(radius: 8, color: look.ink(0.55)) } }
    }

    private var wand: some View {
        let isBusy = form.enhanced == .underway
        let blue: UInt32 = 0x60a5fa
        let color = isBusy ? rgb(blue, 0.95) : form.canEnhance ? look.high : look.dim
        let hint = isBusy ? "Enhancing…" : form.canEnhance ? "Enhance prompt (⌘I)" : "Type a prompt to enhance"
        return Press("Enhance prompt", radius: 5, ring: .own, hint: hint) {
            form.enhance()
        } content: { isHovered in
            Icon(.wand, 12, stroke: 1.75)
                .foregroundStyle(color)
                .frame(width: 22, height: 22)
                .background(box(5).fill(isBusy ? rgb(blue, 0.1) : look.ink(isHovered ? 0.08 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .disabled(!form.canEnhance)
    }

    @ViewBuilder private var result: some View {
        switch form.enhanced {
        case .no, .underway: EmptyView()
        case .instead:
            Press("Undo enhance", radius: 5, ring: .own, hint: "Undo enhance") {
                form.undoEnhance()
            } content: { isHovered in
                Icon(.undo, 11, stroke: 1.8)
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .frame(width: 22, height: 22)
                    .background(box(5).fill(look.ink(isHovered ? 0.08 : 0)))
                    .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            }
        case .says(let says):
            HStack(spacing: 4) {
                Icon(.sparkles, 9, stroke: 1.6)
                Line(says, 10.5)
            }
            .foregroundStyle(look.ghost)
            .padding(.leading, 4)
        }
    }

    private func modes(_ mode: RoutineMode) -> some View {
        let isOpen = if case .routineModes = app.menu { true } else { false }
        let title = "Permission mode: \(mode.name)"
        return Press(title, radius: 5, ring: .own, hint: title) {
            if isOpen { return app.closeMenu() }
            form.modesOpened()
            app.open(.routineModes(by: button))
        } content: { isHovered in
            Line(mode.name, 12, .semibold, spacing: 0.005)
                .foregroundStyle(mode.isLoud ? RoutineModeMenu.loud : look.low)
                .padding(.vertical, 3)
                .padding(.horizontal, 7)
                .background(box(5).fill(look.ink(isHovered || isOpen ? 0.05 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .fixedSize()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { button = $0 }
    }
}

/// A light that goes round an edge while something is being written
/// (`border-trace` in `globals.css`).
private struct EdgeLight: View {
    /// How long the light is, and what is dark after it.
    private static let dash: [CGFloat] = [120, 700]
    private static let takes = 3.2

    let radius: CGFloat
    let color: Color

    @State private var start = Date.now
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if !reduceMotion {
            TimelineView(.animation(minimumInterval: 1.0 / 30)) { time in
                let turns = time.date.timeIntervalSince(start) / Self.takes
                let along = Self.dash.reduce(0, +) * CGFloat(turns.truncatingRemainder(dividingBy: 1))
                box(radius)
                    .strokeBorder(color, style: StrokeStyle(lineWidth: 1, dash: Self.dash, dashPhase: -along))
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

/// The menu of what an agent may do without asking (`PermissionPicker`).
struct RoutineModeMenu: View {
    static let loud = rgb(0xeab308)

    let app: AppModel
    let form: RoutineFormModel
    /// It is over its button.
    let isOver: Bool

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("Mode", 10.5, .medium)
                .foregroundStyle(look.dim)
                .padding(EdgeInsets(top: 5, leading: 9, bottom: 4, trailing: 9))
            ForEach(Array(form.look.modes.enumerated()), id: \.element.id) { nth, mode in row(mode, nth) }
        }
        .padding(4)
        .frame(width: 238)
        .onCard(radius: 8, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.42), y: isOver ? -8 : 8, blur: 28)], radius: 8)
    }

    private func row(_ mode: RoutineMode, _ nth: Int) -> some View {
        let isLoud = mode.isOn && mode.isLoud
        let hint = mode.isLocked
            ? "\(mode.name): turned off. Allow it in Settings → General → Permissions." : nil
        return Press(mode.name, radius: 5, hint: hint) {
            app.pick(mode, for: form)
        } content: { isHovered in
            HStack(spacing: 10) {
                Line(mode.name, 12.5, mode.isOn ? .semibold : .medium)
                    .foregroundStyle(isLoud ? Self.loud : look.high)
                    .opacity(mode.isLocked ? 0.45 : 1)
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 7) {
                    if mode.isOn { Icon(.check, 10) }
                    Line(String(nth + 1), 10.5, isCode: true)
                }
                .foregroundStyle(look.dim)
                .fixedSize()
            }
            .padding(.vertical, 5)
            .padding(.horizontal, 10)
            .background(box(5).fill(look.srf.opacity(mode.isOn || isHovered || form.lit == nth ? 1 : 0)))
        }
        .accessibilityAddTraits(mode.isOn ? .isSelected : [])
    }
}

// MARK: The time

/// The field for a time of day, as WebKit's `<input type="time">`: hour, minute
/// and half of the day, each with the keyboard on its own.
private struct RoutineTimeField: View {
    let form: RoutineFormModel

    @FocusState private var focus: RoutineTimePart?
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            ForEach(form.time, id: \.part) { time in
                if time.part == .minute { Line(":", 12) }
                Line(time.says, 12)
                    .monospacedDigit()
                    .padding(.horizontal, 1)
                    .background(focus == time.part ? look.theme.color.selection.normal : .clear)
                    .padding(.leading, time.part == .half ? 3 : 0)
                    .contentShape(Rectangle())
                    .focusable(true, interactions: .edit)
                    .focusEffectDisabled()
                    .focused($focus, equals: time.part)
                    .onTapGesture { focus = time.part }
                    .onKeyPress(phases: [.down, .repeat]) { hears($0, in: time.part) }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(time.name)
                    .accessibilityValue(time.says)
                    .accessibilityAdjustableAction { way in
                        _ = form.press(way == .increment ? "up" : "down", in: time.part)
                    }
            }
        }
        .foregroundStyle(look.high)
        .fixedSize()
        .padding(.vertical, 5)
        .padding(.horizontal, 9)
        .onCard(radius: 6, look.theme.color.surface.sidebar, line: look.cardLine)
        .contentShape(Rectangle())
        // The room around the parts is the field's too.
        .onTapGesture { focus = .hour }
    }

    private func hears(_ press: KeyPress, in part: RoutineTimePart) -> KeyPress.Result {
        guard press.modifiers.isDisjoint(with: [.command, .control, .option]) else { return .ignored }
        let key =
            switch press.key {
            case .upArrow: "up"
            case .downArrow: "down"
            case .leftArrow: "left"
            case .rightArrow: "right"
            default: press.characters.lowercased()
            }
        guard let typed = form.press(key, in: part) else { return .ignored }
        if let next = typed.goTo { focus = next }
        return .handled
    }
}
