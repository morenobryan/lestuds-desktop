import LestudsCommon
import SwiftUI
import UIKit

/// The app: four tabs, each with its own navigation stack, plus the sheets, the undo toast and
/// the Safari presentation every screen shares.
public struct RootView: View {
    private let model: AppModel
    @AppStorage(Appearance.storageKey) private var appearance = Appearance.system

    /// The model comes from the app delegate, which has already started opening the library.
    public init(model: AppModel) { self.model = model }

    public var body: some View {
        ThemedRoot(model: model)
            .preferredColorScheme(appearance.scheme)
    }
}

/// Reads the colour scheme after the override applies, so the palette follows it.
private struct ThemedRoot: View {
    let model: AppModel
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        @Bindable var model = model
        TabView(selection: $model.selectedTab) {
            Tab("Now", systemImage: "clock", value: AppTab.now) { NowView() }
            Tab("Lanes", systemImage: "rectangle.stack", value: AppTab.lanes) { LanesView() }
            Tab("Inbox", systemImage: "tray", value: AppTab.inbox) { InboxScreen() }
                .badge(model.inboxCount)
            Tab(value: AppTab.search, role: .search) { SearchScreen() }
        }
        .lestudsTheme()
        .environment(model)
        .overlay(alignment: .bottom) {
            if let toast = model.toast {
                ToastView(toast: toast) { Task { await model.undo(toast) } }
                    .lestudsTheme()
                    .padding(.bottom, 74)
                    .zIndex(1)
            }
        }
        .sheet(item: $model.presenting) { sheet in
            sheetContent(sheet)
                .safeAreaInset(edge: .bottom, spacing: 0) { SheetErrorBanner() }
                .lestudsTheme()
                .environment(model)
                .overlay(alignment: .bottom) { sheetToast }
        }
        .fullScreenCover(item: $model.safariURL) { url in
            SafariView(url: url).ignoresSafeArea()
        }
        .confirmationDialog(
            "Snooze until", isPresented: Binding(get: { model.snoozeTarget != nil }, set: { if !$0 { model.snoozeTarget = nil } }),
            titleVisibility: .visible
        ) {
            ForEach(model.settings?.snoozeOptions ?? []) { option in
                Button(option.label) {
                    if let id = model.snoozeTarget { Task { await model.snooze(id, preset: option.preset) } }
                }
            }
        }
        // A sheet shows its own error inline (SheetErrorBanner): an alert from here would dismiss
        // the sheet and the person would lose what they typed.
        .alert("That didn't work", isPresented: Binding(
            get: { model.errorMessage != nil && model.presenting == nil }, set: { if !$0 { model.errorMessage = nil } })
        ) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(model.errorMessage ?? "")
        }
        .environment(\.openURL, OpenURLAction { url in
            guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else { return .systemAction }
            model.safariURL = url
            return .handled
        })
        .sensoryFeedback(.success, trigger: model.doneTick)
        .sensoryFeedback(.impact(weight: .medium), trigger: model.snoozeTick)
        .task { await model.start() }
        .onChange(of: scenePhase, initial: true) { _, phase in Task { await model.scenePhaseChanged(phase) } }
        .onOpenURL { url in Task { await model.handle(deepLink: url) } }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willTerminateNotification)) { _ in
            Task { await model.shutDown() }
        }
        .overlay {
            if let error = model.openError {
                ContentUnavailableView {
                    Label("Lestuds can't open its library", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(error)
                } actions: {
                    Button("Try again") { Task { await model.start() } }
                }
                .background(.background)
            }
        }
    }

    @ViewBuilder private func sheetContent(_ sheet: AppModel.Sheet) -> some View {
        switch sheet {
        case .add(let prefill): AddSheet(prefill: prefill)
        case .settings: SettingsSheet()
        case .newLane: NewLaneSheet()
        case .laneSettings(let id): LaneSettingsSheet(id: id)
        case .triage(let ids): TriageSheet(ids: ids)
        }
    }

    @ViewBuilder private var sheetToast: some View {
        if let toast = model.toast, model.presenting != nil {
            ToastView(toast: toast) { Task { await model.undo(toast) } }.lestudsTheme().padding(.bottom, 24)
        }
    }
}
