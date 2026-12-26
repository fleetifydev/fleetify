import FleetifyCore
import SwiftUI

/// What stands at the top of Fleet's map. The island opens to the control centre
/// in place, and closes again.
struct FleetDockView: View {
    /// How far it is from the window's top.
    static let top: CGFloat = 6

    private static let grows = TokenCurve(x1: 0.32, y1: 1.28, x2: 0.48, y2: 1)

    let app: AppModel
    let map: FleetMapModel
    /// How wide the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        if let island = map.island {
            let dock = map.dock
            let isOpen = dock.control != nil
            let closed = CGSize(width: FleetIslandView.width(in: window), height: FleetIslandView.height)
            let size = isOpen ? FleetControlView.size : closed
            let grows = Self.grows.animation(0.5)
            let shape = box(isOpen ? 8 : 12)
            ZStack(alignment: .top) {
                if let control = dock.control {
                    FleetControlView(app: app, map: map, control: control, unread: island.unread?.count)
                        .frame(width: size.width, height: size.height)
                        .comesIn(Motion.Easing.easeOut.animation(0.26))
                        .id(ObjectIdentifier(control))
                        .transition(.identity)
                } else {
                    // Its line stays where it is, in the middle.
                    FleetIslandView(app: app, map: map, island: island, width: closed.width)
                        .transition(.identity)
                }
            }
            .frame(width: size.width, height: size.height, alignment: .top)
            .background(look.theme.color.surface.sidebar)
            .clipShape(shape)
            .overlay {
                shape
                    .strokeBorder(isOpen ? look.theme.color.border.strong : look.line, lineWidth: 1)
                    .allowsHitTesting(false)
            }
            .background {
                if isOpen {
                    Color.clear
                        .shadows([TokenShadow(.black.opacity(0.32), y: 16, blur: 40)], radius: 8)
                        .comesIn(grows)
                        .transition(.identity)
                }
            }
            .moves(grows, with: isOpen)
            .contentShape(shape)
            .onContinuousHover { phase in
                switch phase {
                case .active: dock.moved()
                case .ended: dock.left()
                }
            }
            .pointer(.arrow)
            .liesOver(map, as: .island)
        }
    }
}

extension View {
    /// Has the island stay closed while the pointer is on this button of it.
    func keepsClosed(_ dock: FleetDock) -> some View {
        modifier(KeepsClosed(dock: dock))
    }
}

private struct KeepsClosed: ViewModifier {
    let dock: FleetDock

    @State private var id = UUID()

    func body(content: Content) -> some View {
        content
            .onHover { isOn in if isOn { dock.moved(onto: id) } else { dock.moved(off: id) } }
            // A button that goes away under the pointer doesn't hear that it left.
            .onDisappear { dock.moved(off: id) }
    }
}
