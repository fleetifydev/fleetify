import FleetifyCore
import SwiftUI

/// "On other devices": the sessions that are open on the account's other installs
/// (`layout/other-devices-section.tsx`). They run there, and can only be opened
/// there.
struct OtherDevicesSection: View {
    let model: AppModel

    @Environment(\.look) private var look

    var body: some View {
        let devices = model.otherDevices
        let isFolded = model.foldsOtherDevices
        VStack(alignment: .leading, spacing: 0) {
            if !devices.isEmpty {
                Press("On other devices", radius: 6) {
                    model.foldsOtherDevices.toggle()
                } content: { _ in
                    HStack(spacing: 6) {
                        HeadingWords(words: "On other devices")
                        Line("\(devices.reduce(0) { $0 + $1.sessions.count })", 11, leading: 1).monospacedDigit()
                        Icon(isFolded ? .chevronRight : .chevronDown, 11)
                    }
                    .foregroundStyle(look.ghost)
                    .padding(EdgeInsets(top: 12, leading: 10, bottom: 4, trailing: 10))
                }
                .accessibilityValue(isFolded ? "Folded" : "Open")
                if !isFolded {
                    ForEach(devices, id: \.id) { device in
                        heading(device)
                        ForEach(device.sessions, id: \.id) { OtherSessionRow(session: $0) }
                    }
                }
            }
        }
        .padding(.bottom, devices.isEmpty ? 0 : 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        // They are read while this can be seen.
        .background(WindowSight { model.core.seeOtherDevices(isSeen: $0) })
        .onAppear { model.core.seeOtherDevices(isSeen: true) }
        .onDisappear { model.core.seeOtherDevices(isSeen: false) }
    }

    private func heading(_ device: OtherDevice) -> some View {
        Press(device.name, radius: 6, hint: "Devices and sign-ins, in Settings") {
            model.openSettings(.account)
        } content: { _ in
            HStack(spacing: 6) {
                Icon(.monitor, 11)
                HeadingWords(words: device.name).opacity(0.8)
                Circle().fill(rgb(0x4ade80)).frame(width: 6, height: 6)
            }
            .foregroundStyle(look.ghost)
            .padding(EdgeInsets(top: 4, leading: 10, bottom: 2, trailing: 10))
        }
    }
}

private struct HeadingWords: View {
    let words: String

    private static let size: CGFloat = 10.5

    var body: some View {
        Words(words.uppercased(), Self.size, .medium, spacing: 0.5 / Self.size)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: Self.size * Typography.Body.leading)
    }
}

private struct OtherSessionRow: View {
    let session: OtherSession

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            SessionRing(status: status, across: 11).frame(width: 13, height: 13)
            Words(session.title, Typography.Size.s13)
                .foregroundStyle(status == "running" ? look.high : look.med)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: 18)
            Logo(tool: session.tool, size: 12).opacity(0.8)
        }
        .padding(.vertical, 6)
        .padding(.horizontal, 10)
        .contentShape(Rectangle())
        .help(session.hint)
    }

    private var status: String {
        switch session.state {
        case .running, .starting: "running"
        case .waiting: "waiting"
        case .error: "error"
        case .idle: "idle"
        }
    }
}
