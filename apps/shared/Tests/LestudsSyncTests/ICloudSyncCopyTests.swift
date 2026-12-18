import Foundation
import Testing

@testable import LestudsSync

@Suite struct ICloudSyncCopyTests {
    typealias Copy = ICloudSyncCopy

    @Test func statusLineFollowsThePhase() {
        #expect(Copy.status(phase: .off, pending: 3) == "Off")
        #expect(Copy.status(phase: .syncing, pending: 0) == "Syncing…")
        #expect(Copy.status(phase: .idle, pending: 0) == "Up to date")
        #expect(Copy.status(phase: .idle, pending: 1) == "1 change waiting")
        #expect(Copy.status(phase: .idle, pending: 7) == "7 changes waiting")
        #expect(Copy.status(phase: .error("iCloud storage is full."), pending: 2) == "iCloud storage is full.")
    }

    @Test func accountAndLastSyncedAreReadable() {
        let now = Date(timeIntervalSince1970: 1_765_400_000)
        let en = Locale(identifier: "en_US")
        #expect(Copy.lastSynced(nil, now: now, locale: en) == "Never")
        #expect(Copy.lastSynced(now.addingTimeInterval(-10), now: now, locale: en) == "Just now")
        #expect(Copy.lastSynced(now.addingTimeInterval(-300), now: now, locale: en) == "5 minutes ago")
        #expect(Copy.account(.available, on: .mac) == "Signed in")
        #expect(Copy.account(.noAccount, on: .mac).hasPrefix("Not signed in"))
        let all: [AccountStatus] = [.available, .noAccount, .restricted, .couldNotDetermine, .unknown]
        #expect(Set(all.map { Copy.account($0, on: .iPhone) }).count == 5)
    }

    @Test func theDeviceNamesItself() {
        #expect(Copy.account(.noAccount, on: .mac).contains("System Settings"))
        #expect(Copy.account(.noAccount, on: .iPhone) == "Not signed in. Sign in to iCloud in Settings.")
        #expect(Copy.account(.restricted, on: .iPhone) == "Restricted on this iPhone")
        #expect(Copy.notSetUpNote(on: .mac).contains("stays on this Mac"))
        #expect(Copy.notSetUpNote(on: .iPhone).contains("stays on this iPhone"))
    }

    @Test func syncNowOnlyWhenOnReadyAndIdle() {
        #expect(!Copy.canSyncNow(phase: .off, ready: true))
        #expect(!Copy.canSyncNow(phase: .syncing, ready: true))
        #expect(!Copy.canSyncNow(phase: .idle, ready: false))
        #expect(Copy.canSyncNow(phase: .idle, ready: true))
        #expect(Copy.canSyncNow(phase: .error("x"), ready: true))
        #expect(Copy.isOn(.idle) && Copy.isOn(.error("x")) && !Copy.isOn(.off))
    }
}
