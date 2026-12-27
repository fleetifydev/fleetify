import FleetifyCore
import SwiftUI

/// What a routine can be started from (`TemplatesPanel`).
struct RoutineTemplates: View {
    let app: AppModel
    let routines: RoutinesModel

    @Environment(\.look) private var look

    var body: some View {
        if !routines.look.presets.isEmpty {
            over("Agent presets")
            RoutineGrid(least: 280, gap: 8) {
                ForEach(routines.look.presets, id: \.name) { RoutinePresetCard(routines: routines, preset: $0) }
            }
            .padding(.bottom, 16)
        }
        over("Automation presets")
        RoutineGrid(least: 280, gap: 8) {
            ForEach(routines.templates, id: \.name) { RoutineTemplateCard(routines: routines, template: $0) }
        }
        .padding(.bottom, 16)
        HStack(spacing: 12) {
            Paragraph("Looking for more? Community-built routines and integrations live in Plugins.", 11.5)
                .foregroundStyle(look.low)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            RoutinePill(name: "Browse plugins", kind: .filled, gap: 14) {
                app.show(.plugins)
            } content: {
                Line("Browse plugins", 11.5, .medium)
                Icon(.arrowRight, 10)
            }
        }
        .padding(.vertical, 10)
        .padding(.horizontal, 14)
        .onCard(radius: 8, look.theme.color.surface.sidebar, line: look.cardLine)
    }

    private func over(_ name: String) -> some View {
        Line(name.uppercased(), 11, .semibold, spacing: 0.06)
            .foregroundStyle(look.dim)
            .padding(.bottom, 8)
            .accessibilityAddTraits(.isHeader)
    }
}

/// A ready-made agent.
private struct RoutinePresetCard: View {
    let routines: RoutinesModel
    let preset: RoutinePreset

    @Environment(\.look) private var look

    var body: some View {
        Press(preset.title, radius: 9, ring: .own) {
            routines.write(.preset(name: preset.name))
        } content: { isHovered in
            VStack(alignment: .leading, spacing: 3) {
                Line(preset.title, 13, .semibold).foregroundStyle(look.high)
                Paragraph(preset.about, 11.5, leading: 1.4).lineLimit(2).foregroundStyle(look.dim)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(.vertical, 13)
            .padding(.horizontal, 15)
            .background(box(9).fill(look.theme.color.surface.card))
            .overlay(box(9).strokeBorder(isHovered ? look.theme.color.border.strong : look.line, lineWidth: 1))
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
    }
}

/// A routine to start from.
private struct RoutineTemplateCard: View {
    let routines: RoutinesModel
    let template: RoutineTemplate

    @Environment(\.look) private var look

    var body: some View {
        Press(template.name, radius: 8, ring: .own) {
            routines.write(.template(name: template.name))
        } content: { isHovered in
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 7) {
                    Text(verbatim: template.emoji).font(.geist(13)).fixedSize()
                    Line(template.name, 12.5, .medium, spacing: -0.005).foregroundStyle(look.high)
                }
                .frame(height: 18.75)
                .padding(.bottom, 4)
                Paragraph(template.about, 11.5, leading: 1.4).foregroundStyle(look.low)
                Spacer(minLength: 8)
                VStack(alignment: .leading, spacing: 2) {
                    if let schedule = template.schedule { fact(schedule, .clock, 10) }
                    if let trigger = template.trigger { fact(trigger, .zap, 9) }
                    if let with = template.worksWith { Line(with, 10.5, leading: 1.4).foregroundStyle(look.ghost) }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(.vertical, 11)
            .padding(.horizontal, 13)
            .background(box(8).fill(isHovered ? look.srf : look.theme.color.surface.sidebar))
            .overlay(box(8).strokeBorder(isHovered ? look.line : look.cardLine, lineWidth: 1))
            .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
        }
    }

    private func fact(_ text: String, _ icon: Glyph, _ size: CGFloat) -> some View {
        HStack(spacing: 5) {
            Icon(icon, size).foregroundStyle(look.ghost)
            Line(text, 10.5, leading: 1.4).foregroundStyle(look.dim)
        }
    }
}
