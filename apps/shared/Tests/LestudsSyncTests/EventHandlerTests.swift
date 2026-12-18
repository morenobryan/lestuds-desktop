import CloudKit
import Foundation
import Testing

@testable import LestudsSync

@Suite struct EventHandlerTests {
    let mapper = RecordMapper()

    // MARK: state, account, zone

    @Test func stateUpdatesAreSavedAsBase64() async throws {
        let store = FakeSyncStore()
        let handler = Fixtures.handler(store: store)
        await handler.handle(.stateUpdate(Data("engine-state".utf8)), control: FakeControl())
        #expect(store.requests == [.saveState(Data("engine-state".utf8).base64EncodedString())])
    }

    @Test(arguments: [AccountChange.signIn, .signOut, .switchAccounts])
    func accountChangesResetAndRequeueEverything(change: AccountChange) async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.section(), Fixtures.item()] }
        let control = FakeControl()
        let flag = Locked(false)
        let handler = Fixtures.handler(store: store, hooks: .init(accountChanged: { flag.withLock { $0 = true } }))

        await handler.handle(.accountChange(change), control: control)

        #expect(store.count("reset") == 1)
        #expect(
            Set(control.pendingChanges)
                == [.save(Fixtures.recordID(.section, Fixtures.uuidB)), .save(Fixtures.recordID(.item))])
        // A signed-out account has nowhere to create a zone.
        #expect(control.zoneSaves.count == (change == .signOut ? 0 : 1))
        #expect(flag.withLock { $0 })
    }

    @Test func aDeletedZoneIsRecreatedAndEverythingQueuedAgain() async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item()] }
        let control = FakeControl()
        let handler = Fixtures.handler(store: store)

        await handler.handle(.fetchedDatabaseChanges(deletedZones: [(Fixtures.zone, .deleted)]), control: control)

        #expect(store.count("reset") == 1)
        #expect(control.zoneSaves == [Fixtures.zone])
        #expect(control.pendingChanges == [.save(Fixtures.recordID(.item))])
    }

    @Test func aDifferentZoneBeingDeletedIsIgnored() async {
        let store = FakeSyncStore()
        let other = CKRecordZone.ID(zoneName: "Other", ownerName: CKCurrentUserDefaultName)
        await Fixtures.handler(store: store).handle(.fetchedDatabaseChanges(deletedZones: [(other, .purged)]), control: FakeControl())
        #expect(store.requests.isEmpty)
    }

    // MARK: fetched changes

    @Test func fetchedModificationsAndDeletionsGoToApply() async throws {
        let store = FakeSyncStore()
        let handler = Fixtures.handler(store: store)
        let server = try Fixtures.ckRecord(Fixtures.item(at: 42))

        await handler.handle(
            .fetchedRecordZoneChanges(modifications: [server], deletions: [Fixtures.recordID(.progress), Fixtures.recordID(.content)]),
            control: FakeControl())

        let batch = try #require(store.appliedBatches().first)
        #expect(batch.count == 3)
        let item = try #require(batch.first { $0.kind == .item })
        #expect(item.modifiedAt == 42)
        #expect(!item.deleted)
        #expect(item.systemFields == mapper.encodeSystemFields(server))
        for kind in [SyncKind.progress, .content] {
            let tomb = try #require(batch.first { $0.kind == kind })
            #expect(tomb.deleted)
            #expect(tomb.modifiedAt == 0)
            #expect(tomb.payload == nil)
        }
    }

    @Test func largeFetchesAreAppliedInChunks() async throws {
        let store = FakeSyncStore()
        let ids = (0..<120).map { String(format: "0b1f6f0e-6d56-4c1b-8d0a-%012d", $0) }
        let records = try ids.map { try Fixtures.ckRecord(Fixtures.item($0)) }
        await Fixtures.handler(store: store).handle(.fetchedRecordZoneChanges(modifications: records, deletions: []), control: FakeControl())
        #expect(store.appliedBatches().map(\.count) == [50, 50, 20])
    }

    @Test func recordsWeCannotReadAreSkippedNotFatal() async throws {
        let store = FakeSyncStore()
        let log = LogCollector()
        let broken = CKRecord(recordType: "item", recordID: Fixtures.recordID(.item, Fixtures.uuidB))
        let good = try Fixtures.ckRecord(Fixtures.item())
        await Fixtures.handler(store: store, log: log).handle(
            .fetchedRecordZoneChanges(modifications: [broken, good], deletions: []), control: FakeControl())
        #expect(store.appliedBatches().first?.map(\.id) == [Fixtures.uuidA])
        #expect(log.all.contains { $0.contains("skipping fetched record item.\(Fixtures.uuidB)") })
    }

    @Test func droppedRecordsAreLoggedAndLocalWinnersQueuedAgain() async throws {
        let store = FakeSyncStore()
        store.modify {
            $0.applyReport = ApplyReport(
                applied: 1, dropped: 1, localWon: [RecordRef(kind: .item, id: Fixtures.uuidA)],
                droppedRecords: [DroppedRecord(kind: .section, id: Fixtures.uuidB, reason: "name is taken")])
            // The local copy won, so it is still in the outbox.
            $0.pending = [Fixtures.item(at: 99)]
        }
        let log = LogCollector()
        let control = FakeControl()
        await Fixtures.handler(store: store, log: log).handle(
            .fetchedRecordZoneChanges(modifications: [try Fixtures.ckRecord(Fixtures.item(at: 1))], deletions: []), control: control)

        #expect(log.all.contains { $0.contains("dropped section.\(Fixtures.uuidB): name is taken") })
        #expect(control.pendingChanges == [.save(Fixtures.recordID(.item))])
    }

    @Test func aFailedApplyIsRetriedBeforeGivingUp() async throws {
        let store = FakeSyncStore()
        store.modify { $0.failApplyTimes = 2 }
        let resync = Locked(0)
        let handler = Fixtures.handler(store: store, hooks: .init(resyncNeeded: { resync.withLock { $0 += 1 } }))
        await handler.handle(.fetchedRecordZoneChanges(modifications: [try Fixtures.ckRecord(Fixtures.item())], deletions: []), control: FakeControl())
        #expect(store.count("apply") == 3)
        #expect(resync.withLock { $0 } == 0)
    }

    @Test func aStoreThatKeepsFailingMakesTheEngineStartOverInsteadOfLosingRecords() async throws {
        let store = FakeSyncStore()
        store.modify { $0.failApplyTimes = 99; $0.savedState = "old" }
        let status = StatusCollector()
        let resync = Locked(0)
        let handler = Fixtures.handler(store: store, status: status, hooks: .init(resyncNeeded: { resync.withLock { $0 += 1 } }))

        await handler.handle(.fetchedRecordZoneChanges(modifications: [try Fixtures.ckRecord(Fixtures.item())], deletions: []), control: FakeControl())

        #expect(resync.withLock { $0 } == 1)
        #expect(store.read { $0.savedState } == nil)
        // The engine's next state update must not bring the lost change token back.
        await handler.handle(.stateUpdate(Data("new".utf8)), control: FakeControl())
        #expect(store.read { $0.savedState } == nil)
        #expect(status.updates.contains { if case .phase(.error) = $0 { true } else { false } })
    }

    // MARK: pending changes

    @Test func reconcileAddsWhatIsMissingAndDoesNotDuplicate() async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item(), Fixtures.progress(), Fixtures.tombstone(.content)] }
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item))])
        let status = StatusCollector()
        let handler = Fixtures.handler(store: store, status: status)

        await handler.reconcile(control: control)
        await handler.reconcile(control: control)

        #expect(
            control.pendingChanges
                == [.save(Fixtures.recordID(.item)), .save(Fixtures.recordID(.progress)), .delete(Fixtures.recordID(.content))])
        #expect(status.updates.last == .pending(3))
    }

    @Test func reconcileSwapsASaveForADeleteWhenTheRecordWasRemoved() async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.tombstone(.item)] }
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item))])
        await Fixtures.handler(store: store).reconcile(control: control)
        #expect(control.pendingChanges == [.delete(Fixtures.recordID(.item))])
    }

    // MARK: next batch

    @Test func theNextBatchIsBuiltFromTheStoresPendingRecords() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.section(), Fixtures.item(), Fixtures.content(size: 3000), Fixtures.tombstone(.progress)] }
        let control = FakeControl()
        let handler = Fixtures.handler(store: store)

        let batch = try #require(await handler.nextBatch(control: control) { _ in true })

        #expect(batch.saves.map(\.recordType) == ["section", "item", "content"])
        #expect(batch.saves[2][RecordMapper.assetKey] is CKAsset)
        #expect(batch.deletes == [Fixtures.recordID(.progress)])
        #expect(store.requests.contains(.pending(limit: SyncEventHandler.batchLimit)))
    }

    @Test func recordsAlreadyInFlightAreNotSentTwice() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item(), Fixtures.section()] }
        let handler = Fixtures.handler(store: store)
        let first = try #require(await handler.nextBatch(control: FakeControl()) { _ in true })
        #expect(first.saves.count == 2)
        #expect(await handler.nextBatch(control: FakeControl()) { _ in true } == nil)
    }

    @Test func theEnginesScopeLimitsTheBatch() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item(), Fixtures.section()] }
        let section = Fixtures.recordID(.section, Fixtures.uuidB)
        let batch = try #require(await Fixtures.handler(store: store).nextBatch(control: FakeControl()) { $0.recordID == section })
        #expect(batch.saves.map(\.recordID) == [section])
    }

    @Test func staleEngineEntriesAreRemovedWhenTheStoreNoLongerHasThem() async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item()] }
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item)), .save(Fixtures.recordID(.section, Fixtures.uuidB))])
        let batch = await Fixtures.handler(store: store).nextBatch(control: control) { _ in true }
        #expect(batch?.saves.count == 1)
        #expect(control.pendingChanges == [.save(Fixtures.recordID(.item))])
    }

    @Test func nothingToSendGivesNoBatch() async {
        let store = FakeSyncStore()
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item))])
        #expect(await Fixtures.handler(store: store).nextBatch(control: control) { _ in true } == nil)
        #expect(control.pendingChanges.isEmpty)
    }

    @Test func aStoreErrorWhileBuildingABatchSendsNothing() async {
        let store = FakeSyncStore()
        store.modify { $0.failingCalls = ["pending"] }
        let status = StatusCollector()
        let batch = await Fixtures.handler(store: store, status: status).nextBatch(control: FakeControl()) { _ in true }
        #expect(batch == nil)
        #expect(status.updates.contains(.phase(.error("boom"))))
    }

    @Test func assetFilesAreDeletedWhenTheSendFinishes() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.content(size: 100)] }
        let assets = AssetStaging(directory: FileManager.default.temporaryDirectory.appending(path: "lestuds-assets-\(UUID().uuidString)"))
        let handler = Fixtures.handler(store: store, assets: assets)
        let batch = try #require(await handler.nextBatch(control: FakeControl()) { _ in true })
        let url = try #require((batch.saves[0][RecordMapper.assetKey] as? CKAsset)?.fileURL)
        #expect(FileManager.default.fileExists(atPath: url.path))
        await handler.handle(.willSendChanges, control: FakeControl())
        await handler.handle(.didSendChanges, control: FakeControl())
        #expect(!FileManager.default.fileExists(atPath: url.path))
    }

    // MARK: sent

    @Test func savedRecordsBecomeAcksWithTheirSystemFields() async throws {
        let store = FakeSyncStore()
        let handler = Fixtures.handler(store: store)
        let saved = try Fixtures.ckRecord(Fixtures.item(at: 77))
        await handler.handle(.sentRecordZoneChanges(SentRecords(saved: [saved])), control: FakeControl())
        #expect(store.sentAcks() == [SyncAck(kind: .item, id: Fixtures.uuidA, modifiedAt: 77, systemFields: mapper.encodeSystemFields(saved))])
    }

    @Test func deletesAreAckedWithTheTimeThatWasSent() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.tombstone(.item, at: 555)] }
        let handler = Fixtures.handler(store: store)
        let batch = try #require(await handler.nextBatch(control: FakeControl()) { _ in true })
        #expect(batch.deletes == [Fixtures.recordID(.item)])

        await handler.handle(.sentRecordZoneChanges(SentRecords(deleted: [Fixtures.recordID(.item)])), control: FakeControl())

        #expect(store.sentAcks() == [SyncAck(kind: .item, id: Fixtures.uuidA, modifiedAt: 555, systemFields: nil)])
    }

    @Test func aDeleteAckWithoutABatchLooksUpItsTimeInTheOutbox() async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.tombstone(.progress, at: 321)] }
        await Fixtures.handler(store: store).handle(.sentRecordZoneChanges(SentRecords(deleted: [Fixtures.recordID(.progress)])), control: FakeControl())
        #expect(store.sentAcks() == [SyncAck(kind: .progress, id: Fixtures.uuidA, modifiedAt: 321)])
    }

    @Test func deletingWhatTheServerNeverHadCountsAsDeleted() async {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.tombstone(.item, at: 9)] }
        let failed = [Fixtures.recordID(.item): CKError(.unknownItem)]
        await Fixtures.handler(store: store).handle(.sentRecordZoneChanges(SentRecords(failedDeletes: failed)), control: FakeControl())
        #expect(store.sentAcks().map(\.modifiedAt) == [9])
        #expect(store.failedRefs().isEmpty)
    }

    // MARK: send failures

    private func conflict(local: SyncRecord, server: SyncRecord) throws -> FailedRecordSave {
        let serverRecord = try Fixtures.ckRecord(server)
        let error = CKError(.serverRecordChanged, userInfo: [CKRecordChangedErrorServerRecordKey: serverRecord])
        return FailedRecordSave(record: try Fixtures.ckRecord(local), error: error)
    }

    @Test func aConflictAppliesTheServerRecordAndRequeuesWhenTheLocalCopyWon() async throws {
        let store = FakeSyncStore()
        store.modify {
            $0.pending = [Fixtures.item(at: 500)]
            $0.applyReport = ApplyReport(localWon: [RecordRef(kind: .item, id: Fixtures.uuidA)])
        }
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item))])
        let handler = Fixtures.handler(store: store)

        await handler.handle(
            .sentRecordZoneChanges(SentRecords(failedSaves: [try conflict(local: Fixtures.item(at: 500), server: Fixtures.item(at: 100))])),
            control: control)

        let applied = try #require(store.appliedBatches().first)
        #expect(applied.map(\.modifiedAt) == [100])
        #expect(applied[0].systemFields != nil)
        #expect(control.pendingChanges == [.save(Fixtures.recordID(.item))])
        #expect(store.failedRefs().isEmpty)
    }

    @Test func aConflictTheServerWonDropsTheLocalSend() async throws {
        let store = FakeSyncStore()
        // The store merged the server's record in and dropped its own outbox row.
        store.modify { $0.pending = [] }
        let control = FakeControl(pending: [.save(Fixtures.recordID(.item))])
        await Fixtures.handler(store: store).handle(
            .sentRecordZoneChanges(SentRecords(failedSaves: [try conflict(local: Fixtures.item(at: 5), server: Fixtures.item(at: 900))])),
            control: control)
        #expect(store.appliedBatches().count == 1)
        #expect(control.pendingChanges.isEmpty)
    }

    @Test func aMissingZoneRecreatesItAndRequeuesViaReset() async throws {
        let store = FakeSyncStore()
        store.modify { $0.pending = [Fixtures.item(), Fixtures.section()] }
        let control = FakeControl()
        let failures = [
            FailedRecordSave(record: try Fixtures.ckRecord(Fixtures.item()), error: CKError(.zoneNotFound)),
            FailedRecordSave(record: try Fixtures.ckRecord(Fixtures.section()), error: CKError(.userDeletedZone)),
        ]
        await Fixtures.handler(store: store).handle(.sentRecordZoneChanges(SentRecords(failedSaves: failures)), control: control)

        #expect(store.count("reset") == 1)
        #expect(control.zoneSaves == [Fixtures.zone])
        #expect(control.pendingChanges.count == 2)
    }

    @Test func anUnknownItemIsSavedAgainWithoutItsStaleChangeTag() async throws {
        let store = FakeSyncStore()
        let base = try Fixtures.ckRecord(Fixtures.item(at: 10))
        let tagged = Fixtures.item(at: 20, systemFields: mapper.encodeSystemFields(base))
        store.modify { $0.pending = [tagged] }
        let control = FakeControl()
        let handler = Fixtures.handler(store: store)
        let first = try #require(await handler.nextBatch(control: control) { _ in true })
        #expect(first.saves.count == 1)

        await handler.handle(
            .sentRecordZoneChanges(SentRecords(failedSaves: [FailedRecordSave(record: first.saves[0], error: CKError(.unknownItem))])),
            control: control)

        #expect(control.pendingChanges == [.save(Fixtures.recordID(.item))])
        let retry = try #require(await handler.nextBatch(control: control) { _ in true })
        #expect(retry.saves.count == 1)
    }

    @Test func anEnvironmentalErrorIsShownButDoesNotParkTheRecord() async throws {
        let store = FakeSyncStore()
        let status = StatusCollector()
        let failure = FailedRecordSave(record: try Fixtures.ckRecord(Fixtures.item()), error: CKError(.quotaExceeded))
        await Fixtures.handler(store: store, status: status).handle(.sentRecordZoneChanges(SentRecords(failedSaves: [failure])), control: FakeControl())
        #expect(store.failedRefs().isEmpty)
        #expect(status.updates.contains(.phase(.error("iCloud storage is full."))))
    }

    @Test func errorsTheEngineRetriesDoNotCountAsFailures() async throws {
        let store = FakeSyncStore()
        for code in [CKError.Code.networkUnavailable, .zoneBusy, .requestRateLimited, .notAuthenticated] {
            let failure = FailedRecordSave(record: try Fixtures.ckRecord(Fixtures.item()), error: CKError(code))
            await Fixtures.handler(store: store).handle(.sentRecordZoneChanges(SentRecords(failedSaves: [failure])), control: FakeControl())
        }
        #expect(store.failedRefs().isEmpty)
    }

    @Test func otherErrorsCountAsAFailureOfThatRecord() async throws {
        let store = FakeSyncStore()
        let failure = FailedRecordSave(record: try Fixtures.ckRecord(Fixtures.progress()), error: CKError(.invalidArguments))
        await Fixtures.handler(store: store).handle(.sentRecordZoneChanges(SentRecords(failedSaves: [failure])), control: FakeControl())
        #expect(store.failedRefs() == [RecordRef(kind: .progress, id: Fixtures.uuidA)])
    }

    // MARK: status

    @Test func aSyncCycleShowsSyncingThenIdleAndTheTime() async {
        let status = StatusCollector()
        let handler = Fixtures.handler(store: FakeSyncStore(), status: status)
        let control = FakeControl()
        await handler.handle(.willFetchChanges, control: control)
        await handler.handle(.willSendChanges, control: control)
        await handler.handle(.didFetchChanges, control: control)
        #expect(status.updates == [.phase(.syncing), .phase(.syncing)])
        await handler.handle(.didSendChanges, control: control)
        #expect(status.updates.suffix(2) == [.phase(.idle), .synced(Date(timeIntervalSince1970: 1_765_400_000))])
    }

    @Test func anErrorInACycleEndsItInTheErrorPhase() async throws {
        let status = StatusCollector()
        let handler = Fixtures.handler(store: FakeSyncStore(), status: status)
        let control = FakeControl()
        await handler.handle(.willSendChanges, control: control)
        let failure = FailedRecordSave(record: try Fixtures.ckRecord(Fixtures.item()), error: CKError(.quotaExceeded))
        await handler.handle(.sentRecordZoneChanges(SentRecords(failedSaves: [failure])), control: control)
        await handler.handle(.didSendChanges, control: control)
        #expect(status.updates.last == .phase(.error("iCloud storage is full.")))
        #expect(!status.updates.contains { if case .synced = $0 { true } else { false } })
    }

    @Test func aFetchThatFindsNoZoneRecoversIt() async {
        let store = FakeSyncStore()
        let control = FakeControl()
        await Fixtures.handler(store: store).handle(.didFetchRecordZoneChanges(zoneID: Fixtures.zone, error: CKError(.zoneNotFound)), control: control)
        #expect(store.count("reset") == 1)
        #expect(control.zoneSaves == [Fixtures.zone])
    }

    @Test func aStoppedHandlerIgnoresEverything() async {
        let store = FakeSyncStore()
        let handler = Fixtures.handler(store: store)
        await handler.stop()
        await handler.handle(.stateUpdate(Data("x".utf8)), control: FakeControl())
        #expect(await handler.nextBatch(control: FakeControl()) { _ in true } == nil)
        #expect(store.requests.isEmpty)
    }
}

@Suite struct ErrorClassTests {
    @Test func codesFallIntoTheClassesTheHandlerActsOn() {
        #expect(SyncErrorClass(CKError(.serverRecordChanged)) == .conflict)
        #expect(SyncErrorClass(CKError(.zoneNotFound)) == .zoneGone)
        #expect(SyncErrorClass(CKError(.userDeletedZone)) == .zoneGone)
        #expect(SyncErrorClass(CKError(.unknownItem)) == .unknownRecord)
        #expect(SyncErrorClass(CKError(.networkFailure)) == .engineRetries)
        #expect(SyncErrorClass(CKError(.quotaExceeded)) == .environment)
        #expect(SyncErrorClass(CKError(.invalidArguments)) == .permanent)
    }

    @Test func messagesAreOneSentence() {
        #expect(SyncErrorText.message(for: CKError(.notAuthenticated)) == "Sign in to iCloud to sync.")
        #expect(SyncErrorText.message(for: CKError(.constraintViolation)).hasPrefix("iCloud reported an error"))
    }
}
