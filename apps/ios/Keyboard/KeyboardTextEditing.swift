import Foundation

enum KeyboardTextEditing {
    static func startsSentence(after text: String) -> Bool {
        // "Done. ¿" still starts a sentence.
        let context = text.reversed().drop(while: { "¿¡".contains($0) })
        let meaningful = context.drop(while: { $0.isWhitespace && !$0.isNewline })
        guard let last = meaningful.first, !last.isNewline else { return true }
        // Without a space the word may go on: "google.com", "3.14".
        guard context.first?.isWhitespace == true else { return false }
        let punctuation = meaningful.drop(while: { "\"'’”»)]}".contains($0) })
        return punctuation.first.map { $0.isNewline || ".!?…".contains($0) } ?? false
    }

    /// Resolve vertical steps using only the nearby text the host supplies.
    /// A newline advances the row; wrapped visual rows are unavailable.
    static func verticalCursorMove(
        before: String, after: String, lines: Int, preferredColumn: Int?
    ) -> (offset: Int, column: Int)? {
        guard lines != 0 else { return nil }
        let preceding = before.suffix(2048)
        let following = after.prefix(2048)
        let caret = preceding.count
        var lineStarts = [0]
        var position = 0
        for context in [preceding, following] {
            for character in context {
                position += 1
                if character.isNewline { lineStarts.append(position) }
            }
        }

        guard let row = lineStarts.lastIndex(where: { $0 <= caret }) else { return nil }
        let destination = row + min(max(lines, -row), lineStarts.count - 1 - row)
        guard destination != row else { return nil }

        let column = preferredColumn ?? caret - lineStarts[row]
        let destinationStart = lineStarts[destination]
        let destinationEnd = destination + 1 < lineStarts.count ? lineStarts[destination + 1] - 1 : position
        let offset = destinationStart + min(column, destinationEnd - destinationStart) - caret
        return (offset, column)
    }

    static func trailingWordDeletionCount(in text: String) -> Int {
        let reversed = text.reversed()
        var index = reversed.startIndex
        var count = 0
        while index != reversed.endIndex, reversed[index].isWhitespace, !reversed[index].isNewline {
            count += 1
            reversed.formIndex(after: &index)
        }
        while index != reversed.endIndex, ".,:;!?)]}”".contains(reversed[index]) {
            count += 1
            reversed.formIndex(after: &index)
        }
        while index != reversed.endIndex {
            let character = reversed[index]
            guard character.isLetter || character.isNumber || character == "'" || character == "’" else { break }
            count += 1
            reversed.formIndex(after: &index)
        }
        if count > 0 { return count }
        return text.last.map { $0.isNewline ? 0 : 1 } ?? 0
    }
}

struct KeyboardCursorDrag {
    /// Finger travel per caret step at slow speed: wider than a glyph so slow drags land exactly.
    static let characterWidth: CGFloat = 12
    static let lineHeight: CGFloat = 25
    /// A step fires at 75% of its width and leaves the rest as a 6 pt band, so lift-off
    /// jitter and tiny reversals don't nudge the caret, but backing up one step is quick.
    private static let trigger: CGFloat = 0.75

    var preferredColumn: Int?
    private var last: CGPoint
    private var lastTime: TimeInterval?
    private var speed: CGFloat = 0
    /// Travel not yet spent on a step, per axis.
    private var x: CGFloat = 0
    private var y: CGFloat = 0

    init(origin: CGPoint) {
        last = origin
    }

    /// `time` enables acceleration for fast sweeps (up to 3x); nil keeps 1:1.
    mutating func steps(towards finger: CGPoint, at time: TimeInterval? = nil) -> (characters: Int, lines: Int) {
        let dx = finger.x - last.x
        let dy = finger.y - last.y
        last = finger
        var gain: CGFloat = 1
        if let time, let lastTime, time > lastTime {
            speed = speed * 0.7 + abs(dx) / CGFloat(time - lastTime) * 0.3
            gain = 1 + min(max((speed - 300) / 450, 0), 2)
        }
        if let time { lastTime = time }
        // Each movement counts toward the axis it mostly follows: a horizontal drag that
        // drifts never jumps lines, and a vertical one doesn't creep sideways.
        if abs(dy) > abs(dx) {
            y += dy
        } else {
            x += dx * gain
            let bleed = min(abs(y), abs(dx) * 0.5)
            y += y < 0 ? bleed : -bleed
        }
        return (Self.spend(&x, step: Self.characterWidth), Self.spend(&y, step: Self.lineHeight))
    }

    private static func spend(_ travel: inout CGFloat, step: CGFloat) -> Int {
        var count = 0
        while travel > step * trigger {
            travel -= step
            count += 1
        }
        while travel < -step * trigger {
            travel += step
            count -= 1
        }
        return count
    }
}
