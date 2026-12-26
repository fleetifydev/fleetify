import FleetifyCore
import SwiftUI

/// Every run, the newest first (`LogsPanel`).
struct RoutineLog: View {
    let routines: RoutinesModel

    var body: some View {
        if routines.look.log.isEmpty {
            RoutineEmpty(
                title: "No logs yet.",
                about: """
                    Each routine execution shows up here with its status, assistant summary, and a link into the run \
                    that produced it.
                    """
            )
        } else {
            LazyVStack(spacing: 6) {
                ForEach(routines.look.log, id: \.id) { RoutineLogged(routines: routines, run: $0) }
            }
        }
    }
}

/// The latest runs of each routine (`AllRunsPanel`).
struct RoutineGroups: View {
    let routines: RoutinesModel

    @Environment(\.look) private var look

    var body: some View {
        if routines.look.log.isEmpty {
            RoutineEmpty(
                title: "No runs yet.", about: "Create or trigger a routine — its runs will accumulate here."
            )
        } else {
            LazyVStack(spacing: 22) {
                ForEach(routines.look.groups, id: \.id) { group in
                    VStack(alignment: .leading, spacing: 0) {
                        head(group)
                        VStack(spacing: 6) {
                            ForEach(group.runs, id: \.id) { RoutineLogged(routines: routines, run: $0) }
                        }
                    }
                }
            }
        }
    }

    private func head(_ group: RoutineGroup) -> some View {
        HStack(spacing: 10) {
            if let agent = group.agent { Logo(tool: agent, size: 13).foregroundStyle(look.high) }
            Line(group.name, 13, .semibold).foregroundStyle(look.high).accessibilityAddTraits(.isHeader)
            Line("\(group.runs.count) recent", 10.5, isCode: true).foregroundStyle(look.ghost).fixedSize()
            Spacer(minLength: 0)
            count(group.running, "running", .blue)
            count(group.ok, "ok", .neutral)
            count(group.failed, "failed", .orange)
        }
        .padding(.bottom, 14)
    }

    @ViewBuilder
    private func count(_ count: UInt32, _ name: String, _ tint: RoutineTint) -> some View {
        if count > 0 { RoutineSign(says: "\(count) \(name)", tint: tint) { EmptyView() }.fixedSize() }
    }
}

/// A run in the log (`RunRow`).
private struct RoutineLogged: View {
    let routines: RoutinesModel
    let run: RoutineRunRow

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 9) {
                Group {
                    if let agent = run.agent { Logo(tool: agent, size: 12).foregroundStyle(look.high) }
                    Line(run.name, 12, .semibold)
                        .foregroundStyle(look.high)
                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                    RoutineStands(run: run)
                    Line((run.took.map { "\($0) · " } ?? "") + run.when, 10.5, isCode: true)
                        .foregroundStyle(look.ghost)
                        .fixedSize()
                }
                .allowsHitTesting(false)
                RoutineRunButtons(routines: routines, run: run, isHovered: isHovered).padding(.leading, 4)
            }
            RoutineOutcome(run: run, above: 7, between: 5, lines: 3)
                .padding(.leading, run.agent == nil ? 0 : 21)
                .allowsHitTesting(false)
        }
        .padding(.vertical, 11)
        .padding(.horizontal, 13)
        .background {
            RoutineSurface(name: run.name, radius: 8, isHovered: isHovered, fades: 0.08) { routines.open(run: run.id) }
        }
        .hovers($isHovered)
    }
}

/// A run on its routine's page (`RecentRun`).
struct RoutineRecent: View {
    let routines: RoutinesModel
    let run: RoutineRunRow

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Group {
                    mark.foregroundStyle(look.ghost).frame(width: 14, height: 14)
                    Line(run.says, 12, .medium, spacing: -0.005)
                        .foregroundStyle(look.high)
                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                    HStack(spacing: 6) {
                        if let took = run.took {
                            Line(took, 10.5, isCode: true)
                            Line("·", 10.5, isCode: true).opacity(0.5)
                        }
                        Line(run.when, 10.5, isCode: true)
                    }
                    .foregroundStyle(look.ghost)
                    .fixedSize()
                }
                .allowsHitTesting(false)
                RoutineRunButtons(routines: routines, run: run, isHovered: isHovered).padding(.leading, 2)
            }
            RoutineOutcome(run: run, above: 8, between: 6, lines: 2).allowsHitTesting(false)
        }
        .padding(11)
        .background {
            RoutineSurface(
                name: run.says, radius: 8, fills: false, edge: look.theme.color.border.strong, isHovered: isHovered
            ) { routines.open(run: run.id) }
        }
        .hovers($isHovered)
    }

    @ViewBuilder private var mark: some View {
        switch run.standing {
        case .running, .needsUser: Loader(size: 11, stroke: 2, color: look.ghost)
        case .ok: Icon(.circleCheck, 11)
        case .error: Icon(.circleAlert, 11)
        }
    }
}

/// What can be done with a run, which shows under the pointer.
private struct RoutineRunButtons: View {
    let routines: RoutinesModel
    let run: RoutineRunRow
    let isHovered: Bool

    var body: some View {
        HStack(spacing: 2) {
            if run.standing == .running || run.standing == .needsUser {
                RoutineMark(title: "Stop run", color: settingsRed) {
                    routines.core.stopRun(id: run.id)
                } mark: {
                    RoutineStopMark(size: 10)
                }
            }
            RoutineMark(title: "Delete run") {
                routines.core.deleteRun(id: run.id)
            } mark: {
                Icon(.trash, 10)
            }
        }
        .fixedSize()
        .opacity(isHovered ? 1 : 0)
        .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
    }
}

/// What a run's agent said last, and how many tools it used for that.
private struct RoutineOutcome: View {
    let run: RoutineRunRow
    let above: CGFloat
    let between: CGFloat
    let lines: Int

    @Environment(\.look) private var look

    var body: some View {
        if let told = run.told {
            Paragraph(told, 11.5, leading: 1.5).lineLimit(lines).foregroundStyle(look.low).padding(.top, above)
        }
        if let did = run.did { Line(did, 10.5).foregroundStyle(look.ghost).padding(.top, between) }
    }
}
