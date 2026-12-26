import FleetifyCore
import Observation
import SwiftUI

/// Where the parts of the window are that the tour shows, while they are there.
@MainActor
@Observable
final class TourSpots {
    /// Each with whoever says so: one that goes away may do it after another took
    /// its place.
    private var places: [TourSpot: (by: UUID, at: CGRect)] = [:]

    subscript(_ spot: TourSpot) -> CGRect? { places[spot]?.at }

    func mark(_ spot: TourSpot, at place: CGRect, by view: UUID) { places[spot] = (view, place) }

    func forget(_ spot: TourSpot, by view: UUID) {
        if places[spot]?.by == view { places[spot] = nil }
    }
}

extension View {
    /// Has the tour of the first launch show this.
    func tourSpot(_ spot: TourSpot, in spots: TourSpots?) -> some View { modifier(Marks(spot: spot, spots: spots)) }
}

private struct Marks: ViewModifier {
    let spot: TourSpot
    let spots: TourSpots?

    @State private var id = UUID()

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                spots?.mark(spot, at: $0, by: id)
            }
            .onDisappear { spots?.forget(spot, by: id) }
    }
}

/// The tour of the first launch while it is open.
@MainActor
@Observable
final class TourModel {
    let steps = tourSteps(newSession: "⌘N", enhance: "⌘I")
    private(set) var at: Int
    @ObservationIgnored let spots: TourSpots
    /// Told whether the user saw it.
    @ObservationIgnored private let closed: (Bool) -> Void

    /// Nothing while there is nothing to show.
    init?(spots: TourSpots, closed: @escaping (Bool) -> Void) {
        guard let first = steps.firstIndex(where: { spots[$0.spot] != nil }) else { return nil }
        at = first
        self.spots = spots
        self.closed = closed
    }

    var step: TourStep { steps[at] }

    private func isThere(_ nth: Int) -> Bool { spots[steps[nth].spot] != nil }

    /// The steps whose part is there, and the one that shows.
    var there: [Int] { steps.indices.filter { $0 == at || isThere($0) } }

    /// The step before the one that shows, and the one after it.
    var before: Int? { steps.indices[..<at].last(where: isThere) }
    var after: Int? { steps.indices[(at + 1)...].first(where: isThere) }

    /// Goes to the next step, or to the one before. After the last it is over.
    func go(forward: Bool) {
        if let to = forward ? after : before {
            at = to
        } else if forward {
            close()
        }
    }

    /// Leaves a step whose part is gone. Once all are, as when the window closes,
    /// it is over, but not seen.
    func leaveGone() {
        guard !isThere(at) else { return }
        if after == nil, before == nil { closed(false) } else { go(forward: after != nil) }
    }

    /// Skipped is seen, too.
    func close() { closed(true) }
}
