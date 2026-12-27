import FleetifyCore
import SwiftUI

/// The question about the dashboard sync, for who went through the first set-up
/// before that asked it (`onboarding/dashboard-sync-notice.tsx`). It can only be
/// answered. Until then nothing is sent.
struct SyncNotice: View {
    let app: AppModel
    let question: SetUpSyncQuestion

    @State private var isAnswered = false
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55).contentShape(Rectangle())
            VStack(alignment: .leading, spacing: 0) {
                Line("Dashboard sync", 14, .semibold, spacing: -0.005, leading: 1.3)
                    .foregroundStyle(look.high)
                    .accessibilityAddTraits(.isHeader)
                SetUpText(lines: question.lines).padding(.top, 8)
                ConsentButtons(choices: question.choices, isAnswered: isAnswered) { isOn in
                    isAnswered = true
                    app.answerSync(isOn)
                }
            }
            .padding(18)
            .frame(maxWidth: 458, alignment: .leading)
            .onCard(radius: 12, look.theme.color.surface.sidebar, line: look.cardLine)
            .shadows(
                [
                    TokenShadow(.black.opacity(0.45), y: 20, blur: 50),
                    TokenShadow(.black.opacity(0.25), y: 4, blur: 12),
                ],
                radius: 12
            )
            .padding(.horizontal, 20)
            .accessibilityElement(children: .contain)
            .accessibilityAddTraits(.isModal)
        }
    }
}
