// Entry point only. `--check-fonts` exits 0 when all 9 faces register; `--light`/`--dark`
// force the appearance; `--snapshot <png>` captures the window and quits.
import Foundation
import LestudsKit

let arguments = CommandLine.arguments

if arguments.contains("--check-fonts") {
    exit(LestudsApp.registerFonts() == 9 ? 0 : 1)
}

let dark: Bool? = arguments.contains("--dark") ? true : arguments.contains("--light") ? false : nil
let snapshot = arguments.firstIndex(of: "--snapshot").flatMap { index in
    index + 1 < arguments.count ? arguments[index + 1] : nil
}

MainActor.assumeIsolated {
    LestudsApp.run(dark: dark, snapshot: snapshot)
}
