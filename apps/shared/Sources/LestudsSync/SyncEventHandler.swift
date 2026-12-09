// The sync logic: what to do with each engine event, and how to build the next batch.
//
// It works on `SyncEngineEvent` values and a `SyncEngineControl`, never on CloudKit's engine
// types, so tests drive it with hand-built events, a fake store and a fake control (R3: the
// merge rules are the store's; this only maps records and calls it).
import CloudKit
import Foundation

public actor SyncEventHandler {
    /// Callbacks into the coordinator.
    public struct Hooks: Sendable {
        /// The saved engine state can't be trusted (a fetched change could not be stored). The
        /// coordinator restarts the engine without state, so the next fetch is a full one.
        public var resyncNeeded: @Sendable () -> Void
        /// The iCloud account changed; read its status again.
        public var accountChanged: @Sendable () -> Void
        /// Rows were written to the local library by sync (records applied from iCloud), or the
        /// store was reset. A host whose UI only learns of its own handle's writes (the Mac,
        /// which writes through a second store handle) refreshes here. Fired off the main thread.
        public var remoteApplied: @Sendable () -> Void

        public init(
            resyncNeeded: @escaping @Sendable () -> Void = {}, accountChanged: @escaping @Sendable () -> Void = {},
            remoteApplied: @escaping @Sendable () -> Void = {}
        ) {
            self.resyncNeeded = resyncNeeded
            self.accountChanged = accountChanged
            self.remoteApplied = remoteApplied
        }
    }

    /// Most records in one batch.
    public static let batchLimit = 100
    /// Most records in one `apply` call.
    static let applyChunk = 50
    /// Stop adding records to a batch once their payloads pass this many bytes.
    static let batchByteBudget = 4_000_000

    private let store: any SyncStore
    private let mapper: RecordMapper
    private let assets: AssetStaging
    private let status: SyncStatusSink
    private let log: SyncLogger
    private let now: @Sendable () -> Date
    private let retryDelay: Duration
    private var hooks: Hooks

    private var active = true
    /// Records in a batch that was handed to the engine and not yet answered, with the
    /// `modified_at` that was sent.
    private var inFlight: [RecordRef: Int64] = [:]
    /// The current caps on a batch. CloudKit answers `limitExceeded` to a request that is too
    /// big (400 items, 2 MB); each such answer halves them, each success doubles them back.
    private var recordLimit = SyncEventHandler.batchLimit
    private var byteBudget = SyncEventHandler.batchByteBudget
    /// Payload bytes of the batch handed out last.
    private var lastBatchBytes = 0
    /// Records to save without their stored change tag (the server said it has no such record).
    private var fresh: Set<RecordRef> = []
    private var fetching = false
    private var sending = false
    private var cycleError: String?
    private var stateSavesSuppressed = false

    public init(
        store: any SyncStore, mapper: RecordMapper = RecordMapper(), assets: AssetStaging = AssetStaging(),
        status: SyncStatusSink = .discard, log: SyncLogger = .system, hooks: Hooks = Hooks(),
        now: @escaping @Sendable () -> Date = { Date() }, retryDelay: Duration = .milliseconds(250)
    ) {
        self.store = store
        self.mapper = mapper
        self.assets = assets
        self.status = status
        self.log = log
        self.hooks = hooks
        self.now = now
        self.retryDelay = retryDelay
    }

    public func setHooks(_ hooks: Hooks) { self.hooks = hooks }

    /// Stop reacting to events (sync was switched off or the engine was replaced).
    public func stop() {
        active = false
        assets.cleanup()
    }

    // MARK: Events

    public func handle(_ event: SyncEngineEvent, control: any SyncEngineControl) async {
        guard active else { return }
        switch event {
        case .stateUpdate(let data):
            await saveState(data)
        case .accountChange(let change):
            await accountChanged(change, control: control)
        case .fetchedDatabaseChanges(let zones):
            if zones.contains(where: { $0.zoneID.zoneName == mapper.zoneID.zoneName }) {
                log(.info, "the Lestuds zone was removed on the server (\(zones.map { "\($0.reason)" }.joined(separator: ",")))")
                await recoverZone(control: control)
            }
        case .fetchedRecordZoneChanges(let modifications, let deletions):
            await fetched(modifications: modifications, deletions: deletions, control: control)
        case .sentDatabaseChanges(let failures):
            for failure in failures {
                log(.error, "saving zone \(failure.zoneID.zoneName) failed: \(failure.error.code.rawValue)")
                recordError(SyncErrorText.message(for: failure.error))
            }
        case .sentRecordZoneChanges(let sent):
            await sentRecords(sent, control: control)
        case .willFetchChanges, .willFetchRecordZoneChanges:
            fetching = true
            status.send(.phase(.syncing))
        case .didFetchRecordZoneChanges(_, let error):
            if let error { await fetchFailed(error, control: control) }
        case .didFetchChanges:
            fetching = false
            finishCycleIfIdle()
        case .willSendChanges:
            sending = true
            status.send(.phase(.syncing))
        case .didSendChanges:
            sending = false
            // Whatever was handed out and never answered is offered again next cycle.
            inFlight.removeAll()
            assets.cleanup()
            finishCycleIfIdle()
        }
    }

    private func finishCycleIfIdle() {
        guard !fetching, !sending else { return }
        if let message = cycleError {
            status.send(.phase(.error(message)))
        } else {
            status.send(.phase(.idle))
            status.send(.synced(now()))
        }
        cycleError = nil
    }

    /// Show a problem. Inside a sync cycle it is reported when the cycle ends.
    private func recordError(_ message: String) {
        cycleError = message
        if !fetching, !sending { finishCycleIfIdle() }
    }

    // MARK: State and account

    private func saveState(_ data: Data) async {
        guard !stateSavesSuppressed else { return }
        do {
            try await retrying { try await self.store.saveState(data.base64EncodedString()) }
        } catch {
            log(.error, "saving the engine state failed: \(error.localizedDescription)")
            recordError(SyncErrorText.message(for: error))
        }
    }

    private func accountChanged(_ change: AccountChange, control: any SyncEngineControl) async {
        log(.info, "iCloud account change: \(change)")
        do { try await store.reset() } catch {
            log(.error, "reset after an account change failed: \(error.localizedDescription)")
            recordError(SyncErrorText.message(for: error))
        }
        inFlight.removeAll()
        fresh.removeAll()
        if change != .signOut { control.ensureZone(mapper.zoneID) }
        await reconcile(control: control)
        hooks.remoteApplied()
        hooks.accountChanged()
    }

    /// The zone is gone: create it again and queue everything.
    private func recoverZone(control: any SyncEngineControl) async {
        do { try await store.reset() } catch {
            log(.error, "reset after a zone loss failed: \(error.localizedDescription)")
            recordError(SyncErrorText.message(for: error))
        }
        inFlight.removeAll()
        fresh.removeAll()
        control.ensureZone(mapper.zoneID)
        await reconcile(control: control)
        hooks.remoteApplied()
    }

    // MARK: Fetched changes

    private func fetched(modifications: [CKRecord], deletions: [CKRecord.ID], control: any SyncEngineControl) async {
        var records: [SyncRecord] = []
        for record in modifications {
            do {
                records.append(try mapper.syncRecord(from: record))
            } catch {
                log(.error, "skipping fetched record \(record.recordID.recordName): \(error.localizedDescription)")
            }
        }
        for id in deletions {
            if let tombstone = mapper.tombstone(for: id) { records.append(tombstone) }
        }
        guard !records.isEmpty else { return }
        await applyRemote(records, control: control)
    }

    /// Hand remote records to the store in chunks, log what it dropped, and queue the ones the
    /// local copy won again.
    private func applyRemote(_ records: [SyncRecord], control: any SyncEngineControl) async {
        var localWon = false
        var applied = 0
        for start in stride(from: 0, to: records.count, by: Self.applyChunk) {
            let chunk = Array(records[start..<min(start + Self.applyChunk, records.count)])
            do {
                let report = try await retrying { try await self.store.apply(chunk) }
                for dropped in report.droppedRecords {
                    log(.error, "dropped \(dropped.kind.rawValue).\(dropped.id): \(dropped.reason)")
                }
                if !report.localWon.isEmpty { localWon = true }
                applied += report.applied
            } catch {
                // The engine has already moved its change token past these records, so they
                // would be lost. Throw its state away: the next fetch asks for everything.
                log(.error, "applying fetched records failed: \(error.localizedDescription)")
                recordError("Could not save changes from iCloud. Sync will start over.")
                stateSavesSuppressed = true
                try? await store.saveState(nil)
                if applied > 0 { hooks.remoteApplied() }
                hooks.resyncNeeded()
                return
            }
        }
        if applied > 0 { hooks.remoteApplied() }
        if localWon { await reconcile(control: control) }
        await refreshPending()
    }

    private func fetchFailed(_ error: CKError, control: any SyncEngineControl) async {
        switch SyncErrorClass(error) {
        case .zoneGone: await recoverZone(control: control)
        case .engineRetries: break
        default:
            log(.error, "fetching changes failed: \(error.code.rawValue)")
            recordError(SyncErrorText.message(for: error))
        }
    }

    // MARK: Pending changes

    /// Make the engine's pending list match the store's outbox: add what is missing and swap a
    /// save for a delete (or the reverse) when the record changed shape. Also refreshes the
    /// pending count.
    public func reconcile(control: any SyncEngineControl) async {
        guard active else { return }
        do {
            let ids = try await store.pendingIDs()
            let existing = Set(control.pendingChanges)
            var add: [PendingChange] = []
            var remove: [PendingChange] = []
            for id in ids {
                let recordID = mapper.recordID(for: id.ref)
                let (want, opposite): (PendingChange, PendingChange) =
                    id.deleted ? (.delete(recordID), .save(recordID)) : (.save(recordID), .delete(recordID))
                if existing.contains(opposite) { remove.append(opposite) }
                if !existing.contains(want) { add.append(want) }
            }
            if !remove.isEmpty { control.remove(remove) }
            if !add.isEmpty { control.add(add) }
            status.send(.pending(ids.count))
        } catch {
            log(.error, "reading pending ids failed: \(error.localizedDescription)")
        }
    }

    private func refreshPending() async {
        if let count = try? await store.status().pending { status.send(.pending(count)) }
    }

    // MARK: Sending

    /// The next request's records, built from the store's outbox. `inScope` is the engine's
    /// send scope. Returns nil when there is nothing to send.
    public func nextBatch(control: any SyncEngineControl, inScope: @Sendable (PendingChange) -> Bool) async -> OutgoingBatch? {
        guard active else { return nil }
        let records: [SyncRecord]
        do {
            records = try await store.pending(limit: recordLimit)
        } catch {
            log(.error, "reading pending records failed: \(error.localizedDescription)")
            recordError(SyncErrorText.message(for: error))
            return nil
        }
        let known = Set(records.map { mapper.recordID(for: $0.ref) })
        var batch = OutgoingBatch()
        var bytes = 0
        var stale: [PendingChange] = []

        for record in records {
            let ref = record.ref
            let recordID = mapper.recordID(for: ref)
            guard inFlight[ref] == nil else { continue }
            let change: PendingChange = record.deleted ? .delete(recordID) : .save(recordID)
            guard inScope(change) else { continue }
            if record.deleted {
                batch.deletes.append(recordID)
                inFlight[ref] = record.modifiedAt
                continue
            }
            if bytes >= byteBudget, !batch.saves.isEmpty { continue }
            do {
                let ck = try mapper.makeRecord(from: record, assets: assets, useSystemFields: !fresh.contains(ref))
                batch.saves.append(ck)
                bytes += record.payload?.count ?? 0
                inFlight[ref] = record.modifiedAt
            } catch {
                log(.error, "could not build \(ref.kind.rawValue).\(ref.id): \(error.localizedDescription)")
                try? await store.failed(kind: ref.kind, id: ref.id)
                stale.append(change)
            }
        }

        // Engine entries the store no longer has (acknowledged, merged away, or parked after too
        // many failures) would be asked for again and again. Only judge when the store showed
        // its whole outbox.
        if records.count < recordLimit {
            for change in control.pendingChanges where inScope(change) && !known.contains(change.recordID) {
                if let ref = mapper.ref(for: change.recordID), inFlight[ref] != nil { continue }
                stale.append(change)
            }
        }
        if !stale.isEmpty { control.remove(stale) }
        lastBatchBytes = bytes
        return batch.isEmpty ? nil : batch
    }

    private func sentRecords(_ sent: SentRecords, control: any SyncEngineControl) async {
        var acks: [SyncAck] = []
        var tombstones: [RecordRef] = []

        for record in sent.saved {
            guard let ref = mapper.ref(for: record.recordID) else { continue }
            let modified = mapper.modifiedAt(of: record) ?? inFlight[ref]
            inFlight[ref] = nil
            fresh.remove(ref)
            if let modified {
                acks.append(SyncAck(kind: ref.kind, id: ref.id, modifiedAt: modified, systemFields: mapper.encodeSystemFields(record)))
            }
        }
        // Deleting what the server never had is as good as deleting it.
        let deleted = sent.deleted + sent.failedDeletes.filter { SyncErrorClass($0.value) == .unknownRecord }.map(\.key)
        for id in deleted {
            if let ref = mapper.ref(for: id) { tombstones.append(ref) }
        }
        if !tombstones.isEmpty {
            let known = (try? await store.pendingIDs()) ?? []
            for ref in tombstones {
                let modified = inFlight[ref] ?? known.first { $0.ref == ref && $0.deleted }?.modifiedAt
                inFlight[ref] = nil
                if let modified { acks.append(SyncAck(kind: ref.kind, id: ref.id, modifiedAt: modified)) }
            }
        }
        if !acks.isEmpty {
            let toSend = acks
            do {
                try await retrying { try await self.store.sent(toSend) }
            } catch {
                log(.error, "acknowledging sent records failed: \(error.localizedDescription)")
                recordError(SyncErrorText.message(for: error))
            }
        }

        let oversized = sent.failedSaves.filter { SyncErrorClass($0.error) == .limitExceeded }.count
            + sent.failedDeletes.values.filter { SyncErrorClass($0) == .limitExceeded }.count
        if oversized > 0 {
            shrinkBatches(failedCount: oversized)
        } else if !sent.saved.isEmpty || !sent.deleted.isEmpty {
            growBatches()
        }

        var zoneRecovered = false
        for failure in sent.failedSaves {
            guard let ref = mapper.ref(for: failure.record.recordID) else { continue }
            inFlight[ref] = nil
            await failedSave(failure, ref: ref, control: control, zoneRecovered: &zoneRecovered, alone: oversized == 1)
        }
        for (recordID, error) in sent.failedDeletes where SyncErrorClass(error) != .unknownRecord {
            guard let ref = mapper.ref(for: recordID) else { continue }
            inFlight[ref] = nil
            await failedDelete(error, ref: ref, control: control, zoneRecovered: &zoneRecovered, alone: oversized == 1)
        }
        await refreshPending()
    }

    /// CloudKit refused a request as too big: the next ones carry half as many records and bytes.
    private func shrinkBatches(failedCount: Int) {
        recordLimit = max(1, min(recordLimit, failedCount) / 2)
        byteBudget = max(1, min(byteBudget, max(lastBatchBytes, 1)) / 2)
        log(.info, "a request was too big; batches are now at most \(recordLimit) records")
    }

    /// A batch got through: let the next ones grow back toward the defaults.
    private func growBatches() {
        recordLimit = min(Self.batchLimit, recordLimit * 2)
        byteBudget = min(Self.batchByteBudget, byteBudget * 2)
    }

    private func failedSave(
        _ failure: FailedRecordSave, ref: RecordRef, control: any SyncEngineControl, zoneRecovered: inout Bool,
        alone: Bool
    ) async {
        let recordID = failure.record.recordID
        switch SyncErrorClass(failure.error) {
        case .conflict:
            guard let server = failure.error.serverRecord, let remote = try? mapper.syncRecord(from: server) else {
                await markFailed(ref, failure.error)
                return
            }
            // The merge decides who wins. Either way the stored change tag is now the server's,
            // so a record the local copy won goes out again with the right tag.
            control.remove([.save(recordID)])
            await applyRemote([remote], control: control)
            await reconcile(control: control)
        case .zoneGone:
            if !zoneRecovered {
                zoneRecovered = true
                await recoverZone(control: control)
            }
        case .unknownRecord:
            fresh.insert(ref)
            control.add([.save(recordID)])
        case .limitExceeded:
            // Smaller batches follow. A request of one record that is still too big is this
            // record's own fault: park it.
            if alone { await markFailed(ref, failure.error) }
        case .engineRetries:
            log(.info, "save of \(ref.kind.rawValue).\(ref.id) will be retried: \(failure.error.code.rawValue)")
            recordError(SyncErrorText.message(for: failure.error))
        case .environment:
            log(.error, "save of \(ref.kind.rawValue).\(ref.id) failed: \(failure.error.code.rawValue)")
            recordError(SyncErrorText.message(for: failure.error))
        case .permanent:
            await markFailed(ref, failure.error)
        }
    }

    private func failedDelete(
        _ error: CKError, ref: RecordRef, control: any SyncEngineControl, zoneRecovered: inout Bool, alone: Bool
    ) async {
        switch SyncErrorClass(error) {
        case .limitExceeded:
            if alone { await markFailed(ref, error) }
        case .zoneGone:
            if !zoneRecovered {
                zoneRecovered = true
                await recoverZone(control: control)
            }
        case .engineRetries, .environment:
            log(.info, "delete of \(ref.kind.rawValue).\(ref.id) did not go through: \(error.code.rawValue)")
            recordError(SyncErrorText.message(for: error))
        default:
            await markFailed(ref, error)
        }
    }

    private func markFailed(_ ref: RecordRef, _ error: CKError) async {
        log(.error, "\(ref.kind.rawValue).\(ref.id) was refused: \(error.code.rawValue)")
        try? await store.failed(kind: ref.kind, id: ref.id)
        recordError(SyncErrorText.message(for: error))
    }

    // MARK: Retry

    /// Run a store call, trying again twice (with a short pause) before giving up.
    private func retrying<T: Sendable>(_ work: @Sendable () async throws -> T) async throws -> T {
        var delay = retryDelay
        for _ in 0..<2 {
            do { return try await work() } catch is CancellationError { throw CancellationError() } catch {
                try? await Task.sleep(for: delay)
                delay *= 2
            }
        }
        return try await work()
    }
}
