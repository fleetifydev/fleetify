import FleetifyCore
import SwiftUI

// The views that can be opened beside a chat (`workspace/panel-views.tsx`).

/// What can be opened while nothing is.
struct LaunchList: View {
    let app: AppModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("Open in the panel", 12, .medium)
                .foregroundStyle(look.dim)
                .padding(.horizontal, 10)
                .padding(.bottom, 8)
            ForEach(app.workspaceViews, id: \.view) { entry in
                if entry.startsGroup {
                    look.line.frame(height: 1).padding(.horizontal, 10).padding(.vertical, 5)
                }
                row(entry)
            }
        }
        .frame(maxWidth: 288)
        .comesIn(Motion.Easing.snap.animation(0.32), from: CGSize(width: 0, height: 8))
        .padding(.horizontal, 24)
        .padding(.top, window * 0.18)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private func row(_ entry: WorkspaceEntry) -> some View {
        Press(entry.name, radius: 8) {
            app.workspace.open(entry.view)
        } content: { isHovered in
            HStack(spacing: 11) {
                Icon(entry.view.icon, 16, stroke: 1.75).foregroundStyle(isHovered ? look.high : look.dim)
                EntryName(entry: entry).foregroundStyle(look.ink(0.9))
                Spacer(minLength: 0)
                if let keys = entry.view.keys {
                    Line(keys, 12, spacing: 0.04).foregroundStyle(isHovered ? look.dim : look.ghost)
                }
            }
            .padding(.horizontal, 10)
            .frame(height: 32)
            .background(box(8).fill(look.ink(isHovered ? 0.07 : 0)))
        }
    }
}

/// A view's name, and what is said beside it.
private struct EntryName: View {
    let entry: WorkspaceEntry

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Line(entry.name, 13.5).fixedSize()
            if let note = entry.note { Line(note, 13.5 * 0.87).foregroundStyle(look.dim) }
        }
    }
}

/// The same under a button, where one that is open has a tick.
struct ViewsMenu: View {
    static let width: CGFloat = 260

    let app: AppModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            // Only the menu of a header, while nothing shows yet, has the agents'.
            let hasAgent = app.workspace.now.inside != nil && !app.workspace.now.isOpen
            ForEach(app.workspaceViews(hasAgent: hasAgent), id: \.view) { row($0) }
        }
    }

    private func row(_ entry: WorkspaceEntry) -> some View {
        let now = app.workspace.now
        return Press(entry.name, radius: 7) {
            app.closeMenu()
            app.workspace.turn(entry.view)
        } content: { isHovered in
            HStack(spacing: 8) {
                Icon(entry.view.icon, 15, stroke: 1.75).foregroundStyle(look.dim)
                EntryName(entry: entry).foregroundStyle(look.ink(0.92))
                Spacer(minLength: 0)
                if now.isOpen, now.views.contains(entry.view) {
                    Icon(.check, 14).foregroundStyle(look.high)
                }
                if let keys = entry.view.keys { Line(keys, 12).foregroundStyle(look.ghost) }
            }
            .padding(.horizontal, 10)
            .frame(height: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.085 : 0)))
        }
    }
}
