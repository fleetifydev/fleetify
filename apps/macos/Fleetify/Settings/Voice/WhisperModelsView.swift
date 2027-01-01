import FleetifyCore
import SwiftUI

/// The models for this computer: which are here, and what brings one.
struct WhisperModelsView: View {
    let voice: VoiceModel

    @Environment(\.look) private var look

    var body: some View {
        switch voice.whisper {
        case .offered(let models, let note):
            VStack(alignment: .leading, spacing: 8) {
                VStack(spacing: 5) {
                    ForEach(models, id: \.id) { row($0) }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("On-device model")
                if let note { VoiceNote(note) }
            }
        case .unsupported:
            VoiceNote(
                """
                This build was compiled without the local Whisper engine. Use Fleetify cloud or your own key.
                """
            )
        case nil: EmptyView()
        }
    }

    private func row(_ model: WhisperModel) -> some View {
        HStack(spacing: 8) {
            name(of: model)
                // Beside an error, that is what gives way.
                .layoutPriority(model.error == nil ? 0 : 1)
            rest(of: model)
        }
        // As high with a button in it as without.
        .frame(minHeight: 40)
        .padding(.horizontal, 11)
        .onCard(radius: 7, look.srf, line: look.line)
    }

    @ViewBuilder
    private func name(of model: WhisperModel) -> some View {
        let isPicked = model.isHere && model.id == voice.settings.model
        let shown = HStack(spacing: 10) {
            VoiceMark(isPicked: isPicked)
            Line(model.name, 12.5).foregroundStyle(look.high)
        }
        .frame(maxWidth: model.error == nil ? .infinity : nil, alignment: .leading)
        if model.isHere {
            Press(model.name, radius: 2, ring: .accent) { voice.pick(model: model.id) } content: { _ in shown }
                .accessibilityAddTraits(isPicked ? .isSelected : [])
        } else {
            shown
        }
    }

    @ViewBuilder
    private func rest(of model: WhisperModel) -> some View {
        if let progress = model.progress {
            Loader(size: 11, stroke: 2, color: look.dim)
            Line(progress, 11, isCode: true).foregroundStyle(look.dim).fixedSize()
            VoiceButton("Cancel \(model.name)", endsIt: true, gap: 3) { voice.cancel(model.id) } content: {
                Icon(.x, 9, stroke: 2.5)
                Line("Cancel", 11.5, .medium)
            }
        } else if let error = model.error {
            Line("✗ \(error)", 11, isCode: true)
                .foregroundStyle(voiceRed)
                .frame(maxWidth: .infinity, alignment: .trailing)
        } else {
            Line(model.size, 11).foregroundStyle(look.dim).fixedSize()
            if !model.isHere {
                VoiceButton("Download \(model.name)") { voice.download(model.id) } content: {
                    Icon(.download, 11)
                    Line("Download", 11.5, .medium)
                }
            }
        }
    }
}
