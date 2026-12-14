import SwiftUI
import WidgetKit

/// A round icon under the clock on the Lock Screen. A tap opens Unseal, and the app looks for a request from the
/// Mac at once. The contents never change: the widget knows nothing about requests (no push, no background network).
@main
struct UnsealWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "UnsealLauncher", provider: LauncherProvider()) { _ in
            LauncherView()
        }
        .configurationDisplayName("Unseal")
        .description("Открыть Unseal и подтвердить запрос с Mac.")
        .supportedFamilies([.accessoryCircular])
    }
}

struct LauncherView: View {
    var body: some View {
        ZStack {
            AccessoryWidgetBackground()
            Mark()
                .padding(12)
                .widgetAccentable()
        }
        .containerBackground(for: .widget) { Color.clear }
        .accessibilityElement()
        .accessibilityLabel("Открыть Unseal")
    }
}

/// The Unseal mark in one colour. The geometry comes from `branding/make-icons.swift`
/// (the Y axis goes up there and down here).
struct Mark: View {
    private static let line = 0.115

    var body: some View {
        GeometryReader { geo in
            let s = min(geo.size.width, geo.size.height)
            ZStack {
                // The gap is at the upper right, between 15° and 75°.
                Circle()
                    .trim(from: 0, to: 300.0 / 360)
                    .stroke(style: StrokeStyle(lineWidth: s * Self.line, lineCap: .round))
                    .rotationEffect(.degrees(-15))
                    .padding(s * Self.line / 2)
                Circle()
                    .frame(width: s * 0.23, height: s * 0.23)
                    .offset(y: -s * 0.08)
                Capsule()
                    .frame(width: s * 0.104, height: s * 0.28)
                    .offset(y: s * 0.07)
            }
            .frame(width: s, height: s)
            .position(x: geo.size.width / 2, y: geo.size.height / 2)
        }
    }
}

struct LauncherEntry: TimelineEntry { let date: Date }

struct LauncherProvider: TimelineProvider {
    func placeholder(in _: Context) -> LauncherEntry { LauncherEntry(date: .now) }
    func getSnapshot(in _: Context, completion: @escaping (LauncherEntry) -> Void) { completion(LauncherEntry(date: .now)) }
    func getTimeline(in _: Context, completion: @escaping (Timeline<LauncherEntry>) -> Void) {
        completion(Timeline(entries: [LauncherEntry(date: .now)], policy: .never))
    }
}
