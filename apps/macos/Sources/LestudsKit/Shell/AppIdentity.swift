// The app's user-visible name before the core has pushed a state: the bundle's own name
// ("Lestuds" or "Lestuds Dev"), which follows the channel the bundle was built for. The
// process name is the same for both channels (one executable), so it is only a last resort.
import Foundation

enum AppIdentity {
    static func name(info: [String: Any]?, processName: String) -> String {
        for key in ["CFBundleDisplayName", "CFBundleName"] {
            if let value = info?[key] as? String, !value.isEmpty { return value }
        }
        return processName
    }

    @MainActor
    static var current: String {
        name(info: Bundle.main.infoDictionary, processName: ProcessInfo.processInfo.processName)
    }
}
