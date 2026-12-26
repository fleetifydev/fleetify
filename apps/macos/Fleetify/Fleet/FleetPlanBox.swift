import FleetifyCore
import SwiftUI

/// What stands over Fleet's composer about the user's goals: the box of the last
/// one, or that the next message is one (`chat/chat-view.tsx`).
struct FleetPlanned: View {
    let planner: FleetPlannerModel
    /// Said while the next message is a goal.
    let plansNext: String?
    /// Where it ends when the composer stands at the end of the window.
    let end: CGFloat

    var body: some View {
        // One view for both, which stays as one takes the other's place.
        VStack(spacing: 0) {
            if !planner.isIdle {
                FleetPlanBox(planner: planner, highest: fleetPlanHighest(end: end))
                    .id(planner.look.nth)
            } else if let plansNext {
                PlansNext(text: plansNext)
            }
        }
        .background(WindowSight { planner.setSeen($0) })
        .onAppear { planner.came() }
        .onDisappear { planner.went() }
    }
}

private struct PlansNext: View {
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            Icon(.sparkles, 12, stroke: 2.2).foregroundStyle(PlanInk.blue)
            Paragraph(text, 11.5)
                .foregroundStyle(look.low)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 11)
        .onCard(radius: 8, look.srf, line: look.line)
        .accessibilityElement(children: .combine)
    }
}

private enum PlanInk {
    static let blue = rgb(0x60a5fa, 0.95)
    static let green = rgb(0x4ade80, 0.95)
    static let red = rgb(0xf87171, 0.95)
    static let why = rgb(0xf87171, 0.9)
}

/// The plan of who does what, for the user to agree to, and then how far the
/// agents are (`plan-preview-card.tsx` and `batch-progress-card.tsx`).
private struct FleetPlanBox: View {
    let planner: FleetPlannerModel
    /// How high its rows may be. They scroll beyond that.
    let highest: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 10)
            .padding(.horizontal, 12)
            .onCard(radius: 10, look.srf, line: look.line)
            .comesIn(Motion.Easing.arrive.animation(0.18), from: CGSize(width: 40, height: 0), scale: 0.985)
    }

    @ViewBuilder private var content: some View {
        switch planner.look.phase {
        case .idle: EmptyView()
        case .planning(let says):
            HStack(spacing: 8) {
                Loader(size: 13, stroke: 2, color: PlanInk.blue)
                Line(says, 12.5).foregroundStyle(look.med)
            }
        case .preview(let says, let tasks): preview(says, tasks)
        case .needsAgent(let says, let hint):
            VStack(alignment: .leading, spacing: 10) {
                if let says { Paragraph(says, 12.5).foregroundStyle(look.med) }
                Paragraph(hint, 11.5).foregroundStyle(look.low)
                HStack(spacing: 8) {
                    PlanButton("Pick a folder & run here", icon: .folderOpen, shape: .medium) { planner.runInFolder() }
                    PlanButton("Cancel", shape: .medium) { planner.close() }
                }
            }
        case .tracking(let agents):
            VStack(alignment: .leading, spacing: 10) {
                AtMost(height: highest) {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(agents.enumerated()), id: \.offset) { PlanAgentRow(agent: $1) }
                    }
                }
                PlanButton("Done", shape: .done) { planner.close() }
            }
            .padding(.top, 9)
        }
    }

    private func preview(_ says: String?, _ tasks: [FleetPlanTask]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let says { Paragraph(says, 11.5, leading: 1.4).foregroundStyle(look.med) }
            if !tasks.isEmpty {
                AtMost(height: highest) {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(tasks.enumerated()), id: \.offset) { nth, task in
                            PlanTaskRow(task: task) { planner.leaveOut(nth) }
                        }
                    }
                }
            }
            HStack(spacing: 6) {
                if !tasks.isEmpty {
                    PlanButton("Dispatch all (\(tasks.count))", icon: .arrowRight, shape: .small) { planner.agree() }
                }
                PlanButton("Cancel", shape: .small) { planner.close() }
            }
        }
        .padding(.top, 9)
    }
}

/// A task that an agent is to get. The user may leave it out.
private struct PlanTaskRow: View {
    let task: FleetPlanTask
    let leaveOut: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 7) {
            VStack(alignment: .leading, spacing: 0) {
                Paragraph(task.agent, 11, .semibold).foregroundStyle(look.high)
                Paragraph(task.task, 11.5, leading: 1.4).foregroundStyle(look.low)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Press("Remove dispatch", radius: 4) {
                // The second press of a double click would be on the next task.
                if !isPressedAgain { leaveOut() }
            } content: { _ in
                Icon(.x, 12).foregroundStyle(look.ghost).padding(2)
            }
        }
        .planRow(look)
    }
}

/// How far an agent is with its task.
private struct PlanAgentRow: View {
    let agent: FleetPlanAgent

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 7) {
            Circle().fill(color).frame(width: 7, height: 7).padding(.top, 5)
            VStack(alignment: .leading, spacing: 0) {
                title
                    .font(.geist(11, .semibold))
                    .foregroundStyle(look.high)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(minHeight: 11 * Typography.Body.leading)
                if let more = agent.more {
                    Paragraph(more, 11, leading: 1.4).foregroundStyle(agent.isWrong ? PlanInk.why : look.low)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .planRow(look)
        .accessibilityElement(children: .combine)
    }

    private var title: Text {
        let status = Text(verbatim: "· \(agent.status)").font(.geist(11, .medium)).foregroundStyle(color)
        return Text("\(Text(verbatim: agent.title)) \(status)")
    }

    private var color: Color {
        switch agent.standing {
        case .queued: look.ghost
        case .running: PlanInk.blue
        case .done: PlanInk.green
        case .failed: PlanInk.red
        }
    }
}

extension View {
    fileprivate func planRow(_ look: Look) -> some View {
        padding(.vertical, 6)
            .padding(.horizontal, 8)
            .onCard(radius: 6, look.srf, line: look.line)
    }
}

/// A button in the box. The one with an icon goes on with the goal.
private struct PlanButton: View {
    struct Shape {
        let size: CGFloat
        var weight = Font.Weight.regular
        let above: CGFloat
        let beside: CGFloat
        let radius: CGFloat
        var icon: CGFloat = 0
        var gap: CGFloat = 0

        static let small = Shape(size: 12, above: 5, beside: 11, radius: 6, icon: 11, gap: 5)
        static let medium = Shape(size: 12.5, above: 6, beside: 12, radius: 7, icon: 13, gap: 6)
        static let done = Shape(size: 12, weight: .semibold, above: 5, beside: 11, radius: 7)
    }

    let name: String
    let icon: Glyph?
    let shape: Shape
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(_ name: String, icon: Glyph? = nil, shape: Shape, action: @escaping @MainActor () -> Void) {
        (self.name, self.icon, self.shape, self.action) = (name, icon, shape, action)
    }

    var body: some View {
        Press(name, radius: shape.radius) { action() } content: { _ in
            HStack(spacing: shape.gap) {
                if let icon { Icon(icon, shape.icon) }
                Line(name, shape.size, icon == nil ? shape.weight : .semibold)
            }
            .foregroundStyle(icon == nil ? look.med : look.high)
            .padding(.vertical, shape.above)
            .padding(.horizontal, shape.beside)
            .onCard(
                radius: shape.radius, icon == nil ? .clear : look.srf2,
                line: icon == nil ? look.line : look.theme.color.border.strong
            )
        }
        .fixedSize()
    }
}
