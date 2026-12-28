import CoreText
import FleetifyCore
import Observation
import SwiftUI

/// What a session's folder has changed (`workspace/panes/diff-view.tsx`).
@MainActor
@Observable
final class ChangesModel {
    let session: String
    /// None beside a session that isn't started yet.
    private(set) var look: ChangesLook?
    private(set) var found = ChangesFound(files: [], says: "")
    var query = "" { didSet { if query != oldValue { search() } } }
    private(set) var isSearching = false
    var hasList = false
    private(set) var viewed: Set<String> = []
    private(set) var folded: Set<String> = []
    /// How much of a file's lines shows, while they fold.
    private var parts: [String: Double] = [:]
    /// The colours of the files, as far as they are known.
    private(set) var paints: [String: ChangePaint] = [:]
    /// Another number means that files have other lines.
    private var lines = 0
    /// Around where the page is scrolled to, in steps.
    var step = 0

    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let scroll = PageScroll(startsAtEnd: false)
    @ObservationIgnored let listScroll = PageScroll(startsAtEnd: false)
    @ObservationIgnored private let core: ChangesBook?
    @ObservationIgnored private var bodies: [String: ChangeBody] = [:]
    @ObservationIgnored private var asked: [String: Asked] = [:]
    @ObservationIgnored private var folds: [String: (from: Double, since: Double)] = [:]
    @ObservationIgnored private lazy var frames = Frames { [weak self] _ in self?.goOn() ?? false }

    private struct Asked: Equatable {
        let version: Int
        let isDark: Bool
        let isWhole: Bool
    }

    init(core: Core, session: String) {
        self.session = session
        self.core = core.changesBook(sessionId: session)
        texts.scroll = { [weak self] in self?.scroll.move(by: $0) }
        texts.order = { [weak self] in self?.order() ?? [:] }
        texts.whole = { [weak self] in self?.lines(from: $0, to: $1) }
        catchUp()
    }

