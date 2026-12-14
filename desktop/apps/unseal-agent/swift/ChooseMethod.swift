// "How do you want to unlock?": two cards and a short animation of the selected one.
// The animation is a pure function of time (`Scene(method:time:)`), so any frame can be rendered and checked.
import AppKit
import SwiftUI

enum Method { case touchID, phone }

/// The paired phone, if any; the raw values are shared with `src/ui/choose_method.rs`.
enum PairedPhone: Int32 {
    case none = 0, iPhone = 1, android = 2, other = 3

    var noun: String {
        switch self {
        case .iPhone: return "iPhone"
        case .android: return "Android phone"
        case .none, .other: return "phone"
        }
    }
    var biometrics: String {
        switch self {
        case .iPhone: return "Face ID"
        case .android: return "fingerprint"
        case .none, .other: return "biometrics"
        }
    }
    var symbol: String { self == .android ? "touchid" : "faceid" }
}

/// What the user asked for; the raw values are shared with `src/ui/choose_method.rs`.
enum Choice: Int32 { case close = 0, touchID = 1, pairedPhone = 2, pairPhone = 3 }

// MARK: - timing

/// 0 before `from`, 1 after `to`, smooth in between.
private func ramp(_ t: Double, _ from: Double, _ to: Double) -> Double {
    let x = min(max((t - from) / (to - from), 0), 1)
    return x * x * (3 - 2 * x)
}

/// Like `ramp`, but overshoots a little before it settles.
private func pop(_ t: Double, _ from: Double, _ duration: Double = 0.5) -> Double {
    let x = (t - from) / duration
    if x <= 0 { return 0 }
    return x >= 1.6 ? 1 : 1 - exp(-5 * x) * cos(7 * x)
}

private let accent = Color(red: 0.25, green: 0.52, blue: 1)
private let good = Color(red: 0.2, green: 0.78, blue: 0.42)

// MARK: - pieces

/// A browser window whose contents are blurred until `open` reaches 1.
private struct Vault: View {
    var open: Double
    var lockPop: Double

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 5) {
                ForEach(0..<3, id: \.self) { _ in Circle().fill(.primary.opacity(0.16)).frame(width: 7, height: 7) }
                Spacer()
            }
            .padding(.horizontal, 11).frame(height: 24).background(.primary.opacity(0.04))
            ZStack {
                VStack(alignment: .leading, spacing: 11) {
                    ForEach(0..<3, id: \.self) { row in
                        HStack(spacing: 10) {
                            RoundedRectangle(cornerRadius: 6).fill([accent, good, .orange][row].opacity(0.85)).frame(width: 22, height: 22)
                            VStack(alignment: .leading, spacing: 5) {
                                Capsule().fill(.primary.opacity(0.32)).frame(width: [88, 112, 74][row], height: 6)
                                Capsule().fill(.primary.opacity(0.14)).frame(width: [128, 96, 118][row], height: 5)
                            }
                        }
                        .offset(y: 6 * (1 - open))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 20)
                .blur(radius: 7 * (1 - open)).opacity(0.35 + 0.65 * open)
                Image(systemName: open > 0.02 ? "lock.open.fill" : "lock.fill")
                    .font(.system(size: 25, weight: .medium)).foregroundStyle(.white)
                    .frame(width: 58, height: 58).background(Circle().fill(accent.gradient))
                    .shadow(color: accent.opacity(0.35), radius: 10, y: 4)
                    .scaleEffect(1 + 0.12 * lockPop + 0.25 * open).opacity(1 - ramp(open, 0.25, 0.9))
            }
            .frame(maxHeight: .infinity)
        }
        .frame(width: 222, height: 150)
        .background(Color(nsColor: .windowBackgroundColor))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(.primary.opacity(0.1)))
        .shadow(color: .black.opacity(0.16), radius: 16, y: 8)
    }
}

/// Dots running along an arc between the window and the device.
private struct Signal: View {
    var progress: Double
    var from: CGPoint
    var to: CGPoint

