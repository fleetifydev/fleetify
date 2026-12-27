import FleetifyCore
import SwiftUI

/// What goes on beside a chat (`workspace/panes/tasks-pane.tsx`).
struct TasksPane: View {
    let app: AppModel
    let chat: ChatModel
    @Bindable var tasks: TasksModel

    @Environment(\.look) private var look

    var body: some View {
        let now = tasks.now
        Group {
            if now.running.isEmpty, now.finished.isEmpty {
                EmptyPane(
                    icon: .listChecks, title: "No background tasks",
                    text: """
                        Sub-agents, commands the agent leaves running and your dev servers show up here while they work.
                        """
                )
            } else {
                GeometryReader { page in
                    ScrollView {
                        list
                            .frame(minHeight: page.size.height, alignment: .top)
                            .background(SelectionArea(texts: tasks.texts, scroll: tasks.scroll))
                            .coordinateSpace(.named(PageScroll.space))
                    }
                    .scrollIndicators(.never)
                }
                .overlay(alignment: .topTrailing) { PageThumb(place: tasks.scroll.place) }
            }
        }
        .environment(\.pageTexts, tasks.texts)
        .task(id: ObjectIdentifier(tasks)) { await tasks.follow() }
    }

    private var list: some View {
        let now = tasks.now
        return VStack(alignment: .leading, spacing: 6) {
            if !now.running.isEmpty {
                caption("Running", now.running.count)
                    .foregroundStyle(look.dim)
                    .padding(EdgeInsets(top: 12, leading: 4, bottom: 4, trailing: 4))
                ForEach(now.running, id: \.key) { card($0) }
            }
            if !now.finished.isEmpty {
                finished(now.finished)
            }
        }
        .padding(EdgeInsets(top: 4, leading: 12, bottom: 16, trailing: 12))
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func finished(_ all: [SideTask]) -> some View {
        Press("Finished", radius: 5) {
            tasks.showsFinished.toggle()
        } content: { isHovered in
            HStack(spacing: 6) {
                Turning(isOpen: tasks.showsFinished, 13, Motion.Easing.ease.animation(0.16))
                caption("Finished", all.count)
            }
            .foregroundStyle(isHovered ? look.med : look.dim)
            .padding(EdgeInsets(top: 12, leading: 4, bottom: 4, trailing: 4))
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityValue(tasks.showsFinished ? "Expanded" : "Collapsed")
        .padding(.leading, -2)
        if tasks.showsFinished {
            ForEach(all.prefix(tasks.most), id: \.key) { card($0) }
            let more = min(all.count - tasks.most, Int(tasksShown()))
            if more > 0 {
                Press("Show \(more) more", radius: 8) {
                    tasks.showMore()
                } content: { isHovered in
                    Line("Show \(more) more", 12, .medium)
                        .foregroundStyle(isHovered ? look.high : look.dim)
                        .padding(.horizontal, 12)
                        .frame(height: 26)
                        .background(box(8).fill(look.ink(isHovered ? 0.06 : 0)))
                }
                .fixedSize()
                .frame(maxWidth: .infinity)
                .padding(.top, 4)
            }
        }
    }

    private func caption(_ says: String, _ count: Int) -> some View {
        HStack(spacing: 6) {
            Line(says, 12.5, .medium, spacing: -0.003)
            Line("\(count)", 12.5, .medium).monospacedDigit().foregroundStyle(look.ghost)
        }
        .fixedSize()
    }

    private func card(_ task: SideTask) -> some View {
        TaskCardView(app: app, chat: chat, tasks: tasks, task: task, card: tasks.cards[task.key])
            .environment(\.textPath, TextPath(part: task.key))
    }
}

private struct TaskCardView: View {
    let app: AppModel
    let chat: ChatModel
    let tasks: TasksModel
    let task: SideTask
    /// Once it was opened.
    let card: OpenedTask?

    @State private var isHovered = false
    @Environment(\.look) private var look

    private var isOpen: Bool { card?.isOpen == true }

    var body: some View {
        VStack(spacing: 0) {
            // The button that stops it isn't in the one that opens it.
            ZStack(alignment: .trailing) {
                Press(task.title, radius: 11) {
                    tasks.turn(task)
                } content: { _ in
                    head
                }
                .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
                if taskCanStop(task: task) { stop.padding(.trailing, 8) }
            }
            Unfold(isOpen: isOpen, height: Motion.Easing.snap.animation(0.3), fade: Motion.Easing.ease.animation(0.22)) {
                if let card {
                    detail(card)
                        .padding(EdgeInsets(top: 0, leading: 29, bottom: 12, trailing: 14))
                }
            }
        }
        .background(box(11).fill(look.ink(isOpen ? 0.055 : isHovered ? 0.06 : 0.04)))
        .hovers($isHovered)
        .moves(Motion.Easing.ease.animation(0.14), with: isHovered)
    }

    // MARK: The head

    private var head: some View {
        HStack(spacing: 8) {
            Turning(isOpen: isOpen, 13, Motion.Easing.ease.animation(0.16))
                .foregroundStyle(isOpen || isHovered ? look.dim : look.ghost)
                .opacity(isOpen || isHovered ? 1 : 0.55)
            VStack(alignment: .leading, spacing: 2) {
                Line(task.title, 13.5, spacing: -0.008, leading: 18 / 13.5)
                    .foregroundStyle(look.ink(0.92))
                    .help(task.title)
                HStack(spacing: 5) {
                    if let word = taskWord(task: task) {
                        Line(word, 12.5, leading: 16 / 12.5)
                            .foregroundStyle(task.state == .failed ? red : look.dim)
                            .fixedSize()
                        Line("·", 12.5, leading: 16 / 12.5).foregroundStyle(look.ghost)
                    }
                    if let does = task.does {
                        Line(does, 11.5, isCode: true, leading: 16 / 11.5)
                    } else {
                        Line(task.about, 12.5, leading: 16 / 12.5)
                    }
                }
                .foregroundStyle(look.dim)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            time
            if taskCanStop(task: task) { Color.clear.frame(width: 22, height: 1) }
        }
        .padding(EdgeInsets(top: 9, leading: 8, bottom: 9, trailing: 12))
        .frame(minHeight: 52)
        .contentShape(Rectangle())
    }

    private var red: Color { rgb(look.isDark ? 0xe5735f : 0xc4432b) }

    @ViewBuilder private var time: some View {
        if task.state == .running {
            TimelineView(.periodic(from: .now, by: 1)) { time in ran(at: time.date) }
        } else {
            ran(at: .now)
        }
    }

    @ViewBuilder
    private func ran(at date: Date) -> some View {
        if let time = taskTime(task: task, now: Int64(date.timeIntervalSince1970 * 1000)) {
            Line(time, 12.5, spacing: -0.005).monospacedDigit().foregroundStyle(look.dim).fixedSize()
        }
    }

    private var stop: some View {
        Press("Stop", radius: 7, hint: "Stop — ends the agent's turn") {
            tasks.stop()
        } content: { isHovered in
            box(2.5).fill(isHovered ? look.high : look.ink(0.88))
                .frame(width: 10, height: 10)
                .frame(width: 24, height: 24)
                .background(box(7).fill(look.ink(isHovered ? 0.09 : 0)))
        }
    }

    // MARK: What it opens to

    @ViewBuilder
    private func detail(_ card: OpenedTask) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            switch task.kind {
            case .command: command(card)
            case .agent:
                if let said = task.said {
                    AtMost(height: 300) {
                        RichText(
                            content: RichContent(said, 12.5, TextLook(color: look.med), leading: 1.55), isOnSurface: false
                        )
                    }
                } else {
                    quiet(task.state == .running ? "Working…" : "No result")
                }
                if let agent = task.agent {
                    link("View transcript") { app.workspace.openRun(of: agent, in: tasks.session) }
                }
            case .server:
                let address = task.address ?? ""
                HStack(spacing: 7) {
                    Icon(.globe, 12)
                    Line(address, 12, isCode: true, leading: 12.5 * 1.5 / 12)
                }
                .foregroundStyle(look.med)
                if let folder = taskFolder(task: task) {
                    Paragraph(folder, 12.5, leading: 1.5).foregroundStyle(look.dim)
                }
                link("Open in Browser") { app.workspace.browse(to: address) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func command(_ card: OpenedTask) -> some View {
        let isRunning = task.state == .running
        if let command = task.command {
            let text = command.trimmingCharacters(in: .whitespacesAndNewlines)
            RichText(
                content: RichContent(
                    runs: [
                        TextRun(text: "$ ", look: TextLook(color: look.ghost, isCode: true)),
                        TextRun(text: text, look: TextLook(color: look.ink(0.82), isCode: true)),
                    ],
                    size: 12, leading: 1.6, wrap: .letters, isCode: true
                ),
                isOnSurface: false
            )
            .place(0)
        }
        look.ink(0.07).frame(height: 1)
        let said = card.output?.text ?? taskSaid(task: task)
        Group {
            if said.isEmpty {
                quiet(taskSaidNothing(isRead: task.outputFile == nil || card.isRead, isRunning: isRunning))
            } else {
                AtMost(height: 300, scroll: card.scroll) {
                    RichText(content: written(said, isCut: card.output?.isCut == true), isOnSurface: false).place(1)
                }
            }
        }
        .task(id: Reads(file: task.outputFile, isRunning: isRunning, isOpen: card.isOpen)) {
            guard card.isOpen, let file = task.outputFile else { return }
            await tasks.read(file, into: card, isRunning: isRunning)
        }
    }

    private struct Reads: Hashable {
        let file: String?
        let isRunning: Bool
        let isOpen: Bool
    }

    private func written(_ text: String, isCut: Bool) -> RichContent {
        var runs = [TextRun(text: text, look: TextLook(color: look.ink(0.74), isCode: true))]
        if isCut { runs.insert(TextRun(text: "…\n", look: TextLook(color: look.dim, isCode: true)), at: 0) }
        return RichContent(runs: runs, size: 12, leading: 1.6, isCode: true)
    }

    private func quiet(_ says: String) -> some View {
        Line(says, 12.5, leading: 1.5).foregroundStyle(look.dim).padding(.vertical, 2)
    }

    private func link(_ name: String, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 7, action: action) { isHovered in
            HStack(spacing: 4) {
                Line(name, 12, .medium)
                Icon(.arrowUpRight, 12)
            }
            .foregroundStyle(isHovered ? look.high : look.med)
            .padding(.horizontal, 9)
            .frame(height: 24)
            .background(box(7).fill(look.ink(isHovered ? 0.12 : 0.07)))
        }
        .fixedSize()
        .padding(.leading, -1)
    }
}
