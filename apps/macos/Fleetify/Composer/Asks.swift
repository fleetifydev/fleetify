import FleetifyCore
import SwiftUI

// What the agent asks of the user, over the field: its questions, one by one,
// and whether it may use a tool (`chat/permission-detail.tsx`).

struct QuestionPanel: View {
    @Bindable var composer: ComposerModel
    let question: ComposerQuestion

    @FocusState private var isInOwn: Bool
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Line("QUESTION", Typography.Size.s10, .semibold, spacing: 0.03).foregroundStyle(look.dim)
                Spacer(minLength: 0)
                if question.count > 1 { Steps(step: question.step, count: question.count) }
            }
            .padding(.bottom, 7)
            Paragraph(question.question, Typography.Size.s13_5, .semibold, leading: 1.4)
                .foregroundStyle(look.high)
                .padding(.bottom, 9)
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(question.options.enumerated()), id: \.offset) { _, option in
                    OptionRow(option: option, isOneOfMany: question.many) {
                        composer.act { $0.pickOption(option: option.label) }
                    }
                }
                if let own = question.own { ownAnswer(own) }
            }
            actions
            Rectangle()
                .fill(look.line)
                .frame(height: 1)
                .padding(.top, 9)
                .padding(.horizontal, -13)
        }
        .padding(.top, 12)
        .padding(.horizontal, 13)
        .padding(.bottom, 4)
    }

    /// The field for an answer in the user's own words.
    private func ownAnswer(_ own: OwnAnswer) -> some View {
        let isOn = !own.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        // What a browser gives a hint without a colour of its own.
        let hint = rgb(0x757575)
        return Group {
            if own.isLong {
                TextEditor(text: $composer.ownAnswer)
                    .scrollContentBackground(.hidden)
                    // Its text starts 5 points in.
                    .padding(.horizontal, -5)
                    .background(alignment: .topLeading) {
                        if own.text.isEmpty { Line(own.hint, Typography.Size.s12_5).foregroundStyle(hint) }
                    }
                    .stretches(from: 75, line: 18.75, EdgeInsets(top: 8, leading: 11, bottom: 8, trailing: 11))
            } else {
                TextField("", text: $composer.ownAnswer, prompt: Text(verbatim: own.hint).foregroundStyle(hint))
                    .textFieldStyle(.plain)
                    .onSubmit { composer.goOnWithOwnAnswer() }
                    .frame(height: 18.75)
                    .padding(.horizontal, 11)
                    .padding(.vertical, 8)
            }
        }
        .font(.geist(Typography.Size.s12_5))
        .foregroundStyle(look.high)
        .tint(look.high)
        .focused($isInOwn)
        .accessibilityLabel("Your own answer")
        .onCard(radius: 7, look.ink(isOn ? 0.07 : 0), line: isOn ? look.theme.color.border.strong : look.line)
    }

    private var actions: some View {
        HStack(spacing: 6) {
            plain("Skip", look.dim) { composer.act { $0.skipQuestions() } }
            if question.step > 0 { plain("Back", look.low) { composer.act { $0.previousQuestion() } } }
            Spacer(minLength: 0)
            if question.isAnswered {
                let name = question.step + 1 == question.count ? "Submit" : "Next"
                Press(name, radius: 6) {
                    composer.act { $0.nextQuestion() }
                } content: { _ in
                    Line(name, Typography.Size.s12, .semibold)
                        .foregroundStyle(look.theme.color.surface.page)
                        .padding(.horizontal, 15)
                        .frame(height: 26)
                        .background(box(6).fill(look.high))
                }
            }
        }
        .frame(minHeight: 26)
        .padding(.top, 4)
    }

    private func plain(_ name: String, _ color: Color, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 6, action: action) { _ in
            Line(name, Typography.Size.s12, .medium)
                .foregroundStyle(color)
                .padding(.horizontal, 9)
                .frame(height: 26)
        }
    }
}

/// Which question it is of how many.
private struct Steps: View {
    let step: Int
    let count: Int

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 4) {
            ForEach(Array(0..<count), id: \.self) { nth in
                box(2.5)
                    .fill(nth < step ? look.low : nth == step ? look.high : look.ink(0.18))
                    .frame(width: nth == step ? 14 : 5, height: 5)
            }
            Line("\(step + 1)/\(count)", Typography.Size.s10_5, isCode: true)
                .foregroundStyle(look.dim)
                .padding(.leading, 4)
        }
        .moves(Motion.Easing.ease.animation(0.2), with: step)
    }
}

