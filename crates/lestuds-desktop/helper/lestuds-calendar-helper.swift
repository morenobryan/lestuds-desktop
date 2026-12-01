// lestuds-calendar-helper: free/busy only.
//
//   status                    -> {"access":"not_determined|denied|restricted|granted"}
//   request                   -> prompts once, then the same shape as `status`
//   busy <from_unix> <to_unix> -> {"busy":[{"start":<unix>,"end":<unix>}]}
//                                or {"access":"<state>"} when not granted
//
// Only start and end times are ever written to the output. Titles, locations
// and notes are never read. Attendee status is checked in memory only to skip
// events the current user declined; nothing from attendees is output, logged
// or stored. Only `request` may show a prompt.

import EventKit
import Foundation

func accessName(_ status: EKAuthorizationStatus) -> String {
    switch status {
    case .notDetermined: return "not_determined"
    case .denied: return "denied"
    case .restricted: return "restricted"
    case .fullAccess, .authorized: return "granted"
    case .writeOnly: return "denied"
    @unknown default: return "denied"
    }
}

func emit(_ object: [String: Any]) -> Never {
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]),
        let text = String(data: data, encoding: .utf8)
    else {
        exit(1)
    }
    print(text)
    exit(0)
}

func emitAccess() -> Never {
    emit(["access": accessName(EKEventStore.authorizationStatus(for: .event))])
}

let args = CommandLine.arguments.dropFirst()
guard let command = args.first else { exit(2) }

switch command {
case "status":
    emitAccess()

case "request":
    let store = EKEventStore()
    let semaphore = DispatchSemaphore(value: 0)
    let completion: (Bool, Error?) -> Void = { _, _ in semaphore.signal() }
    if #available(macOS 14.0, *) {
        store.requestFullAccessToEvents(completion: completion)
    } else {
        store.requestAccess(to: .event, completion: completion)
    }
    // A timeout is not a failure: report whatever access is current.
    _ = semaphore.wait(timeout: .now() + 30)
    emitAccess()

case "busy":
    let rest = Array(args.dropFirst())
    guard rest.count == 2, let from = TimeInterval(rest[0]), let to = TimeInterval(rest[1]), to > from
    else { exit(2) }
    guard accessName(EKEventStore.authorizationStatus(for: .event)) == "granted" else {
        emitAccess()
    }
    let store = EKEventStore()
    let predicate = store.predicateForEvents(
        withStart: Date(timeIntervalSince1970: from),
        end: Date(timeIntervalSince1970: to),
        calendars: nil)
    var blocks: [[String: Int]] = []
    for event in store.events(matching: predicate) {
        if event.isAllDay || event.availability == .free { continue }
        if event.status == .canceled { continue }
        let declined = (event.attendees ?? []).contains {
            $0.isCurrentUser && $0.participantStatus == .declined
        }
        if declined { continue }
        blocks.append([
            "start": Int(event.startDate.timeIntervalSince1970),
            "end": Int(event.endDate.timeIntervalSince1970),
        ])
    }
    emit(["busy": blocks])

default:
    exit(2)
}
