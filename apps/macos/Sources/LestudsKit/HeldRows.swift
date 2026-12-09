// The list rows Rust sent last, per list, so a frame that leaves them out can be filled in.
//
// Rust names each list's rows with `rowsKey` and omits `rows` while it knows this store holds
// that key (`Delivery` in the core). What the cursor changes is not part of the rows: it
// arrives beside them (`selectedId`, the Inbox's `cursorId` and delete controls) and is laid
// over the held rows here. An empty key means the rows in the frame are complete and nothing
// is held for that list. A list that is not on screen keeps its held rows.
import Foundation

struct HeldRows {
    private var library: (key: String, rows: [LibraryRowState])?
    private var inbox: (key: String, rows: [InboxRowState])?
    private var bench: (key: String, rows: [BoardRowState])?
    private var review: (key: String, suggestions: [SuggestionCardState], verdicts: [VerdictCardState])?

    /// Remember the rows `state` carries, fill the ones it omits, and lay the cursor over them.
    /// Returns what could not be filled; the list is then left empty.
    mutating func resolve(_ state: inout ViewState) -> [String] {
        var problems: [String] = []
        if var screen = state.library {
            if !Self.fill(&library, screen.rowsKey, &screen.rows) { problems.append("library rows missing for their key") }
            if let id = screen.selectedId, let i = screen.rows.firstIndex(where: { $0.id == id }) {
                screen.rows[i].selected = true
            }
            state.library = screen
        }
        if var screen = state.inbox {
            if !Self.fill(&inbox, screen.rowsKey, &screen.rows) { problems.append("inbox rows missing for their key") }
            if let id = screen.cursorId, let i = screen.rows.firstIndex(where: { $0.id == id }) {
                screen.rows[i].selected = !screen.rows[i].inBatch
                screen.rows[i].delete = screen.cursorDelete
                screen.rows[i].deleteHint = screen.cursorDeleteHint
            }
            state.inbox = screen
        }
        if var screen = state.bench {
            if !Self.fill(&bench, screen.rowsKey, &screen.board) { problems.append("bench rows missing for their key") }
            if let id = screen.selectedId, let i = screen.board.firstIndex(where: { $0.id == id }) {
                screen.board[i].selected = true
            }
            state.bench = screen
        }
        if var screen = state.review {
            if screen.rowsKey.isEmpty {
                review = nil
            } else if !screen.suggestions.isEmpty || !screen.verdicts.isEmpty {
                review = (screen.rowsKey, screen.suggestions, screen.verdicts)
            } else if let held = review, held.key == screen.rowsKey {
                screen.suggestions = held.suggestions
                screen.verdicts = held.verdicts
            } else {
                problems.append("review rows missing for their key")
            }
            if let id = screen.selectedSuggestionId, let i = screen.suggestions.firstIndex(where: { $0.id == id }) {
                screen.suggestions[i].selected = true
            }
            if let id = screen.selectedVerdictId, let i = screen.verdicts.firstIndex(where: { $0.id == id }) {
                screen.verdicts[i].selected = true
            }
            state.review = screen
        }
        return problems
    }

    private static func fill<Row>(_ held: inout (key: String, rows: [Row])?, _ key: String, _ rows: inout [Row]) -> Bool {
        if key.isEmpty {
            held = nil
            return true
        }
        if !rows.isEmpty {
            held = (key, rows)
            return true
        }
        if let held, held.key == key {
            rows = held.rows
            return true
        }
        return false
    }
}
