import FleetifyCore
import SwiftUI

/// The skeleton's one view: the titles of the sessions, live.
struct SessionTitles: View {
    let core: Core

    @State private var list = SessionListModel()
    /// Why the backend didn't start, if it didn't.
    @State private var failure: String?
    @Environment(\.theme) private var theme

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let notice {
                    Text(notice)
                        .foregroundStyle(theme.color.text.dim)
                        .frame(height: lineHeight)
                }
                ForEach(rows, id: \.id) { row in
                    SessionTitle(row: row)
                        .frame(height: lineHeight)
                }
            }
            .padding(16)
        }
        .font(.system(size: Typography.Body.size))
        .foregroundStyle(theme.color.text.primary)
        .background(theme.color.surface.page)
        .task { await list.follow(core.sessions()) }
        .task {
            do {
                try await core.ready()
            } catch {
                failure = reason(of: error)
            }
        }
    }

    private var lineHeight: CGFloat { Typography.Body.size * Typography.Body.leading }

    private var rows: [SessionRow] {
        list.entries.compactMap { entry in
            if case .session(let row) = entry { row } else { nil }
        }
    }

    /// What to say in place of the list, or above it.
    private var notice: String? {
        if let failure {
            "The backend didn't start: \(failure)"
        } else if !list.loaded {
            "Starting…"
        } else if let trouble = list.trouble {
            "The list may be old: \(trouble)"
        } else if list.entries.isEmpty {
            "No sessions yet"
        } else {
            nil
        }
    }
}

/// One session: its title, what it is doing, and how long ago it was used.
private struct SessionTitle: View {
    let row: SessionRow

    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 12) {
            Text(row.title)
            Text(state.name).foregroundStyle(state.color)
            Text(row.ago).foregroundStyle(theme.color.text.dim)
        }
        .lineLimit(1)
    }

    private var state: (name: String, color: Color) {
        switch row.state {
        case .waiting: ("waiting", theme.color.status.waiting)
        case .running: ("running", theme.color.status.running)
        case .error: ("failed", theme.color.status.failed)
        case .starting: ("starting", theme.color.text.dim)
        case .idle: ("idle", theme.color.text.dim)
        }
    }
}

extension EnvironmentValues {
    /// The design's values for how the window looks, light or dark.
    var theme: Theme { colorScheme == .dark ? .dark : .light }
}