    var body: some View {
        ForEach(0..<4, id: \.self) { i in
            let p = progress * 1.36 - Double(i) * 0.12
            let x = min(max(p, 0), 1)
            Circle().fill(accent).frame(width: 7 - CGFloat(i), height: 7 - CGFloat(i))
                .position(x: from.x + (to.x - from.x) * x, y: from.y + (to.y - from.y) * x - 22 * sin(.pi * x))
                .opacity(p > 0 && p < 1 ? 1 - 0.2 * Double(i) : 0)
        }
    }
}

/// The glyph turning into a checkmark.
private struct Confirmed: View {
    var symbol: String
    var size: CGFloat
    var fill: Double
    var done: Double

    var body: some View {
        ZStack {
            Image(systemName: symbol).foregroundStyle(.primary.opacity(0.25))
            Image(systemName: symbol).foregroundStyle(accent)
                .mask(alignment: .bottom) { Rectangle().scaleEffect(y: fill, anchor: .bottom) }
        }
        .font(.system(size: size, weight: .regular)).scaleEffect(1 - 0.3 * min(done, 1)).opacity(1 - min(done * 2, 1))
        .overlay {
            Image(systemName: "checkmark").font(.system(size: size * 0.78, weight: .semibold)).foregroundStyle(good)
                .scaleEffect(max(done, 0.01)).opacity(min(done * 2, 1))
        }
    }
}

private struct TouchKey: View {
    var press: Double
    var fill: Double
    var ripple: Double
    var done: Double

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(accent, lineWidth: 2)
                .scaleEffect(1 + 0.35 * ripple).opacity(ripple > 0 ? 0.6 * (1 - ripple) : 0)
            RoundedRectangle(cornerRadius: 24, style: .continuous).fill(Color(nsColor: .controlBackgroundColor))
                .shadow(color: .black.opacity(0.22 - 0.12 * press), radius: 14 - 8 * press, y: 8 - 5 * press)
            RoundedRectangle(cornerRadius: 24, style: .continuous).strokeBorder(.primary.opacity(0.12))
            Confirmed(symbol: "touchid", size: 54, fill: fill, done: done)
        }
        .frame(width: 104, height: 104).scaleEffect(1 - 0.06 * press)
    }
}

private struct Phone: View {
    var request: Double
    var swipe: Double
    var face: Double
    var fill: Double
    var done: Double

    var symbol: String

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Color(white: 0.07))
            RoundedRectangle(cornerRadius: 19, style: .continuous)
                .fill(LinearGradient(colors: [Color(red: 0.1, green: 0.14, blue: 0.25), Color(white: 0.06)], startPoint: .top, endPoint: .bottom)).padding(3)
            Capsule().fill(.black).frame(width: 28, height: 8).offset(y: -76)
            ZStack {
                Image(systemName: "lock.fill").font(.system(size: 27, weight: .medium)).foregroundStyle(.white.opacity(0.35 + 0.65 * request))
                    .scaleEffect(0.9 + 0.1 * request).opacity(1 - face)
                Confirmed(symbol: symbol, size: 42, fill: fill, done: done).opacity(face).scaleEffect(0.85 + 0.15 * face)
            }
            .offset(y: -18)
            // the same slider as in the phone app
            ZStack(alignment: .leading) {
                Capsule().fill(.white.opacity(0.1))
                Capsule().fill(accent.opacity(0.55)).frame(width: 22 + 50 * swipe)
                Circle().fill(.white).frame(width: 18, height: 18).offset(x: 2 + 50 * swipe)
            }
            .frame(width: 72, height: 22).offset(y: 58 + 10 * (1 - request)).opacity(request * (1 - face))
        }
        .environment(\.colorScheme, .dark)
        .frame(width: 92, height: 184)
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(.white.opacity(0.18)))
        .shadow(color: .black.opacity(0.3), radius: 16, y: 8)
    }
}

// MARK: - scene

struct Scene: View {
    static let size = CGSize(width: 472, height: 224)
    var method: Method
    var phone: PairedPhone
    var time: Double

