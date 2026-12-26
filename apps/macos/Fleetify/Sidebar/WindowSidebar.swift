import FleetifyCore
import SwiftUI

/// The sidebar of what takes the whole window (`layout/page-sidebar.tsx`): the
/// way back, its name, its parts, and the account.
struct WindowSidebar<Rows: View>: View {
    let app: AppModel
    let title: String
    let back: @MainActor () -> Void
    @ViewBuilder let rows: Rows

    @Environment(\.look) private var look

    init(app: AppModel, title: String, back: @escaping @MainActor () -> Void, @ViewBuilder rows: () -> Rows) {
        self.app = app
        self.title = title
        self.back = back
        self.rows = rows()
    }

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 0) {
                    TopButton("Back", hint: "Back (Esc)", action: back) { Icon(.chevronLeft, 20, stroke: 1.75) }
                    Spacer(minLength: 0)
                }
                .padding(.leading, topRowLead)
                .frame(height: 44)
                .background(DragArea())
                Line(title, 15, .semibold, spacing: -0.01)
                    .foregroundStyle(look.high)
                    .padding(EdgeInsets(top: 6, leading: 16, bottom: 10, trailing: 16))
                ThinScroll {
                    VStack(alignment: .leading, spacing: 0) { rows }
                        .padding(.horizontal, 6)
                }
                AccountRow(model: app) {
                    PageRow("Get Help") { app.core.openLink(url: AccountMenu.docs) } icon: { _, _ in
                        Icon(.circleHelp, 16)
                    }
                    PageRow("Give Feedback") { app.notHereYet("Feedback") } icon: { _, _ in
                        Icon(.messageCircle, 16)
                    }
                }
            }
            .frame(width: app.sidebarWidth - 1)
            Rectangle().fill(look.sidebarLine).frame(width: 1)
        }
        .background(SidebarSurface())
    }
}
