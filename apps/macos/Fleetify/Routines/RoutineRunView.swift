import FleetifyCore
import SwiftUI

/// What became of one run (`RunDetailView`).
struct RoutineRunView: View {
    let app: AppModel
    let routines: RoutinesModel
    let run: RoutineRunModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            let routine = run.look.routine
            RoutineBack(name: "Back to \(routine?.name ?? "Routines")") {
                if let routine { routines.open(routine.id) } else { routines.goToStart() }
            }
            if let shown = run.look.shown {
                hero(shown).padding(.bottom, 14)
                panel {
                    RoutinePanelHead("Instructions sent")
                    RoutineTold(text: shown.instructions, none: "No instructions provided.")
                }
                .padding(.bottom, 14)
                panel {
                    RoutinePanelHead("Activity") {
                        RoutineAside("\(shown.count) \(shown.count == 1 ? "message" : "messages")")
                    }
                    activity(shown)
                }
            } else {
                RoutineMissing(what: "Run not found.")
            }
        }
        .task { await run.follow() }
    }

    private func panel(@ViewBuilder _ content: () -> some View) -> some View {
        RoutinePanel(above: 12, beside: 16, content: content).fixedSize(horizontal: false, vertical: true)
    }

    private func hero(_ shown: RoutineRunShown) -> some View {
        RoutinePanel(above: 14, beside: 16) {
            HStack(spacing: 10) {
                RoutineStands(run: shown.run)
                RoutineRunsOn(agent: shown.agent, model: shown.model)
                Line(shown.run.when + (shown.run.took.map { " · \($0)" } ?? ""), 11, isCode: true)
                    .foregroundStyle(look.dim)
                    .fixedSize()
                Spacer(minLength: 0)
                if let session = shown.session {
                    RoutinePill(name: "Open in chat", kind: .outlined, gap: 9) {
                        app.open(session)
                    } content: {
                        Line("Open in chat", 11.5, .medium)
                        Icon(.arrowRight, 10)
                    }
                }
                if shown.isLive {
                    RoutinePill(name: "Stop", kind: .red, gap: 10) {
                        run.stop()
                    } content: {
                        RoutineStopMark(size: 9)
                        Line("Stop", 11.5, .medium)
                    }
                }
            }
            .padding(.bottom, 6)
            if let error = shown.error {
                Paragraph(error, 11.5, leading: 1.4)
                    .foregroundStyle(routineUneasy)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 6)
                    .padding(.horizontal, 9)
                    .onCard(radius: 7, settingsRed.opacity(0.08), line: settingsRed.opacity(0.25))
                    .padding(.top, 8)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private func activity(_ shown: RoutineRunShown) -> some View {
        if shown.count > 0 {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(Array(shown.messages.enumerated()), id: \.element.id) { at, message in
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(message.parts.enumerated()), id: \.offset) { nth, part in
                            switch part {
                            case .text(let text): Whole(flows: [markdown(text, look)]).place(nth)
                            case .tools(let summary, let lines):
                                RoutineTools(run: run, id: "\(message.id) \(nth)", summary: summary, lines: lines)
                            }
                        }
                    }
                    .place(at)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .selectsTexts()
        } else if let trouble = shown.trouble {
            Paragraph(trouble, 11.5)
                .foregroundStyle(routineUneasy)
                .padding(.vertical, 12)
                .padding(.horizontal, 8)
        } else {
            Line(shown.says, 11.5)
                .foregroundStyle(look.dim)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 18)
        }
    }
}

/// What the agent did one after the other, in short. Its lines unfold below.
private struct RoutineTools: View {
    let run: RoutineRunModel
    let id: String
    let summary: String
    let lines: [String]

    @Environment(\.look) private var look

    var body: some View {
        let isOpen = run.isOpen(id)
        VStack(alignment: .leading, spacing: 0) {
            Press(summary, radius: 2, ring: .own) {
                run.turn(id)
            } content: { _ in
                HStack(spacing: 6) {
                    Line(summary, 12.5, spacing: -0.005).foregroundStyle(look.low)
                    Turning(isOpen: isOpen, 11, Motion.Easing.glide.animation(0.2)).foregroundStyle(look.ghost)
                }
            }
            .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
            .padding(.top, 1)
            Unfold(
                isOpen: isOpen, height: Motion.Easing.glide.animation(0.22), fade: Motion.Easing.ease.animation(0.2)
            ) {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in Line(line, 12.5, spacing: -0.005) }
                }
                .foregroundStyle(look.low)
                .padding(.top, 6)
                .padding(.leading, 14)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