    static func length(_ m: Method) -> Double { m == .touchID ? 4.6 : 5.8 }
    /// A moment when everything is unlocked: shown instead of the animation with "Reduce motion".
    static func still(_ m: Method) -> Double { length(m) - 1 }

    var body: some View {
        let t = time, end = Self.length(method)
        let visible = ramp(t, 0, 0.3) * (1 - ramp(t, end - 0.35, end))
        ZStack {
            switch method {
            case .touchID:
                let open = ramp(t, 2.1, 2.7)
                Vault(open: open, lockPop: bump(t, 1.95)).position(x: 160, y: 112)
                Signal(progress: ramp(t, 1.65, 2.1), from: CGPoint(x: 318, y: 92), to: CGPoint(x: 252, y: 96))
                TouchKey(press: ramp(t, 0.55, 0.75) - ramp(t, 1.5, 1.7), fill: ramp(t, 0.7, 1.45), ripple: linear(t, 0.7, 1.5), done: pop(t, 1.5))
                    .position(x: 372, y: 112)
            case .phone:
                let open = ramp(t, 3.35, 3.95)
                Vault(open: open, lockPop: bump(t, 0.35) + bump(t, 3.2)).position(x: 160, y: 112)
                Signal(progress: ramp(t, 0.45, 1.0), from: CGPoint(x: 252, y: 92), to: CGPoint(x: 336, y: 92))
                Signal(progress: ramp(t, 2.9, 3.4), from: CGPoint(x: 336, y: 92), to: CGPoint(x: 252, y: 92))
                Phone(request: ramp(t, 0.85, 1.2), swipe: ramp(t, 1.35, 1.95), face: ramp(t, 1.95, 2.15), fill: ramp(t, 2.1, 2.6), done: pop(t, 2.65), symbol: phone.symbol)
                    .position(x: 376, y: 112)
            }
        }
        .frame(width: Self.size.width, height: Self.size.height).opacity(visible)
        .accessibilityHidden(true)
    }

    private func bump(_ t: Double, _ at: Double) -> Double { ramp(t, at, at + 0.15) - ramp(t, at + 0.15, at + 0.35) }
    private func linear(_ t: Double, _ a: Double, _ b: Double) -> Double { t >= b ? 0 : min(max((t - a) / (b - a), 0), 1) }
}

// MARK: - window contents

final class ChooseMethodModel: ObservableObject {
    @Published var selected: Method { didSet { if selected != oldValue { started = Date() } } }
    /// `unseal_platform::BiometricState`: 0 ready, 1 no sensor, 2 no fingerprints, 3 unavailable.
    @Published var sensor: Int32
    @Published var started = Date()
    let current: Method?
    let phone: PairedPhone
    private let readSensor: () -> Int32
    let choose: (Choice) -> Void

    init(current: Method?, phone: PairedPhone, readSensor: @escaping () -> Int32, choose: @escaping (Choice) -> Void) {
        self.current = current; self.phone = phone; self.readSensor = readSensor; self.choose = choose
        let s = readSensor()
        sensor = s
        selected = current ?? (s == 0 ? .touchID : .phone)
    }

    /// The keyboard may be connected while the window is open.
    func refresh() {
        let s = readSensor()
        if s != sensor { sensor = s }
    }

    var primary: (label: String, choice: Choice, enabled: Bool) {
        switch selected {
        case .touchID where current == .touchID: return ("Done", .close, true)
        case .touchID: return ("Use Touch ID", .touchID, sensor == 0)
        case .phone where current == .phone: return ("Pair another phone", .pairPhone, true)
        case .phone: return ("Use \(phone.noun)", phone == .none ? .pairPhone : .pairedPhone, true)
        }
    }

    var note: String {
        guard selected == .touchID else {
            return current == .phone ? "Pairing another phone disconnects the current one." : "You need Unseal on your phone, on the same Wi\u{2011}Fi as this Mac."
        }
        switch sensor {
        case 0: return "Nothing else is needed. You can switch to your phone later in the Unseal menu."
        case 1: return "No Touch ID here right now. Connect a Magic Keyboard with Touch ID, or use your phone."
        case 2: return "Add a fingerprint in System Settings \u{2192} Touch ID & Password first."
        default: return "Touch ID is unavailable right now. Open the lid or unlock the Mac with your password, then try again."
        }
    }
}

