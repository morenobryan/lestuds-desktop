// Regressions for the defects an independent review found in the sync package (S1 hook, S2, S3).
import CloudKit
import Foundation
import Testing

@testable import LestudsSync

@Suite struct InFlightTests {
    /// S2: a send cycle that ends without a per-record answer must not strand its records.
    @Test func aFinishedSendCycleReleasesRecordsThatGotNoAnswer() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item()] }
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item))])
        let handler = Fixtures.handler(store: store)
        await handler.handle(.willSendChanges, control: control)
        let first = await handler.nextBatch(control: control) { _ in true }
        #expect(first?.saves.count == 1)
        await handler.handle(.didSendChanges, control: control)

        await handler.handle(.willSendChanges, control: control)
        let second = await handler.nextBatch(control: control) { _ in true }
        #expect(second?.saves.count == 1)
    }
}

@Suite struct LimitExceededTests {
    private func five() -> (FakeSyncStore, FakeControl, [SyncRecord]) {
        let store = FakeSyncStore()
        let records = (0..<5).map { i in Fixtures.item(String(format: "0b1f6f0e-6d56-4c1b-8d0a-%012d", i), at: Int64(i)) }
        store.modify { $0.pending = records }
        let control = FakeControl(pending: records.map { .save(RecordMapper().recordID(for: $0.ref)) })
        return (store, control, records)
    }

    private func refuse(_ batch: OutgoingBatch, with code: CKError.Code, handler: SyncEventHandler, control: FakeControl) async {
        let failures = batch.saves.map { FailedRecordSave(record: $0, error: CKError(code)) }
        await handler.handle(.sentRecordZoneChanges(SentRecords(failedSaves: failures)), control: control)
    }

    /// S3: an oversized batch is halved until it fits, and a record that is too big alone is parked.
    @Test func anOversizedBatchIsHalvedAndALoneOversizedRecordIsParked() async throws {
        let (store, control, records) = five()
        let handler = Fixtures.handler(store: store)
        var sizes: [Int] = []
        for _ in 0..<3 {
            let batch = try #require(await handler.nextBatch(control: control, inScope: { _ in true }))
            sizes.append(batch.saves.count)
            await refuse(batch, with: .limitExceeded, handler: handler, control: control)
        }
        #expect(sizes == [5, 2, 1])
        #expect(store.failedRefs() == [records[0].ref])
    }

    @Test func theLimitRecoversAfterSuccessfulBatches() async throws {
        let store = FakeSyncStore()
        let records = (0..<400).map { i in Fixtures.item(String(format: "0b1f6f0e-6d56-4c1b-8d0a-%012d", i), at: Int64(i)) }
        store.modify { $0.pending = records }
        let control = FakeControl(pending: records.map { .save(RecordMapper().recordID(for: $0.ref)) })
        let handler = Fixtures.handler(store: store)
        var sizes: [Int] = []
        for round in 0..<4 {
            let batch = try #require(await handler.nextBatch(control: control, inScope: { _ in true }))
            sizes.append(batch.saves.count)
            if round == 0 {
                await refuse(batch, with: .limitExceeded, handler: handler, control: control)
            } else {
                await handler.handle(.sentRecordZoneChanges(SentRecords(saved: batch.saves)), control: control)
            }
        }
        #expect(sizes == [100, 50, 100, 100])
    }

    @Test func anOversizedBatchIsNotShownAsAnError() async throws {
        let (store, control, _) = five()
        let status = StatusCollector()
        let handler = Fixtures.handler(store: store, status: status)
        let big = try #require(await handler.nextBatch(control: control, inScope: { _ in true }))
        await refuse(big, with: .limitExceeded, handler: handler, control: control)
        #expect(!status.updates.contains { if case .phase(.error) = $0 { true } else { false } })
    }
}

private final class Fired: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func bump() { lock.withLock { n += 1 } }
    var count: Int { lock.withLock { n } }
}

@Suite struct RemoteAppliedHookTests {
    private func handler(_ store: FakeSyncStore, _ fired: Fired) -> SyncEventHandler {
        Fixtures.handler(store: store, hooks: .init(remoteApplied: { fired.bump() }))
    }

    /// S1: the host is told when sync wrote rows, so a UI on another store handle can refresh.
    @Test func aFetchThatAppliedRowsFiresTheHook() async throws {
        let store = FakeSyncStore()
        store.modify { $0.applyReport = ApplyReport(applied: 1) }
        let fired = Fired()
        let handler = handler(store, fired)
        let record = try Fixtures.ckRecord(Fixtures.item())
        await handler.handle(.fetchedRecordZoneChanges(modifications: [record], deletions: []), control: FakeControl())
        #expect(fired.count == 1)
    }

    @Test func aFetchThatAppliedNothingStaysQuiet() async throws {
        let store = FakeSyncStore()
        store.modify { $0.applyReport = ApplyReport(applied: 0, deferred: 1) }
        let fired = Fired()
        let handler = handler(store, fired)
        let record = try Fixtures.ckRecord(Fixtures.item())
        await handler.handle(.fetchedRecordZoneChanges(modifications: [record], deletions: []), control: FakeControl())
        #expect(fired.count == 0)
    }

    @Test func aResetFiresTheHook() async {
        let fired = Fired()
        let handler = handler(FakeSyncStore(), fired)
        await handler.handle(.accountChange(.switchAccounts), control: FakeControl())
        #expect(fired.count == 1)
        await handler.handle(
            .fetchedDatabaseChanges(deletedZones: [(Fixtures.zone, .deleted)]), control: FakeControl())
        #expect(fired.count == 2)
    }
}
