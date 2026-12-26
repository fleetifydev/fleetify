import AppKit
import FleetifyCore
import Observation

/// The page of an agent in front of Fleet's map, while the user is inside of it.
@MainActor
@Observable
final class FleetCockpit {
    let id: String
    /// Its conversation, which is built once the way in is over.
    private(set) var chat: ChatModel?
    /// Its new name while that is typed in the header.
    var newName: String?
    var isRenaming: Bool { newName != nil }
    /// What the field for it holds. One that is about to go changes nothing any
    /// more.
    var typedName: String {
        get { newName ?? "" }
        set { if isRenaming { newName = newValue } }
    }

    /// Something that was pressed in the header isn't done yet.
    @ObservationIgnored private var isUnderway = false
    /// Follows the chat's composer.
    @ObservationIgnored private var composing: Task<Void, Never>?

    init(id: String) {
        self.id = id
    }

    /// The way in is over.
    func land(_ chat: ChatModel) {
        self.chat = chat
        let composer = chat.composer
        composing = Task { await composer.follow() }
    }

    /// The page goes away.
    func leave() {
        chat?.composer.stopListening()
        composing?.cancel()
    }

    /// Does what was pressed: one thing after the other, and a double click is
    /// one press.
    func does(_ what: @escaping @MainActor () async -> Void) {
        guard !isUnderway, !isPressedAgain else { return }
        isUnderway = true
        Task {
            await what()
            isUnderway = false
        }
    }
}

/// What stands in front of the map.
extension FleetMapModel {
    /// Dives into an agent or into Fleet's conversation.
    func dive(into inside: FleetInside) {
        act { $0.dive(inside: inside) }
    }

    /// Goes back out to the map. False when the user is there.
    @discardableResult
    func comeOut() -> Bool {
        act { $0.surface() }
    }

    /// Whether the user is inside of an agent, whose page has a composer of its
    /// own.
    var isInAgent: Bool { front.isDived && cockpit != nil }

    /// The composer that shows, once it is there.
    var composer: ComposerModel? { isInAgent ? cockpit?.chat?.composer : talk.composer }

    /// The conversation that shows, if one does.
    var shownChat: ChatModel? {
        if isInAgent { return cockpit?.chat }
        return talks || front.isDived ? talk.chat : nil
    }

    /// Whether the user is at something inside that would be lost with its page.
    var isBusyInside: Bool {
        guard front.isDived else { return false }
        return surface?.window?.firstResponder is NSTextView || cockpit?.chat?.composer.holdsSomething == true
    }

    /// Gives a session another name. The map says how that went, and this why it
    /// didn't work.
    func rename(_ id: String, _ name: String) async -> String? {
        let why = await core.rename(sessionId: id, title: name)
        act { _ in }
        return why
    }
}

extension FleetInside {
    var agent: String? {
        if case .agent(let id) = self { id } else { nil }
    }
}
