import FleetifyCore
import Observation
import SwiftUI

/// The colours of a text of code, which are found beside the main thread. While
/// the text is being written, it keeps those that it has.
@MainActor
@Observable
final class CodeColors {
    private struct Asked: Hashable {
        let text: String
        let language: String
        let isDark: Bool
    }

    /// Those that were found, so that what is drawn anew has them at once.
    private static var known: [Asked: [[CodeRun]]] = [:]

    private var found: (text: Asked, lines: [[CodeRun]])?
    @ObservationIgnored private var wanted: Asked?
    @ObservationIgnored private var isUnderWay = false

    /// The lines of `text`, each as code in `language`. They are looked for if
    /// they aren't known yet.
    func lines(of text: String, in language: String, _ look: Look) -> [[TextRun]] {
        let asked = Asked(text: text, language: language, isDark: look.isDark)
        if let known = Self.known[asked] { return known.map { runs($0, look) } }
        if wanted != asked {
            wanted = asked
            // Not while SwiftUI is at its views.
            Task { find() }
        }
        // By the byte: to Swift the end of a line on Windows is one letter.
        let lines = text.utf8.split(separator: 10, omittingEmptySubsequences: false).map { String(Substring($0)) }
        guard let found else { return lines.map { [plain($0, look)] } }
        var isSame = true
        return lines.enumerated().map { nth, line in
            guard isSame, nth < found.lines.count else { return [plain(line, look)] }
            let before = found.lines[nth].map(\.text).joined()
            isSame = before == line
            guard line.utf8.starts(with: before.utf8) else { return [plain(line, look)] }
            let rest = String(Substring(line.utf8.dropFirst(before.utf8.count)))
            return runs(found.lines[nth], look) + (rest.isEmpty ? [] : [plain(rest, look)])
        }
    }

    /// The same as one text.
    func runs(of text: String, in language: String, _ look: Look) -> [TextRun] {
        let lines = lines(of: text, in: language, look)
        return Array(lines.joined(separator: [plain("\n", look)]))
    }

    private func find() {
        guard !isUnderWay, let asked = wanted, found?.text != asked else { return }
        isUnderWay = true
        Task {
            let lines = await Task.detached(priority: .userInitiated) {
                colorCode(text: asked.text, language: asked.language, isDark: asked.isDark)
            }.value
            isUnderWay = false
            found = (asked, lines)
            // One that is still being written is soon another.
            if wanted == asked {
                if Self.known.count >= 300 { Self.known.removeAll() }
                Self.known[asked] = lines
            } else {
                find()
            }
        }
    }

    private func runs(_ line: [CodeRun], _ look: Look) -> [TextRun] { codeRuns(line, look) }

    private func plain(_ text: String, _ look: Look) -> TextRun {
        TextRun(text: text, look: TextLook(color: look.high, isCode: true))
    }
}

/// A line of code in the colours that were found for it.
@MainActor
func codeRuns(_ line: [CodeRun], _ look: Look) -> [TextRun] {
    line.map { run in
        var own = TextLook(color: run.color.map { rgb($0) } ?? look.high, isCode: true)
        if run.isBold { own.weight = .bold }
        (own.isItalic, own.isUnderlined, own.isStruck) = (run.isItalic, run.isUnderlined, run.isStruck)
        return TextRun(text: run.text, look: own)
    }
}
