// Small shared pieces: the logger and how CloudKit errors read to a person.
import CloudKit
import Foundation
import os

/// Where the sync code writes its log lines. Lines hold record kinds, uuids and reasons,
/// never titles, notes or text.
public struct SyncLogger: Sendable {
    public enum Level: Sendable { case debug, info, error }

    private let write: @Sendable (Level, String) -> Void

    public init(_ write: @escaping @Sendable (Level, String) -> Void) { self.write = write }

    public func callAsFunction(_ level: Level, _ message: String) { write(level, message) }

    /// os.Logger, subsystem `dev.lestuds.sync`.
    public static let system: SyncLogger = {
        let logger = Logger(subsystem: "dev.lestuds.sync", category: "engine")
        return SyncLogger { level, message in
            switch level {
            case .debug: logger.debug("\(message, privacy: .public)")
            case .info: logger.info("\(message, privacy: .public)")
            case .error: logger.error("\(message, privacy: .public)")
            }
        }
    }()
}

/// What to do about a CloudKit error from a save or a delete.
enum SyncErrorClass: Equatable {
    /// The engine retries these itself (network, busy, signed out, rate limit).
    case engineRetries
    /// Not the record's fault and not fixed by retrying soon: tell the person, keep the record.
    case environment
    /// The record's change tag is stale: take the server's copy and merge.
    case conflict
    /// The zone is gone: create it again and send everything.
    case zoneGone
    /// The server has no such record: save it afresh, without the change tag.
    case unknownRecord
    /// The request was too big (400 items or 2 MB): send fewer records at a time.
    case limitExceeded
    /// Anything else: count a failure so the record parks after a few.
    case permanent

    init(_ error: CKError) {
        switch error.code {
        case .serverRecordChanged: self = .conflict
        case .zoneNotFound, .userDeletedZone: self = .zoneGone
        case .unknownItem: self = .unknownRecord
        case .limitExceeded: self = .limitExceeded
        case .networkFailure, .networkUnavailable, .zoneBusy, .serviceUnavailable, .notAuthenticated,
            .operationCancelled, .requestRateLimited, .accountTemporarilyUnavailable:
            self = .engineRetries
        case .quotaExceeded, .managedAccountRestricted, .changeTokenExpired:
            self = .environment
        default: self = .permanent
        }
    }
}

enum SyncErrorText {
    /// One plain sentence for a status line.
    static func message(for error: CKError) -> String {
        switch error.code {
        case .quotaExceeded: "iCloud storage is full."
        case .notAuthenticated: "Sign in to iCloud to sync."
        case .networkUnavailable, .networkFailure: "No network connection."
        case .accountTemporarilyUnavailable: "iCloud is temporarily unavailable."
        case .managedAccountRestricted: "iCloud is restricted on this device."
        case .requestRateLimited, .zoneBusy, .serviceUnavailable: "iCloud is busy. Sync will try again."
        case .permissionFailure: "iCloud did not allow this change."
        default: "iCloud reported an error (\(error.code.rawValue))."
        }
    }

    static func message(for error: any Error) -> String {
        if let error = error as? CKError { return message(for: error) }
        if let error = error as? LocalizedError, let text = error.errorDescription { return text }
        return "Sync hit a problem (\(String(describing: type(of: error))))."
    }
}