private struct Card: View {
    var symbol: String
    var title: String
    var detail: String
    var selected: Bool
    var current: Bool
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: symbol).font(.system(size: 25)).foregroundStyle(selected ? accent : .secondary).frame(width: 32)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(title).font(.system(size: 14, weight: .semibold))
                        if current { Text("In use").font(.system(size: 10, weight: .medium)).foregroundStyle(.secondary).padding(.horizontal, 6).padding(.vertical, 1).background(Capsule().fill(.primary.opacity(0.08))) }
                    }
                    Text(detail).font(.system(size: 12)).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14).frame(height: 64)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(selected ? accent.opacity(0.1) : .primary.opacity(0.045)))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(selected ? accent : .clear, lineWidth: 2))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct ChooseMethod: View {
    @ObservedObject var model: ChooseMethodModel
    /// Fixed animation time, for rendering single frames.
    var frozen: Double?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let sensorTimer = Timer.publish(every: 1.5, on: .main, in: .common).autoconnect()

    var body: some View {
        VStack(spacing: 0) {
            Text("How do you want to unlock Bitwarden?").font(.system(size: 20, weight: .semibold))
            stage.padding(.top, 16)
            HStack(spacing: 12) {
                Card(symbol: "touchid", title: "Touch ID", detail: "Touch your keyboard", selected: model.selected == .touchID, current: model.current == .touchID) { select(.touchID) }
                Card(symbol: "iphone", title: model.phone == .none ? "Phone" : model.phone.noun, detail: "Swipe and \(model.phone.biometrics)", selected: model.selected == .phone, current: model.current == .phone) { select(.phone) }
            }
            .padding(.top, 16)
            Text(model.note).font(.system(size: 12)).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .frame(height: 34, alignment: .top).frame(maxWidth: .infinity).padding(.top, 12)
            HStack {
                Button(model.current == nil ? "Later" : "Cancel") { model.choose(.close) }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(model.primary.label) { model.choose(model.primary.choice) }.buttonStyle(.borderedProminent).disabled(!model.primary.enabled)
            }
            .controlSize(.large).padding(.top, 10)
        }
        .padding(24).frame(width: 520)
        .onReceive(sensorTimer) { _ in model.refresh() }
    }

    private func select(_ m: Method) {
        withAnimation(.easeOut(duration: 0.2)) { model.selected = m }
    }

    private var stage: some View {
        Group {
            if let frozen {
                Scene(method: model.selected, phone: model.phone, time: frozen)
            } else if reduceMotion {
                Scene(method: model.selected, phone: model.phone, time: Scene.still(model.selected))
            } else {
                TimelineView(.animation) { context in
                    Scene(method: model.selected, phone: model.phone, time: max(0, context.date.timeIntervalSince(model.started)).truncatingRemainder(dividingBy: Scene.length(model.selected)))
                }
            }
        }
        .frame(width: 472, height: 224)
        .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(accent.opacity(0.07)))
    }
}

// MARK: - C ABI

private func method(_ raw: Int32) -> Method? { raw == 1 ? .touchID : raw == 2 ? .phone : nil }

/// Returns a retained NSView sized to fit. `current`: 0 nothing chosen, 1 Touch ID, 2 phone. `phone`: see `PairedPhone`.
@_cdecl("unseal_choose_method_view") @MainActor
public func unseal_choose_method_view(_ current: Int32, _ phone: Int32, _ sensor: @escaping @convention(c) () -> Int32, _ choose: @escaping @convention(c) (Int32) -> Void) -> UnsafeMutableRawPointer {
    let model = ChooseMethodModel(current: method(current), phone: PairedPhone(rawValue: phone) ?? .other, readSensor: { sensor() }, choose: { choose($0.rawValue) })
    let view = NSHostingView(rootView: ChooseMethod(model: model))
    view.frame.size = view.fittingSize
    return Unmanaged.passRetained(view).toOpaque()
}