    /// Goes on until the task that calls this is cancelled, as when the view
    /// closes.
    func follow() async {
        guard let core else { return }
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            core.close()
        }
    }

    private func catchUp() {
        guard let core else { return }
        let next = core.look()
        guard next != look else { return }
        let isOther = next.version != look?.version
        look = next
        guard isOther else { return }
        core.renew()
        bodies = [:]
        (paints, asked) = ([:], [:])
        texts.clear()
        viewed = Set(core.viewed())
        search()
        lines += 1
    }

    func read() { core?.read() }

    /// They show again: something may have changed them.
    func comeBack() {
        // It heard of nothing meanwhile.
        catchUp()
        if look?.isLoading == false { read() }
    }

    /// Shows what the branch changed, unless the user picked something else for
    /// good.
    func showBranch() {
        core?.readBranch()
        catchUp()
    }

    func compare(_ scope: ChangesScope) {
        core?.compare(scope: scope)
        catchUp()
    }

    var diff: String { core?.diff() ?? "" }

    // MARK: Searching

    /// What is searched for, while the field shows.
    var searched: String { isSearching ? query : "" }

    func turnSearch() {
        isSearching.toggle()
        if isSearching { search() } else { query = "" }
    }

    private func search() {
        let next = core?.search(query: searched)
        if let next, next != found {
            found = next
            if !searched.isEmpty { scroll.move(to: 0) }
        }
    }

    // MARK: The files

    /// Those that show.
    var files: [ChangeFile] {
        guard let all = look?.files else { return [] }
        return found.files.compactMap { all.indices.contains($0) ? all[$0] : nil }
    }

    private func order() -> [String: Int] {
        Dictionary(zip(files.map(\.path), 0...)) { first, _ in first }
    }

    func wholePath(_ file: ChangeFile) -> String { core?.wholePath(path: file.path) ?? file.path }

    func mark(_ file: ChangeFile, isViewed: Bool) {
        core?.mark(path: file.path, isViewed: isViewed)
        if isViewed {
            viewed.insert(file.path)
            fold(file.path, true)
        } else {
            viewed.remove(file.path)
        }
    }

    func markAll() {
        for file in look?.files ?? [] where !viewed.contains(file.path) { mark(file, isViewed: true) }
    }

    func clearViewed() {
        core?.clearViewed()
        viewed = []
    }

    func turn(_ file: ChangeFile) { fold(file.path, !folded.contains(file.path)) }

    func foldAll(_ isFolded: Bool) {
        for file in look?.files ?? [] { fold(file.path, isFolded) }
    }

    private func fold(_ path: String, _ isFolded: Bool) {
        guard folded.contains(path) != isFolded else { return }
        folds[path] = (parts[path] ?? (isFolded ? 1 : 0), CACurrentMediaTime())
        parts[path] = folds[path]?.from
        if isFolded { folded.insert(path) } else { folded.remove(path) }
        frames.start()
    }

    private func goOn() -> Bool {
        let now = CACurrentMediaTime()
        let isStill = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        for (path, fold) in folds {
            let end = folded.contains(path) ? 0.0 : 1
            let time = isStill ? 1 : min((now - fold.since) / 0.3, 1)
            if time >= 1 {
                (folds[path], parts[path]) = (nil, nil)
            } else {
                parts[path] = fold.from + (end - fold.from) * Motion.Easing.snap.value(at: time)
            }
        }
        return !folds.isEmpty
    }

    /// How much of a file's lines shows.
    private func part(_ path: String) -> Double { parts[path] ?? (folded.contains(path) ? 0 : 1) }

    /// Where the files are on the page, and how high all of it is.
    func places() -> (all: [ChangePlace], height: CGFloat) {
        var top: CGFloat = 0
        let all = files.map { file in
            let body = body(of: file.path)
            let place = ChangePlace(file: file, body: body, top: top, height: body.height * part(file.path))
            top = place.end
            return place
        }
        return (all, top)
    }

    /// Goes to a file, with its lines open.
    func show(_ file: ChangeFile) {
        fold(file.path, false)
        if let place = places().all.first(where: { $0.file.path == file.path }) { scroll.go(to: place.top) }
    }

    // MARK: The lines

    private func body(of path: String) -> ChangeBody {
        _ = lines
        if let known = bodies[path] { return known }
        let body = ChangeBody(core?.rows(path: path) ?? [])
        bodies[path] = body
        return body
    }

    /// Shows the lines before the change `hunk`, or without one more of them
    /// after the last.
    func showMore(of file: ChangeFile, before hunk: Int? = nil) {
        guard let core else { return }
        let (path, version) = (file.path, look?.version)
        Task {
            let isThere =
                if let hunk { await core.openGap(path: path, hunk: hunk) } else { await core.showMore(path: path) }
            guard isThere, look?.version == version else { return }
            bodies[path] = nil
            texts.clear()
            lines += 1
        }
    }

    /// Looks for the colours of a file, if they aren't known.
    func paint(_ path: String, isDark: Bool) {
        guard let core, let look else { return }
        let wanted = Asked(version: look.version, isDark: isDark, isWhole: core.isWhole(path: path))
        guard asked[path] != wanted else { return }
        asked[path] = wanted
        Task {
            let paint = await core.paint(path: path, isDark: isDark)
            if let paint, asked[path] == wanted { paints[path] = paint }
        }
    }

    /// Another number has a file's colours looked for again.
    var linesVersion: Int { lines }

    /// The text of the lines between two places, also of those that are out of
    /// sight.
    private func lines(from: PageTexts.End, to: PageTexts.End) -> String? {
        let order = order()
        guard let first = from.path.part.flatMap({ order[$0] }), let last = to.path.part.flatMap({ order[$0] }) else {
            return nil
        }
        var texts: [String] = []
        for (nth, file) in files.enumerated() where first <= nth && nth <= last && !folded.contains(file.path) {
            for (row, shown) in body(of: file.path).rows.enumerated() {
                guard case .line(let line) = shown.row else { continue }
                let (isFirst, isLast) = (nth == first && [row] == from.path.places, nth == last && [row] == to.path.places)
                if nth == first, let start = from.path.places.first, row < start { continue }
                if nth == last, let end = to.path.places.first, row > end { continue }
                let text = line.text as NSString
                let start = isFirst ? min(from.index, text.length) : 0
                let end = isLast ? min(to.index, text.length) : text.length
                texts.append(start < end ? text.substring(with: NSRange(location: start, length: end - start)) : "")
            }
        }
        return texts.joined(separator: "\n")
    }
}

/// The rows of a file, with where each begins.
@MainActor
final class ChangeBody {
    struct Shown {
        let row: ChangeRow
        let top: CGFloat
    }

    static let line: CGFloat = 20
    let rows: [Shown]
    let height: CGFloat
    /// How wide its longest line is, with the numbers before it.
    let width: CGFloat

    private static let letter: CGFloat = {
        let font = TextFonts.font(12.5, .regular, isCode: true)
        let line = CTLineCreateWithAttributedString(
            NSAttributedString(string: "0", attributes: [.font: font])
        )
        return CTLineGetTypographicBounds(line, nil, nil, nil)
    }()

    init(_ rows: [ChangeRow]) {
        var (top, widest) = (CGFloat(4), Int(0))
        self.rows = rows.map { row in
            defer { top += Self.height(of: row) }
            if case .line(let line) = row { widest = max(widest, codeColumns(line: line.text)) }
            return Shown(row: row, top: top)
        }
        height = top + 6
        width = (CGFloat(widest) * Self.letter).rounded(.up) + 2 * 46 + 6 + 16
    }

    private static func height(of row: ChangeRow) -> CGFloat {
        switch row {
        case .note, .more: 40
        case .gap: 42
        case .line: line
        }
    }
}

/// Where a file is on the page.
struct ChangePlace {
    static let head: CGFloat = 40

    let file: ChangeFile
    let body: ChangeBody
    let top: CGFloat
    /// Of what shows of its lines.
    let height: CGFloat

    /// With the line under it.
    var end: CGFloat { top + Self.head + height + 1 }
}

extension AppModel {
    /// Shows what the branch of the session that is open changed beside its chat.
    func showBranchChanges() {
        guard let session = beside?.session else { return }
        workspace.needChanges(of: session)
        workspace.changes?.showBranch()
        workspace.open(.changes)
    }
}
