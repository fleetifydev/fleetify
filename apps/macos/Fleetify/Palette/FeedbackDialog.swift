import FleetifyCore
import SwiftUI

/// The dialog that sends feedback (`feedback-modal.tsx`).
struct FeedbackDialog: View {
    let feedback: FeedbackModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.5)
                .contentShape(Rectangle())
                .onTapGesture { feedback.pressedBeside() }
                .accessibilityHidden(true)
            let isSent = feedback.stands == .sent
            Group {
                if isSent { FeedbackThanks() } else {
                    AtMost(height: window - 34) { FeedbackForm(feedback: feedback) }
                }
            }
            .frame(maxWidth: (isSent ? 360 : 460) - 2)
            .onCard(radius: 16, look.theme.color.surface.card, line: feedbackEdge(look))
            .shadows([TokenShadow(.black.opacity(0.45), y: 24, blur: 64)], radius: 16)
            // A press on the dialog isn't one on what is around it.
            .contentShape(box(16))
            .onTapGesture {}
            .padding(16)
            .comesIn(Motion.Easing.ease.animation(0.18), from: CGSize(width: 0, height: 3))
            // The thanks come in as the dialog did.
            .id(isSent)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel("Share feedback")
    }
}

/// The dialog's own edge, and that of what is in it.
private func feedbackEdge(_ look: Look) -> Color { look.sidebarLine }

private struct FeedbackForm: View {
    @Bindable var feedback: FeedbackModel

    private static let line: CGFloat = 13 * 1.6

