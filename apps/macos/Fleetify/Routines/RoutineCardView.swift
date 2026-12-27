import FleetifyCore
import SwiftUI

/// A routine in the list (`RoutineTableRow`).
struct RoutineCardView: View {
    let app: AppModel
    let routines: RoutinesModel
    let card: RoutineCard

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 12) {
                identity.allowsHitTesting(false)
                buttons
                    .opacity(isHovered ? 1 : 0.7)
                    .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
            }
            .padding(EdgeInsets(top: 12, leading: 14, bottom: 10, trailing: 14))
            figures.allowsHitTesting(false)
        }
        .padding(1)
        .background {
            RoutineSurface(name: card.name, radius: 10, edge: look.line, isHovered: isHovered) {
                routines.open(card.id)
            }
        }
        .hovers($isHovered)
        .opacity(card.isOn ? 1 : 0.55)
    }

    private var identity: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line(card.name, 13, .semibold, spacing: -0.005, leading: 1.3).foregroundStyle(look.high)
            HStack(spacing: 8) {
                RoutineRunsOn(agent: card.agent, model: card.model)
                Line(card.place, 10.5, isCode: true).foregroundStyle(look.ghost)
            }
            .padding(.top, 4)
            if let about = card.about {
                Line(about, 11.5, leading: 1.4).foregroundStyle(look.dim).padding(.top, 7)
            }
            RoutineChips(all: card.chips).padding(.top, 8)
        }
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
    }

    private var buttons: some View {
        HStack(spacing: 3) {
            RoutineMark(title: card.isOn ? "Pause schedule" : "Resume schedule") {
                routines.core.turn(id: card.id, on: !card.isOn)
            } mark: {
                if card.isOn { RoutineStopMark(size: 10) } else { Icon(.play, 12) }
            }
            if let run = card.liveRun {
                RoutineMark(title: "Stop current run", color: settingsRed) {
                    routines.core.stopRun(id: run)
                } mark: {
                    RoutineStopMark(size: 10)
                }
            }
            RoutineMore(app: app, routines: routines, id: card.id)
        }
        .fixedSize()
    }

    private var figures: some View {
        RoutineColumns(all: [(170, 1.5), (150, 1.4), (80, 1), (110, 1)]) {
            RoutineStat("Schedule") { RoutineSchedule(schedule: card.schedule, isEvent: card.isEvent) }
            RoutineStat("Last 14 runs") {
                HStack(spacing: 8) {
                    RoutineBars(latest: card.latest)
                    Line(card.latestCount, 10.5, isCode: true).foregroundStyle(look.ghost)
                }
            }
            RoutineStat("Success") {
                RoutineFigure(
                    number: card.success.map { "\($0)%" } ?? "—", size: 12.5,
                    color: routineSuccess(card.success, look), more: card.successOf
                )
            }
            RoutineStat("Next run") { RoutineNext(next: card.next, size: 11.5) }
        }
        .padding(EdgeInsets(top: 2, leading: 14, bottom: 12, trailing: 14))
    }
}

/// A bar for each of the latest runs, the newest at the end.
private struct RoutineBars: View {
    let latest: [Bool]

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .bottom, spacing: 2) {
            ForEach(0..<14, id: \.self) { nth in
                let isThere = latest.indices.contains(nth)
                let color = isThere ? (latest[nth] ? rgb(0x22c55e) : settingsRed) : look.line.opacity(0.6)
                box(1).fill(color).frame(width: 4, height: isThere ? 14 : 6)
            }
        }
        .frame(height: 14)
        .accessibilityHidden(true)
    }
}

// MARK: Its menu

private struct RoutineMore: View {
    let app: AppModel
    let routines: RoutinesModel
    let id: String

    /// Where it is in the window.
    @State private var place = CGRect.zero

    var body: some View {
        RoutineMark(title: "More") {
            if case .routine(id, _) = app.menu { return app.closeMenu() }
            routines.menuOpened()
            app.open(.routine(id, by: place))
        } mark: {
            Icon(.ellipsis, 12)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

/// What can be done with a routine (`RowMenu`).
struct RoutineMenu: View {
    static let width: CGFloat = 180
    private static let row: CGFloat = 12 * 1.5 + 10
    static let height = 2 * row + 10

    let app: AppModel
    let routines: RoutinesModel
    let id: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            ForEach(RoutineAct.allCases, id: \.self) { row($0) }
        }
        .padding(4)
        .frame(width: Self.width - 2)
        .onCard(radius: 10, look.theme.color.surface.popover, line: look.theme.color.border.strong)
        .shadows(
            [
                TokenShadow(.black.opacity(0.18), y: 8, blur: 24),
                TokenShadow(.black.opacity(0.1), y: 2, blur: 8),
                TokenShadow(.black.opacity(0.06), y: 0, blur: 0, spread: 0.5),
            ],
            radius: 10
        )
    }

    private func row(_ act: RoutineAct) -> some View {
        Press(act.rawValue, radius: 6) {
            app.act(act, onRoutine: id)
        } content: { isHovered in
            let isLit = isHovered || routines.lit == act
            let isDelete = act == .delete
            HStack(spacing: 8) {
                Icon(isDelete ? .trash : .pencil, 11).foregroundStyle(isDelete ? settingsRed : look.ghost)
                Line(act.rawValue, 12).foregroundStyle(isDelete ? settingsRed : isLit ? look.high : look.med)
            }
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: Self.row)
            .background(box(6).fill((isDelete ? settingsRed.opacity(0.09) : look.srf).opacity(isLit ? 1 : 0)))
            .moves(Motion.Easing.ease.animation(0.08), with: isLit)
        }
    }
}
