// Fixture state for the spike. The real port would read these from the Rust
// controller through a bridge; this spike only tests the look.
import SwiftUI

enum Medium: String, Decodable { case article, paper, video, book, project
    var label: String { rawValue.capitalized }
}

enum ItemState: String, Decodable { case inbox, queued, reading, done, archived }
enum Place: String, CaseIterable { case desk, phone, bed }

struct Lane: Identifiable, Decodable { let id: String; let name: String; let isFocus: Bool }

struct Row: Identifiable, Decodable {
    let id: String
    let title: String
    let medium: Medium
    let lane: String?
    let state: ItemState
    let estimate: Int?
    let progress: Double
}

@MainActor @Observable
final class BenchModel {
    var lanes = [
        Lane(id: "1", name: "Systems", isFocus: true),
        Lane(id: "2", name: "Design", isFocus: false),
        Lane(id: "3", name: "Research", isFocus: false),
    ]
    var rows = [
        Row(id: "1", title: "How the Rust borrow checker reasons about lifetimes", medium: .article, lane: "1", state: .reading, estimate: 12, progress: 0.35),
        Row(id: "2", title: "Designing data-intensive applications, ch. 5", medium: .book, lane: "1", state: .queued, estimate: 40, progress: 0),
        Row(id: "3", title: "A field guide to SQLite's WAL mode", medium: .article, lane: "1", state: .queued, estimate: 9, progress: 0),
        Row(id: "4", title: "Depth without borders: surface steps in UI", medium: .video, lane: "2", state: .queued, estimate: 18, progress: 0),
        Row(id: "5", title: "Attention is all you need", medium: .paper, lane: "3", state: .reading, estimate: 25, progress: 0.6),
        Row(id: "6", title: "Rebuild the capture extension popup", medium: .project, lane: "2", state: .queued, estimate: nil, progress: 0),
    ]
    var selected = "1"
    var minutes: Int? = 15
    var place = Place.desk
    var laneFilter: String?
    var excluded = 2
    var snoozed = 1
    var home: String?
    var source = "fixtures"
    var inboxCount: Int? = 4
    /// Review counts are not bridged in the spike; fixtures show a sample.
    var reviewCount: Int? = 2

    var visible: [Row] { rows.filter { laneFilter == nil || $0.lane == laneFilter } }

    func lane(_ id: String?) -> Lane? { lanes.first { $0.id == id } }

    func move(_ delta: Int) {
        let ids = visible.map(\.id)
        guard let i = ids.firstIndex(of: selected) else { selected = ids.first ?? ""; return }
        selected = ids[min(max(i + delta, 0), ids.count - 1)]
    }

    /// "15 minutes at the " + italic "desk".
    var sentence: (String, String) {
        let amount = minutes.map { $0 == 1 ? "1 minute" : "\($0) minutes" } ?? "60+ minutes"
        let (prep, word) = switch place {
        case .desk: ("at the ", "desk")
        case .phone: ("on the ", "phone")
        case .bed: ("in ", "bed")
        }
        return ("\(amount) \(prep)", word)
    }
}

// MARK: - Live data from Rust (SPIKE bridge)

import CLestuds

private struct BenchPayload: Decodable {
    let rows: [Row]
    let lanes: [Lane]
    let excludedByPlace: Int
    let snoozed: Int
    let inbox: Int
}

extension BenchModel {
    /// Compose the bench in Rust off the main thread, then publish on the main actor.
    @MainActor func reload() {
        guard let home else { return }
        let minutes = Int32(self.minutes ?? -1)
        let place: UInt8 = switch self.place { case .desk: 0; case .phone: 1; case .bed: 2 }
        Task {
            // SQLite work stays off the main thread; only the decoded result comes back.
            let data = await Task.detached { () -> Data? in
                guard let raw = lestuds_bench_json(home, minutes, place) else { return nil }
                defer { lestuds_free_string(raw) }
                return Data(String(cString: raw).utf8)
            }.value
            guard let data, let payload = try? JSONDecoder().decode(BenchPayload.self, from: data) else {
                source = "bridge error: \(data.map { String(decoding: $0, as: UTF8.self) } ?? "nil")"
                return
            }
            rows = payload.rows
            lanes = payload.lanes
            excluded = payload.excludedByPlace
            snoozed = payload.snoozed
            inboxCount = payload.inbox
            reviewCount = nil
            source = "live: \(payload.rows.count) rows from Rust"
            if !rows.contains(where: { $0.id == selected }) { selected = visible.dropFirst().first?.id ?? "" }
        }
    }
}
