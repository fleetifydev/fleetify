import FleetifyCore
import SwiftUI

/// The agent's questions on an open card (`fleet/card-questions.tsx`), all at
/// once.
struct FleetCardQuestions: View {
    let id: String
    let form: FleetForm
    let map: FleetMapModel

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            CardLine("QUESTION", 10, 15, .semibold, spacing: 0.03)
                .foregroundStyle(look.dim)
                .room(.bottom, 9)
            ForEach(Array(form.questions.enumerated()), id: \.offset) { nth, question in
                asked(question, nth).room(.bottom, 12)
            }
            answers
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .room(.vertical, 11)
        .room(.horizontal, 13)
        // The map isn't dragged by it.
        .contentShape(Rectangle())
        .onTapGesture {}
        .boxed(8, look.theme.color.surface.sidebar, line: look.line)
        .room(.bottom, 6)
    }

    private func asked(_ question: FleetQuestion, _ nth: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            CardText(question.text, 13.5, 19.575, .semibold)
                .foregroundStyle(look.high)
                .room(.bottom, 8)
            CardColumn(5) {
                ForEach(Array(question.options.enumerated()), id: \.offset) { _, option in
                    FleetCardOption(option: option, isOneOfMany: question.isMultiple) {
                        map.pick(id, form.requestId, nth, option.label)
                    }
                }
                if question.takesOwn {
                    let place = FleetOwnWords.Place(session: id, request: form.requestId, question: nth)
                    OwnField(hint: question.hint, words: FleetOwnWords(map: map, place: place)) {
                        map.submit(id, form.requestId)
                    }
                }
            }
        }
    }

    private var answers: some View {
        CardRow(6) {
            Spacer(minLength: 0)
            Press("Skip", radius: 6 * scale) {
                if !isPressedAgain { map.skip(id, form.requestId) }
            } content: { _ in
                CardLine("Skip", 12, 18, .medium)
                    .foregroundStyle(look.dim)
                    .fixedSize()
                    .room(.horizontal, 10)
                    .frame(height: 26 * scale)
            }
            Press("Submit", radius: 6 * scale, pointer: form.isComplete ? .hand : .arrow) {
                if form.isComplete { map.submit(id, form.requestId) }
            } content: { _ in
                CardLine("Submit", 12, 18, .semibold)
                    .foregroundStyle(form.isComplete ? look.theme.color.surface.page : look.low)
                    .fixedSize()
                    .room(.horizontal, 12)
                    .frame(height: 24 * scale)
                    .boxed(6, form.isComplete ? look.high : look.ink(0.07), line: look.ink(0.12))
            }
            .accessibilityHint(form.isComplete ? "" : "Answer every question first")
        }
        .room(.top, 4)
    }
}

/// An answer to pick.
private struct FleetCardOption: View {
    let option: FleetOption
    let isOneOfMany: Bool
    let pick: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    var body: some View {
        let isOn = option.isPicked
        let fade = Motion.Easing.ease.animation(0.12)
        Press(option.label, radius: 6 * scale, action: pick) { isHovered in
            CardRow(9, .top) {
                mark.room(.top, 1)
                CardColumn(2) {
                    CardText(option.label, 12.5, 16.875, .medium).foregroundStyle(isOn ? look.high : look.med)
                    if let about = option.about {
                        CardText(about, 11.5, 16.1).foregroundStyle(look.dim)
                    }
                }
            }
            .room(.vertical, 8)
            .room(.horizontal, 11)
            .padding(line)
            .background {
                ZStack {
                    box(6 * scale).fill(look.ink(isOn ? 0.07 : isHovered ? 0.04 : 0))
                    box(6 * scale)
                        .strokeBorder(isOn ? look.theme.color.border.strong : look.line, lineWidth: line)
                }
                .moves(fade, with: isHovered)
                .moves(fade, with: isOn)
            }
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private var mark: some View {
        let isOn = option.isPicked
        let shape = box((isOneOfMany ? 4 : 7) * scale)
        let dot: (size: CGFloat, radius: CGFloat) = isOneOfMany ? (6, 1.5) : (5, 2.5)
        return shape
            .fill(look.high.opacity(isOn ? 1 : 0))
            .overlay(shape.strokeBorder(isOn ? look.high : look.ink(0.3), lineWidth: line))
            .overlay {
                if isOn {
                    box(dot.radius * scale)
                        .fill(look.theme.color.surface.page)
                        .frame(width: dot.size * scale, height: dot.size * scale)
                }
            }
            .frame(width: 14 * scale, height: 14 * scale)
    }
}

/// The field for an answer in the user's own words.
private struct OwnField: View {
    let hint: String
    @Bindable var words: FleetOwnWords
    let submit: @MainActor () -> Void

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    var body: some View {
        let isOn = !words.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        // What a browser gives a hint without a colour of its own.
        TextField("", text: $words.text, prompt: Text(verbatim: hint).foregroundStyle(rgb(0x757575)))
            .textFieldStyle(.plain)
            .font(.geist(12.5 * scale))
            .foregroundStyle(look.high)
            .tint(look.high)
            .focused($isFocused)
            .onSubmit { submit() }
            .accessibilityLabel("Your own answer")
            .room(.horizontal, 11)
            .frame(height: 36.8 * scale - 2 * line)
            .contentShape(Rectangle())
            .onTapGesture { isFocused = true }
            .boxed(6, look.ink(isOn ? 0.07 : 0), line: isOn ? look.theme.color.border.strong : look.line)
            // The camera leaves the user alone while they write.
            .onChange(of: isFocused) { words.map.setTyping(isFocused, at: words.place) }
            .onDisappear { words.map.setTyping(false, at: words.place) }
    }
}