private struct OptionRow: View {
    let option: ComposerOption
    let isOneOfMany: Bool
    let pick: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let isOn = option.isPicked
        Press(option.label, radius: 7, action: pick) { isHovered in
            HStack(alignment: .top, spacing: 10) {
                mark.padding(.top, 0.5)
                VStack(alignment: .leading, spacing: 2) {
                    Paragraph(option.label, Typography.Size.s12_5, .medium, leading: 1.35)
                        .foregroundStyle(isOn ? look.high : look.med)
                    if let about = option.about {
                        Paragraph(about, Typography.Size.s11_5, leading: 1.4).foregroundStyle(look.dim)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 9)
            .onCard(
                radius: 7,
                look.ink(isOn ? 0.07 : isHovered ? 0.04 : 0),
                line: isOn ? look.theme.color.border.strong : look.line
            )
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            .moves(Motion.Easing.ease.animation(0.12), with: isOn)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private var mark: some View {
        let isOn = option.isPicked
        let radius: CGFloat = isOneOfMany ? 5 : 8.5
        return box(radius)
            .fill(look.high.opacity(isOn ? 1 : 0))
            .overlay(box(radius).strokeBorder(isOn ? look.high : look.ink(0.28), lineWidth: 1.5))
            .overlay {
                if isOn { Icon(.check, 11, stroke: 3).foregroundStyle(look.theme.color.surface.page) }
            }
            .frame(width: 17, height: 17)
    }
}

// MARK: Whether it may

struct PermissionPanel: View {
    let composer: ComposerModel
    let permission: ComposerPermission
    /// How high the window is.
    let window: CGFloat

    @State private var showsAll = false
    @State private var showsInput = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Line(permission.question, Typography.Size.s14, spacing: Typography.Tracking.minus5)
                    .foregroundStyle(look.high)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Line(permission.tool, Typography.Size.s11_5).foregroundStyle(look.dim)
            }
            .padding(.bottom, 8)
            VStack(alignment: .leading, spacing: 4) {
                if !permission.detail.isEmpty {
                    detail(permission.detail, most: permission.isLong && !showsAll ? 168 : window * 0.5)
                }
                if permission.isLong || permission.input != nil {
                    HStack(spacing: 4) {
                        if permission.isLong {
                            toggle(showsAll ? "Show less" : "Show all · \(permission.lines) lines") { showsAll.toggle() }
                        }
                        if permission.input != nil { toggle("Full input") { showsInput.toggle() } }
                    }
                }
                if showsInput, let input = permission.input { detail(input, most: window * 0.4) }
            }
            .padding(.bottom, 8)
            actions
        }
        .padding(.top, 12)
        .padding(.horizontal, 14)
        .padding(.bottom, 11)
        .overlay(alignment: .bottom) { Rectangle().fill(look.ink(0.07)).frame(height: 1) }
    }

    private func detail(_ text: String, most: CGFloat) -> some View {
        AtMost(height: max(0, most - 2)) {
            RichText(
                content: RichContent(
                    text, Typography.Size.s12_5, TextLook(color: look.med, isCode: true), leading: 1.55, wrap: .letters
                ),
                isOnSurface: true
            )
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
        }
        .onCard(radius: 8, look.ink(0.035), line: look.ink(0.06))
    }

    private func toggle(_ name: String, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 5, action: action) { isHovered in
            Line(name, Typography.Size.s11_5, .medium)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .padding(.horizontal, 6)
                .frame(height: 20)
        }
    }

    private var actions: some View {
        HStack(spacing: 4) {
            action("Deny", "Esc") { composer.act { $0.deny() } }
            Spacer(minLength: 0)
            if permission.canAlwaysAllow {
                let hint = "Allow this exact command or path every time for this agent"
                action("Always allow", "⌘⇧↵", hint: hint) { composer.act { $0.allow(always: true) } }
            }
            action("Allow", "⌘↵", isPrimary: true) { composer.act { $0.allow(always: false) } }
        }
    }

    private func action<Answer>(
        _ name: String, _ keys: String, hint: String? = nil, isPrimary: Bool = false,
        _ action: @escaping @MainActor () -> Answer
    ) -> some View {
        Press(name, radius: 8, hint: hint) {
            _ = action()
        } content: { isHovered in
            HStack(spacing: 7) {
                Line(name, Typography.Size.s12_5).foregroundStyle(isPrimary || isHovered ? look.high : look.low)
                Line(keys, Typography.Size.s10_5).foregroundStyle(look.dim)
            }
            .padding(.horizontal, 11)
            .frame(height: 28)
            .background(box(8).fill(look.ink(isPrimary ? (isHovered ? 0.18 : 0.12) : isHovered ? 0.06 : 0)))
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
    }
}
