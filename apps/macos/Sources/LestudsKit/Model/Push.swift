// The push envelope: `{"kind":"state","state":…,"effects":[…]}` or `{"kind":"fatal",…}`.
import Foundation

/// A one-shot platform action; never part of retained state (R6).
enum Effect: Hashable, Sendable {
    case copyText(String)
    case openUrl(String)
    case closed
}

extension Effect: Codable {
    private enum Keys: String, CodingKey { case type, text, url }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "copyText": self = .copyText(try c.decode(String.self, forKey: .text))
        case "openUrl": self = .openUrl(try c.decode(String.self, forKey: .url))
        case "closed": self = .closed
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .type, in: c, debugDescription: "unknown effect \(other)")
        }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .copyText(let text):
            try c.encode("copyText", forKey: .type)
            try c.encode(text, forKey: .text)
        case .openUrl(let url):
            try c.encode("openUrl", forKey: .type)
            try c.encode(url, forKey: .url)
        case .closed:
            try c.encode("closed", forKey: .type)
        }
    }
}

enum Push: Hashable, Sendable {
    case state(ViewState, effects: [Effect])
    case fatal(String)
}

extension Push: Codable {
    private enum Keys: String, CodingKey { case kind, state, effects, message }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .kind) {
        case "state":
            self = .state(
                try c.decode(ViewState.self, forKey: .state),
                effects: try c.decode([Effect].self, forKey: .effects))
        case "fatal": self = .fatal(try c.decode(String.self, forKey: .message))
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .kind, in: c, debugDescription: "unknown push \(other)")
        }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .state(let state, let effects):
            try c.encode("state", forKey: .kind)
            try c.encode(state, forKey: .state)
            try c.encode(effects, forKey: .effects)
        case .fatal(let message):
            try c.encode("fatal", forKey: .kind)
            try c.encode(message, forKey: .message)
        }
    }
}