    /// How high the user made the field.
    @State private var height: CGFloat?
    @State private var isWriting = false
    @FocusState private var isInEmail: Bool
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            head
            subjects.padding(.top, 16)
            VStack(alignment: .leading, spacing: 10) {
                text
                HStack(spacing: 8) {
                    email
                    attach
                }
                if !feedback.pictures.isEmpty { pictures }
                if let trouble = feedback.trouble { wrong(trouble) }
            }
            .padding(.top, 14)
            foot
        }
        .padding(.horizontal, 20)
    }

    private var head: some View {
        HStack(alignment: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                Line("Share feedback", 15, .bold, spacing: -0.025)
                    .foregroundStyle(look.high)
                    .frame(height: 23)
                    .accessibilityAddTraits(.isHeader)
                Line("Help us make Fleetify better.", 12).foregroundStyle(look.dim)
            }
            Spacer(minLength: 0)
            Press("Close", radius: 6, ring: .own, hint: "Close (Esc)") {
                feedback.close()
            } content: { isHovered in
                Icon(.x, 13)
                    .foregroundStyle(isHovered ? look.med : look.dim)
                    .frame(width: 26, height: 26)
                    .background(box(6).fill(look.srf.opacity(isHovered ? 1 : 0)))
            }
            .padding(.top, -2)
        }
        .padding(.top, 20)
    }

    /// What it is about.
    private var subjects: some View {
        Wrapped(gap: 6) {
            ForEach(FeedbackModel.subjects, id: \.about) { subject in
                let isOn = subject.about == feedback.about
                Press(subject.name, radius: 15, ring: .own) {
                    feedback.about = subject.about
                } content: { _ in
                    Line(subject.name, 12, .medium)
                        .foregroundStyle(isOn ? look.high : look.dim)
                        .padding(.vertical, 6)
                        .padding(.horizontal, 13)
                        .background(box(15).fill(look.srf.opacity(isOn ? 1 : 0)))
                        .overlay(box(15).strokeBorder(edge(isOn), lineWidth: 1))
                        .moves(Motion.Easing.ease.animation(0.12), with: isOn)
                }
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
    }

    private func edge(_ isOn: Bool) -> Color { isOn ? look.theme.color.border.strong : feedbackEdge(look) }

    // MARK: The fields

    private var text: some View {
        let height = height ?? 5 * Self.line
        return CodeArea(
            text: $feedback.openText, name: "Feedback", size: 13, line: Self.line, rows: nil, isCode: false,
            color: look.high, wash: look.ink(0.2), focused: { isWriting = $0 }
        )
        .background(alignment: .topLeading) {
            if feedback.text.isEmpty {
                Paragraph(feedback.asks, 13, leading: 1.6)
                    .foregroundStyle(look.high.opacity(0.5))
                    .accessibilityHidden(true)
            }
        }
        .frame(height: height)
        .padding(EdgeInsets(top: 10, leading: 12, bottom: 9, trailing: 12))
        .overlay(alignment: .bottomTrailing) { HeightCorner(height: $height, now: height, least: 88) }
        .onCard(radius: 9, look.srf, line: edge(isWriting))
        .moves(Motion.Easing.ease.animation(0.12), with: isWriting)
    }

    private var email: some View {
        TextField(
            "", text: $feedback.email,
            prompt: Text(verbatim: "Email (optional)").foregroundStyle(look.high.opacity(0.5))
        )
        .textFieldStyle(.plain)
        .font(.geist(12.5))
        .foregroundStyle(look.high)
        .tint(look.high)
        .focused($isInEmail)
        .accessibilityLabel("Email, optional")
        .frame(height: 12.5 * Typography.Body.leading)
        .padding(.vertical, 7)
        .padding(.horizontal, 10)
        .onCard(radius: 7, look.srf, line: edge(isInEmail))
        .moves(Motion.Easing.ease.animation(0.12), with: isInEmail)
        .contentShape(Rectangle())
        // The room around the words is the field's too.
        .onTapGesture { isInEmail = true }
    }

    // MARK: The pictures

    private var attach: some View {
        let count = feedback.pictures.count
        return Press("Attach image", radius: 7, ring: .own, hint: "Attach image (PNG/JPEG, max 5 MB)") {
            feedback.askForPictures()
        } content: { isHovered in
            let isLit = isHovered || count > 0
            Icon(.paperclip, 13)
                .foregroundStyle(isLit ? look.high : look.dim)
                .frame(width: 32, height: 32)
                .background(box(7).fill(look.srf.opacity(isLit ? 1 : 0)))
                .overlay(box(7).strokeBorder(feedbackEdge(look), lineWidth: 1))
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
        }
        .overlay(alignment: .topTrailing) {
            if count > 0 {
                Line(String(count), 8.5, .bold, leading: 1)
                    .foregroundStyle(look.theme.color.surface.card)
                    .frame(width: 14, height: 14)
                    .background(Circle().fill(look.high))
                    .offset(x: 3, y: -3)
                    .allowsHitTesting(false)
            }
        }
        .disabled(!feedback.hasRoom)
        .opacity(feedback.hasRoom ? 1 : 0.4)
    }

    private var pictures: some View {
        Wrapped(gap: 6) {
            ForEach(feedback.pictures) { picture in
                ZStack {
                    if let shown = picture.shown {
                        Image(nsImage: shown).resizable().scaledToFill()
                    } else {
                        Icon(.picture, 16).foregroundStyle(look.dim)
                    }
                }
                .frame(width: 50, height: 50)
                .clipShape(box(5))
                .padding(1)
                .overlay(box(6).strokeBorder(feedbackEdge(look), lineWidth: 1))
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(picture.sent.name)
                .overlay(alignment: .topTrailing) {
                    Press("Remove \(picture.sent.name)", radius: 8, ring: .own) {
                        feedback.remove(picture)
                    } content: { _ in
                        Icon(.x, 8)
                            .foregroundStyle(.white)
                            .frame(width: 16, height: 16)
                            .background(Circle().fill(.black.opacity(0.65)))
                    }
                    .padding(3)
                }
            }
        }
    }

    // MARK: Its end

    private func wrong(_ why: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Icon(.circleAlert, 12).padding(.top, 1)
            Paragraph(why, 12, leading: 1.45)
        }
        .foregroundStyle(settingsRed)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 8)
        .padding(.horizontal, 11)
        .onCard(radius: 7, settingsRed.opacity(0.08), line: settingsRed.opacity(0.35))
    }

    private var foot: some View {
        let canSend = feedback.canSend
        let color = canSend ? look.theme.color.surface.card : look.ghost
        return HStack(spacing: 8) {
            Line("⌘↵ to send", 11, spacing: -0.01)
                .foregroundStyle(look.ghost)
                .frame(maxWidth: .infinity, alignment: .leading)
            Press("Cancel", radius: 7, ring: .own) {
                feedback.close()
            } content: { isHovered in
                Line("Cancel", 12.5, .medium, spacing: -0.01)
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .padding(.vertical, 7)
                    .padding(.horizontal, 14)
                    .overlay(box(7).strokeBorder(edge(isHovered), lineWidth: 1))
            }
            Press("Send Feedback", radius: 7, ring: .own) {
                feedback.send()
            } content: { _ in
                HStack(spacing: 6) {
                    if feedback.stands == .sending { GoingRound(icon: .loaderCircle, size: 12, takes: 1) }
                    Line("Send Feedback", 12.5, .semibold, spacing: -0.01)
                }
                .foregroundStyle(color)
                .padding(.vertical, 7)
                .padding(.horizontal, 15)
                .background(box(7).fill(canSend ? look.high : look.srf))
                .moves(Motion.Easing.ease.animation(0.12), with: canSend)
            }
            .disabled(!canSend)
        }
        .padding(.top, 14)
        .padding(.bottom, 18)
    }
}

private struct FeedbackThanks: View {
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 12) {
            Icon(.check, 20)
                .foregroundStyle(rgb(0x22c55e))
                .frame(width: 44, height: 44)
                .background(Circle().fill(rgb(0x22c55e, 0.12)))
            Line("Thanks for your feedback!", 15, .semibold, spacing: -0.02).foregroundStyle(look.high)
            Line("It helps us build something you'll love.", 12.5, leading: 1.55).foregroundStyle(look.dim)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .padding(.horizontal, 32)
    }
}
