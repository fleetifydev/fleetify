import FleetifyCore
import SwiftUI

/// Questions to Fleet about the sessions, which it only answers
/// (`AskFleetCard`).
struct PanelQuestions: View {
    @Bindable var panel: FleetPanelModel
    let asked: FleetAsked

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PanelFold(name: "Ask Fleet", icon: .brain, count: asked.answers.count, isOpen: panel.asksFleet) {
                panel.asksFleet.toggle()
            }
            if panel.asksFleet {
                VStack(alignment: .leading, spacing: 9) {
                    HStack(spacing: 6) {
                        PanelField(
                            name: "Ask Fleet", hint: FleetPanelModel.words.questionHint,
                            shape: .init(size: 12, above: 6, beside: 10, radius: 5, isRaised: true),
                            text: $panel.question
                        ) { panel.ask() }
                        .disabled(asked.isAsking)
                        button
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    if !asked.answers.isEmpty {
                        VStack(alignment: .leading, spacing: 7) {
                            ForEach(Array(asked.answers.enumerated()), id: \.offset) { answer($1) }
                        }
                    }
                }
                .padding(.top, 9)
            }
        }
        .panelPart(look)
    }

    private var button: some View {
        let color = panel.canAsk ? look.high : look.ghost
        return Press("Ask", radius: 5, pointer: panel.canAsk ? .hand : .arrow) { panel.ask() } content: { _ in
            HStack(spacing: 4) {
                if asked.isAsking {
                    Loader(size: 11, stroke: 2, color: color)
                } else {
                    Icon(.send, 10, stroke: 2.2)
                    Line("Ask", 11, .semibold)
                }
            }
            .foregroundStyle(color)
            .padding(.horizontal, 10)
            .frame(maxHeight: .infinity)
            .onCard(radius: 5, panel.canAsk ? look.srf2 : .clear, line: look.line)
        }
    }

    private func answer(_ one: FleetAnswered) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Paragraph(one.question, 11, leading: 1.4).foregroundStyle(look.med)
            HStack(alignment: .top, spacing: 7) {
                Icon(.brain, 10, stroke: 2.2).foregroundStyle(FleetInk.blue).padding(.top, 2)
                Paragraph(one.answer, 11.5, leading: 1.45).foregroundStyle(look.low)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// What Fleet keeps about the user, to read and to put right
/// (`FleetMemoryCard`).
struct PanelMemory: View {
    @Bindable var panel: FleetPanelModel
    let memory: FleetMemory

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PanelFold(
                name: FleetPanelModel.words.memory, icon: .sparkles, count: memory.kept?.count ?? 0,
                isOpen: panel.isMemoryOpen
            ) { panel.turnMemory() }
            if panel.isMemoryOpen {
                VStack(alignment: .leading, spacing: 7) {
                    if let instead = memory.instead {
                        if memory.kept == nil {
                            Line(instead, 11).foregroundStyle(look.ghost)
                        } else {
                            Paragraph(instead, 11.5, leading: 1.5).foregroundStyle(look.ghost)
                        }
                    }
                    ForEach(memory.kept ?? [], id: \.id) { KeptView(panel: panel, one: $0) }
                    if panel.isAdding { form } else { add }
                }
                .padding(.top, 9)
            }
        }
        .panelPart(look)
    }

    private var add: some View {
        Press("Add a memory", radius: 6) { panel.startAdding() } content: { _ in
            HStack(spacing: 5) {
                Icon(.plus, 11)
                Line("Add a memory", 11)
            }
            .foregroundStyle(look.low)
            .padding(.vertical, 5)
            .padding(.horizontal, 9)
            .overlay { box(6).strokeBorder(look.line, style: StrokeStyle(lineWidth: 1, dash: [3, 3])) }
        }
        .padding(.top, 2)
    }

    private var form: some View {
        let shape = PanelField.Shape(size: 11.5, above: 6, beside: 9, radius: 6)
        return VStack(alignment: .leading, spacing: 6) {
            PanelField(name: "Title", hint: FleetPanelModel.words.titleHint, shape: shape, text: $panel.title) {}
            PanelField(name: "Detail", hint: FleetPanelModel.words.detailHint, shape: shape, text: $panel.detail) {
                panel.add()
            }
            HStack(spacing: 6) {
                PanelButtons(size: 11, above: 5, beside: 11, radius: 6) {
                    panel.add()
                } cancel: {
                    panel.stopAdding()
                }
            }
        }
        .padding(.top, 2)
    }
}

/// One thing that Fleet keeps.
private struct KeptView: View {
    @Bindable var panel: FleetPanelModel
    let one: FleetKept

    @Environment(\.look) private var look

    var body: some View {
        let isCorrected = panel.correcting == one.id
        HStack(alignment: .top, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                name
                if isCorrected {
                    correction
                } else {
                    Paragraph(one.content, 11, leading: 1.45).foregroundStyle(look.low)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if !isCorrected { sign("Correct this", .pencil, 11, FleetInk.blue) { panel.correct(one) } }
            sign("Forget this", .trash, 12, look.theme.color.error.text) { panel.forget(one.id) }
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 9)
        .onCard(radius: 7, look.ink(0.03), line: look.line)
    }

    /// Its title, what kind it is, and whether Fleet learned it by itself.
    private var name: some View {
        HStack(spacing: 6) {
            Line(one.title, 11.5, .semibold).foregroundStyle(look.high)
            Line(one.kind.uppercased(), 8.5, .bold, spacing: 0.06)
                .foregroundStyle(look.ghost)
                .padding(.horizontal, 4)
                .onCard(radius: 4, .clear, line: look.line)
                .fixedSize()
            if one.isLearned {
                HStack(spacing: 2) {
                    Icon(.sparkles, 8)
                    Line("AUTO", 8.5, .bold, spacing: 0.06)
                }
                .foregroundStyle(FleetInk.blue)
                .fixedSize()
                .help("Fleet learned this automatically")
            }
        }
    }

    private var correction: some View {
        VStack(alignment: .leading, spacing: 5) {
            PanelField(
                name: one.title, hint: "", shape: .init(size: 11, above: 5, beside: 8, radius: 6),
                startsFocused: true, text: $panel.correction
            ) { panel.saveCorrection() }
            HStack(spacing: 5) {
                PanelButtons(size: 10.5, above: 3, beside: 9, radius: 5) {
                    panel.saveCorrection()
                } cancel: {
                    panel.stopCorrecting()
                }
            }
        }
        .padding(.top, 1)
    }

    /// A sign to press, which takes `color` under the pointer.
    private func sign(
        _ name: String, _ icon: Glyph, _ size: CGFloat, _ color: Color, action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 0, hint: name) { action() } content: { isHovered in
            Icon(icon, size).foregroundStyle(isHovered ? color : look.ghost).padding(2)
        }
    }
}
