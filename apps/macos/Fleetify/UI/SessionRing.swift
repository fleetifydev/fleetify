import SwiftUI

/// How a session stands, as a ring.
struct SessionRing: View {
    let status: String
    var across: CGFloat = 10

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        switch status {
        case "running": Loader(size: across, stroke: 1.7, color: look.med)
        case "starting": Loader(size: across, stroke: 1.7, color: look.med).opacity(0.5)
        case "error":
            ring(FleetInk.red)
                .overlay {
                    Path { path in
                        let (near, far) = (across * 5.75 / 16, across * 10.25 / 16)
                        path.move(to: CGPoint(x: near, y: near))
                        path.addLine(to: CGPoint(x: far, y: far))
                        path.move(to: CGPoint(x: far, y: near))
                        path.addLine(to: CGPoint(x: near, y: far))
                    }
                    .stroke(FleetInk.red, style: StrokeStyle(lineWidth: line, lineCap: .round))
                }
        case "waiting":
            ring(FleetInk.amber)
                .overlay {
                    TimelineView(.animation(minimumInterval: 1.0 / 20, paused: reduceMotion)) { time in
                        let along = time.date.timeIntervalSinceReferenceDate / 2.2
                        let gone = reduceMotion ? 0 : (1 - cos(2 * .pi * along)) / 2
                        Circle()
                            .fill(FleetInk.amber)
                            .frame(width: across * 5.4 / 16, height: across * 5.4 / 16)
                            .opacity(1 - 0.6 * gone)
                    }
                }
        default: ring(look.dim.opacity(0.42))
        }
    }

    private var line: CGFloat { across * 1.7 / 16 }

    private func ring(_ color: Color) -> some View {
        Circle()
            .stroke(color, lineWidth: line)
            .frame(width: across * 13.3 / 16, height: across * 13.3 / 16)
            .frame(width: across, height: across)
    }
}
