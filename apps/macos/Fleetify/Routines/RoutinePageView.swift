import FleetifyCore
import SwiftUI

/// A routine's own page (`RoutineDetail`).
struct RoutinePageView: View {
    let app: AppModel
    let routines: RoutinesModel
    let look: RoutineLook

    /// How far apart the parts are.
    private static let gap: CGFloat = 14

    @Environment(\.look) private var colors

    private var card: RoutineCard { look.card }

    var body: some View {
        RoutineBack(name: "Back to Routines") { routines.goToStart() }
        RoutinePanel(above: 16, beside: 18) {
            HStack(alignment: .top, spacing: Self.gap) {
                identity
                actions
            }
            .padding(.bottom, 14)
            figures
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.bottom, Self.gap)
        HStack(alignment: .top, spacing: Self.gap) {
            instructions
            RoutinePlaceView(app: app, place: look.place).frame(width: 300)
        }
        // Both are as high as the higher one.
        .fixedSize(horizontal: false, vertical: true)
        .padding(.bottom, Self.gap)
        if !look.upcoming.isEmpty { upcoming.padding(.bottom, Self.gap) }
        recent
    }

    private var identity: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line(card.name, 18, .semibold, spacing: -0.01, leading: 1.2)
                .foregroundStyle(colors.high)
                .accessibilityAddTraits(.isHeader)
            Paragraph(look.description, 12, leading: 1.45).foregroundStyle(colors.dim).padding(.top, 4)
            HStack(spacing: 8) {
                RoutineRunsOn(agent: card.agent, model: card.model)
                Line(look.folder, 10.5, isCode: true).foregroundStyle(colors.ghost)
            }
            .padding(.top, 10)
            RoutineChips(all: card.chips).padding(.top, 10)
        }
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
    }

    private var actions: some View {
        HStack(spacing: 6) {
            RoutinePill(name: "Run now", kind: .filled) {
                routines.core.run(id: card.id)
            } content: {
                Icon(.play, 11)
                Line("Run now", 11.5, .medium)
            }
            let turn = card.isOn ? "Pause" : "Resume"
            RoutinePill(name: turn, kind: .outlined, hint: "\(turn) schedule") {
                routines.core.turn(id: card.id, on: !card.isOn)
            } content: {
                if card.isOn { RoutineStopMark(size: 9) } else { Icon(.play, 11) }
                Line(turn, 11.5, .medium)
            }
            RoutinePill(name: "Edit", kind: .outlined) {
                routines.write(.saved(id: card.id))
            } content: {
                Icon(.pencil, 11)
                Line("Edit", 11.5, .medium)
            }
            RoutinePill(name: "Delete", kind: .lit) {
                routines.ask(toDelete: card.id, card.name)
            } content: {
                Icon(.trash, 11)
                Line("Delete", 11.5, .medium)
            }
        }
        .fixedSize()
    }

    private var figures: some View {
        RoutineGrid(least: 130, gap: Self.gap, most: 6) {
            RoutineStat("Schedule") { RoutineSchedule(schedule: card.schedule, isEvent: card.isEvent) }
            figure("Total runs", String(look.total), look.since)
            RoutineStat("Success") {
                RoutineFigure(
                    number: card.success.map { "\($0)%" } ?? "—", size: 13,
                    color: routineSuccess(card.success, colors),
                    more: card.success == nil ? "awaiting first run" : "last 14"
                )
            }
            figure("Avg duration", look.average, look.average == nil ? "no data" : "")
            figure("Last run", look.last, look.lastWas)
            RoutineStat("Next run") { RoutineNext(next: card.next, size: 12.5) }
        }
    }

    private func figure(_ name: String, _ number: String?, _ more: String) -> some View {
        RoutineStat(name) {
            RoutineFigure(
                number: number ?? "—", size: 13, color: number == nil ? colors.dim : colors.high, more: more
            )
        }
    }

    private var instructions: some View {
        RoutinePanel(above: 14, beside: 16) {
            RoutinePanelHead("Instructions") {
                HStack(spacing: 12) {
                    RoutineAside("\(look.letters) chars")
                    RoutineAside("\(look.words) words")
                }
            }
            RoutineTold(text: look.instructions, none: "No instructions provided. Edit this routine to add them.")
                .frame(maxWidth: .infinity, minHeight: 120, alignment: .topLeading)
        }
    }

    private var upcoming: some View {
        RoutinePanel(above: 14, beside: 16) {
            RoutinePanelHead("Upcoming runs") { RoutineAside("next \(look.upcoming.count)") }
            VStack(spacing: 6) {
                ForEach(Array(look.upcoming.enumerated()), id: \.offset) { _, run in
                    HStack(spacing: 8) {
                        Icon(.clock, 11).foregroundStyle(colors.ghost)
                        Line(run.at, 11.5, .medium).foregroundStyle(colors.high)
                        Spacer(minLength: 0)
                        Line(run.left, 11.5, isCode: true).foregroundStyle(colors.ghost)
                    }
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var recent: some View {
        RoutinePanel(above: 14, beside: 16) {
            RoutinePanelHead("Recent runs") { RoutineAside("\(look.total) \(look.total == 1 ? "run" : "runs")") }
            if look.runs.isEmpty {
                noRuns
            } else {
                VStack(spacing: 6) {
                    ForEach(look.runs, id: \.id) { RoutineRecent(routines: routines, run: $0) }
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var noRuns: some View {
        VStack(spacing: 0) {
            RoutineClock(mark: 12, across: 30).padding(.bottom, 9)
            Line("No runs yet", 12).foregroundStyle(colors.low).padding(.bottom, 2)
            Paragraph(
                """
                Each execution will appear here with its status, duration, and a link into the session that ran it.
                """, 10.5
            )
            .multilineTextAlignment(.center)
            .foregroundStyle(colors.ghost)
            .frame(maxWidth: 360)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 26)
        .padding(.horizontal, 16)
    }
}

/// Where a routine works.
private struct RoutinePlaceView: View {
    let app: AppModel
    let place: RoutinePlace

    @Environment(\.look) private var look

    var body: some View {
        RoutinePanel(above: 14, beside: 16) {
            RoutinePanelHead(place.resumes ? "Resumes session" : "Spawns session") {
                if let session = place.session { RoutineChipView(chip: session.stands).fixedSize() }
            }
            if place.resumes, place.session == nil {
                Line("Session no longer exists.", 11.5).foregroundStyle(settingsRed)
            } else {
                VStack(spacing: 8) {
                    if let session = place.session { leads(to: session) }
                    ForEach(place.facts, id: \.name) { fact($0) }
                }
            }
        }
    }

    private func leads(to session: RoutineSession) -> some View {
        Press(session.title, radius: 7, ring: .own) {
            app.open(session.id)
        } content: { isHovered in
            HStack(spacing: 8) {
                Logo(tool: session.agent, size: 12)
                Line(session.title, 12, .medium).frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                Icon(.arrowRight, 11).foregroundStyle(look.dim)
            }
            .foregroundStyle(look.high)
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .background(box(7).fill(isHovered ? look.srf2 : look.srf))
            .overlay(box(7).strokeBorder(look.cardLine, lineWidth: 1))
            .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
        }
    }

    private func fact(_ fact: RoutineFact) -> some View {
        HStack(spacing: 8) {
            Line(fact.name, 11).foregroundStyle(look.dim).fixedSize()
            Spacer(minLength: 0)
            HStack(spacing: 5) {
                if let agent = fact.agent { Logo(tool: agent, size: 11) }
                Line(fact.value, 11.5, .medium, isCode: fact.isCode)
            }
            .foregroundStyle(look.high)
        }
        .frame(height: 17.25)
    }
}
