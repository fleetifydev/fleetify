import FleetifyCore
import SwiftUI

/// The page of the routines: tasks that agents do again and again, and what
/// became of them. Its question lies over it alone: the sidebar stays in use
/// beside it.
struct RoutinesPage: View {
    let app: AppModel
    let routines: RoutinesModel

    var body: some View {
        ZStack {
            PluginColumn(widest: 880, beside: 32, below: 56, comesFrom: 8, place: routines.visits) {
                switch routines.place {
                case .start: RoutinesStart(app: app, routines: routines)
                case .routine:
                    if let look = routines.routine {
                        RoutinePageView(app: app, routines: routines, look: look)
                    } else {
                        RoutineMissing(what: "Routine not found.")
                    }
                case .form(let form): RoutineFormView(app: app, routines: routines, form: form)
                case .run(let run):
                    RoutineRunView(app: app, routines: routines, run: run).id(ObjectIdentifier(run))
                }
            }
            // The keyboard stays in the question.
            .disabled(routines.question != nil)
            if let question = routines.question {
                DialogView(
                    dialog: question,
                    agreed: {
                        question.focus = .agree
                        routines.answer(agrees: true)
                    },
                    cancelled: { routines.answer(agrees: false) }
                )
                .id(ObjectIdentifier(question))
            }
        }
        .task { await routines.follow() }
    }
}

/// Where a routine or a run is gone.
struct RoutineMissing: View {
    let what: String

    @Environment(\.look) private var look

    var body: some View { Line(what, Typography.Body.size).foregroundStyle(look.dim).padding(32) }
}

/// The page's start: the routines, their runs, and what to start one from
/// (`ListView`).
private struct RoutinesStart: View {
    let app: AppModel
    @Bindable var routines: RoutinesModel

    @Environment(\.look) private var look

    var body: some View {
        head
        if routines.isSearching {
            RoutineSearch(says: "Search routines", query: $routines.query, startsFocused: true).padding(.bottom, 10)
        }
        RoutineTabs(routines: routines).padding(.bottom, 14)
        switch routines.tab {
        case .active: active
        case .runs: RoutineGroups(routines: routines)
        case .templates: RoutineTemplates(app: app, routines: routines)
        case .logs: RoutineLog(routines: routines)
        }
        foot
    }

    private var head: some View {
        HStack(spacing: 16) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Line("Routines", 22, .semibold, spacing: -0.01, leading: 1.1)
                    .foregroundStyle(look.high)
                    .accessibilityAddTraits(.isHeader)
                HStack(spacing: 8) {
                    Line("·", 11.5).foregroundStyle(look.ghost.opacity(0.5))
                    Line("\(routines.look.count) active", 11.5).monospacedDigit().foregroundStyle(look.dim)
                }
            }
            Spacer(minLength: 0)
            HStack(spacing: 6) {
                pill("Search", .search, isOn: routines.isSearching) { routines.turnSearch() }
                    .accessibilityAddTraits(routines.isSearching ? .isSelected : [])
                pill("Filter", .funnel) { app.notHereYet("The filter") }
                pill("New routine", .plus, stroke: 2.2, isOn: true) { routines.write(.empty) }
            }
            .fixedSize()
        }
        .padding(.bottom, 14)
    }

    private func pill(
        _ name: String, _ icon: Glyph, stroke: CGFloat = 2, isOn: Bool = false, action: @escaping @MainActor () -> Void
    ) -> some View {
        PluginButton(name: name, skin: .quiet(look.med, look, isOn: isOn), above: 5, beside: 10, action: action) {
            Icon(icon, 11, stroke: stroke)
            Line(name, 11.5, .medium)
        }
    }

    @ViewBuilder private var active: some View {
        if !routines.look.cards.isEmpty {
            VStack(spacing: 8) {
                ForEach(routines.look.cards, id: \.id) { RoutineCardView(app: app, routines: routines, card: $0) }
            }
        } else if routines.look.count == 0, !hasQuery {
            nothing
        } else {
            RoutineEmpty(title: "No routines match.", about: "Try a different search.")
        }
    }

    private var hasQuery: Bool { !routines.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// What shows while there are none.
    private var nothing: some View {
        VStack(spacing: 0) {
            RoutineClock(mark: 13, across: 32).padding(.bottom, 10)
            Line("No routines yet", 13, .medium).foregroundStyle(look.high).padding(.bottom, 2)
            Paragraph("Routines run on a schedule, or when you start them.", 11.5, leading: 1.45)
                .multilineTextAlignment(.center)
                .foregroundStyle(look.dim)
                .padding(.bottom, 14)
            HStack(spacing: 6) {
                RoutinePill(name: "New routine", kind: .filled) {
                    routines.write(.empty)
                } content: {
                    Icon(.plus, 11, stroke: 2.2)
                    Line("New routine", 11.5, .medium)
                }
                RoutinePill(name: "Browse templates", kind: .outlined) {
                    routines.browseTemplates()
                } content: {
                    Line("Browse templates", 11.5, .medium)
                }
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 45)
        .padding(.horizontal, 25)
        .background(box(9).fill(look.theme.color.surface.sidebar))
        .overlay {
            box(9).strokeBorder(look.cardLine, style: StrokeStyle(lineWidth: 1, dash: [3, 3])).allowsHitTesting(false)
        }
    }

    /// The way to the templates.
    private var foot: some View {
        let count = "\(routines.templates.count) templates"
        return HStack(spacing: 12) {
            Wrapped(gap: 3) {
                Line("Need a starting point? Browse", 11.5)
                RoutineLink(name: count) { routines.browseTemplates() } content: { Line(count, 11.5, .medium) }
                Line("— or create from scratch.", 11.5)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            RoutineLink(name: "Start from a template") {
                routines.browseTemplates()
            } content: {
                Line("Start from a template", 11.5, .medium)
                Icon(.arrowRight, 10)
            }
        }
        .foregroundStyle(look.dim)
        .padding(.top, 15)
        .overlay(alignment: .top) { look.cardLine.frame(height: 1) }
        .padding(.top, 26)
    }
}

/// What the page's start shows, to pick from.
private struct RoutineTabs: View {
    let routines: RoutinesModel

    var body: some View {
        RoutineChoices(
            all: RoutinesTab.allCases.map { tab in
                RoutineChoice(
                    name: tab.rawValue, isOn: routines.tab == tab,
                    count: tab == .templates ? routines.templates.count : nil
                ) { routines.show(tab) }
            },
            above: 5, beside: 11
        )
    }
}

/// A field to look for something with.
struct RoutineSearch: View {
    let says: String
    @Binding var query: String
    /// It has the keyboard as it opens.
    var startsFocused = false

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        let hint = Text(verbatim: "\(says)…").foregroundStyle(look.high.opacity(0.5))
        HStack(spacing: 7) {
            Icon(.search, 12)
            TextField("", text: $query, prompt: hint)
                .textFieldStyle(.plain)
                .font(.geist(12.5))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isFocused)
                .accessibilityLabel(says)
                .frame(height: 12.5 * Typography.Body.leading)
            if !query.isEmpty {
                Press("Clear the search", radius: 2, ring: .own) {
                    query = ""
                    isFocused = true
                } content: { _ in
                    Icon(.x, 12)
                }
            }
        }
        .foregroundStyle(look.ghost)
        .padding(.vertical, 5)
        .padding(.horizontal, 10)
        .onCard(radius: 8, look.srf, line: look.line)
        .contentShape(Rectangle())
        .onTapGesture { isFocused = true }
        .onAppear { if startsFocused { isFocused = true } }
    }
}
