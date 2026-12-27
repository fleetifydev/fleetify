import FleetifyCore
import SwiftUI

/// The dialog in which the user writes a pull request (`git/pr-dialog.tsx`).
struct PullDialog: View {
    let form: PullFormModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
                .contentShape(Rectangle())
                .onTapGesture { form.pressedBeside() }
                .accessibilityHidden(true)
            Group {
                if case .made(let number, let url) = form.stands {
                    PullIsMade(form: form, number: number, url: url)
                } else {
                    AtMost(height: window * 0.88) { PullFields(form: form) }
                }
            }
            .frame(maxWidth: 598)
            .onCard(radius: 12, look.theme.color.surface.popover, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.5), y: 24, blur: 64)], radius: 12)
            // A press on the dialog isn't one on what is around it.
            .contentShape(box(12))
            .onTapGesture {}
            .padding(16)
            .comesIn(Motion.Easing.ease.animation(0.18), from: CGSize(width: 0, height: 3))
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel("Create pull request")
    }
}

private struct PullFields: View {
    @Bindable var form: PullFormModel

    private static let line: CGFloat = 12.5 * 1.55

    /// How high the user made the field.
    @State private var height: CGFloat?
    @State private var isInText = false
    @FocusState private var isInTitle: Bool
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            head
            look.line.frame(height: 1)
            VStack(alignment: .leading, spacing: 16) {
                title
                text
                draft
                if let commits = form.commits { Paragraph(commits, 11).foregroundStyle(look.dim) }
                if case .failed(let why) = form.stands { wrong(why) }
            }
            .padding(EdgeInsets(top: 16, leading: 22, bottom: 18, trailing: 22))
            look.line.frame(height: 1)
            foot
        }
        .onAppear { isInTitle = true }
    }

    private var head: some View {
        HStack(alignment: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: 7) {
                HStack(spacing: 8) {
                    Icon(.gitPullRequest, 14, stroke: 1.85).foregroundStyle(look.med)
                    Line("Create pull request", 14.5, .semibold)
                        .foregroundStyle(look.high)
                        .accessibilityAddTraits(.isHeader)
                }
                HStack(spacing: 6) {
                    branch(form.head, look.high)
                    Text(verbatim: "→").foregroundStyle(look.dim)
                    branch(form.base, look.med)
                }
                .font(.code(11.5, .medium))
            }
            Spacer(minLength: 0)
            Press("Close", radius: 6, hint: "Close (Esc)") {
                form.close()
            } content: { isHovered in
                Icon(.x, 16)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 26, height: 26)
            }
        }
        .padding(EdgeInsets(top: 18, leading: 22, bottom: 14, trailing: 16))
    }

    private func branch(_ name: String, _ color: Color) -> some View {
        Text(verbatim: name)
            .lineLimit(1)
            .truncationMode(.middle)
            .foregroundStyle(color)
            .modifier(AsWideAs(most: 240))
            .help(name)
    }

    // MARK: The fields

    private var title: some View {
        VStack(alignment: .leading, spacing: 6) {
            over("Title", .title)
            TextField("", text: $form.title, prompt: hint("Short summary…"))
                .textFieldStyle(.plain)
                .font(.geist(13.5, .medium))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isInTitle)
                .accessibilityLabel("Title")
                .frame(height: 13.5 * Typography.Body.leading)
                .padding(.vertical, 9)
                .padding(.horizontal, 12)
                .onCard(radius: 8, look.theme.color.surface.card, line: edge(isInTitle))
                .contentShape(Rectangle())
                // The room around the words is the field's too.
                .onTapGesture { isInTitle = true }
            unwritten(.title)
        }
    }

    private var text: some View {
        let height = height ?? 160
        return VStack(alignment: .leading, spacing: 6) {
            over("Description · Markdown", .text)
            CodeArea(
                text: $form.openText, name: "Description", size: 12.5, line: Self.line, rows: nil, isCode: true,
                color: look.high, wash: look.ink(0.2), focused: { isInText = $0 }
            )
            .background(alignment: .topLeading) {
                if form.text.isEmpty {
                    hint("What changed and why?").font(.code(12.5)).accessibilityHidden(true)
                }
            }
            .frame(height: height)
            .padding(EdgeInsets(top: 10, leading: 12, bottom: 9, trailing: 12))
            .overlay(alignment: .bottomTrailing) { HeightCorner(height: $height, now: height, least: 160) }
            .onCard(radius: 8, look.theme.color.surface.card, line: edge(isInText))
            if form.tooMuch > 0 {
                Paragraph(
                    """
                    Body is \(form.text.count) chars; GitHub caps PR descriptions around 65,000. The last \
                    \(form.tooMuch) chars will be replaced by "[…body truncated]" when submitting.
                    """, 11
                )
                .foregroundStyle(rgb(0xfbbf24))
            }
            unwritten(.text)
        }
    }

    private var draft: some View {
        HStack(spacing: 10) {
            SettingSwitch(name: "Open as draft", isOn: form.isDraft) { form.isDraft.toggle() }
                .disabled(form.stands == .making)
            VStack(alignment: .leading, spacing: 1) {
                Line("Open as draft", 12.5).foregroundStyle(look.high)
                Line("Reviewers won't be requested until you mark it ready.", 11).foregroundStyle(look.dim)
            }
        }
    }

    private func hint(_ text: String) -> Text { Text(verbatim: text).foregroundStyle(look.high.opacity(0.5)) }

    private func edge(_ isOn: Bool) -> Color { isOn ? look.theme.color.border.strong : look.line }

    /// What a field is for, and the agent to write it.
    private func over(_ name: String, _ part: PullFormModel.Part) -> some View {
        HStack(spacing: 0) {
            Line(name, 11.5, .medium).foregroundStyle(look.dim)
            Spacer(minLength: 0)
            let isWriting = form.writing == part
            let says = isWriting ? "Generating…" : form.wrote.contains(part) ? "Regenerate" : "Generate with AI"
            Press("\(says): \(name)", radius: 4) {
                form.write(part)
            } content: { isHovered in
                HStack(spacing: 5) {
                    if isWriting {
                        Loader(size: 10, stroke: 2, color: look.low).fixedSize()
                    } else {
                        Icon(.sparkles, 10)
                    }
                    Line(says, 11)
                }
                .foregroundStyle(isHovered ? look.high : look.low)
            }
            .disabled(form.writing != nil || form.stands == .making)
            .opacity(form.writing == nil || isWriting ? 1 : 0.5)
        }
    }

    @ViewBuilder
    private func unwritten(_ part: PullFormModel.Part) -> some View {
        if let unwritten = form.unwritten, unwritten.part == part {
            Paragraph(unwritten.why, 11).foregroundStyle(settingsRed)
        }
    }

    private func wrong(_ why: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Icon(.circleAlert, 12).padding(.top, 2)
            Paragraph(why, 12, leading: 1.45)
        }
        .foregroundStyle(settingsRed)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 12)
        .padding(.horizontal, 14)
        .onCard(radius: 8, settingsRed.opacity(0.08), line: settingsRed.opacity(0.35))
    }

    // MARK: Its end

    private var foot: some View {
        let isMaking = form.stands == .making
        let name = form.isDraft ? "Create draft PR" : "Create PR"
        return HStack(spacing: 8) {
            Text(verbatim: "⌘↵ to submit").font(.code(11)).foregroundStyle(look.ghost)
            Spacer(minLength: 0)
            Press("Cancel", radius: 7) {
                form.close()
            } content: { isHovered in
                Line("Cancel", 12.5, .medium)
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .padding(.vertical, 7)
                    .padding(.horizontal, 14)
                    .overlay(box(7).strokeBorder(look.line, lineWidth: 1))
            }
            Press(name, radius: 7) {
                form.make()
            } content: { _ in
                HStack(spacing: 6) {
                    if isMaking { Loader(size: 12, stroke: 2, color: look.theme.color.surface.card).fixedSize() }
                    Line(isMaking ? "Creating…" : name, 12.5, .semibold)
                }
                .foregroundStyle(look.theme.color.surface.card)
                .padding(.vertical, 7)
                .padding(.horizontal, 16)
                .background(box(7).fill(look.high))
            }
            .disabled(!form.canMake)
            .opacity(form.canMake || isMaking ? 1 : 0.5)
        }
        .padding(EdgeInsets(top: 12, leading: 22, bottom: 14, trailing: 22))
    }
}

private struct PullIsMade: View {
    let form: PullFormModel
    let number: UInt64
    let url: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 12) {
            Icon(.check, 20)
                .foregroundStyle(rgb(0x22c55e))
                .frame(width: 44, height: 44)
                .background(Circle().fill(rgb(0x22c55e, 0.12)))
            Line("Pull request created", 15, .semibold).foregroundStyle(look.high)
            Line("#\(number) opened on the remote.", 12.5).foregroundStyle(look.dim)
            HStack(spacing: 8) {
                button("Open in GitHub", isMain: false) {
                    openPage(url)
                    form.close()
                }
                button("Done", isMain: true) { form.close() }
            }
            .padding(.top, 6)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 36)
        .padding(.horizontal, 32)
    }

    private func button(_ name: String, isMain: Bool, action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 7, action: action) { isHovered in
            Line(name, 12.5, isMain ? .semibold : .medium)
                .foregroundStyle(isMain ? look.theme.color.surface.card : isHovered ? look.high : look.med)
                .padding(.vertical, 7)
                .padding(.horizontal, 15)
                .background(box(7).fill(isMain ? look.high : .clear))
                .overlay(box(7).strokeBorder(isMain ? .clear : look.line, lineWidth: 1))
        }
    }
}
