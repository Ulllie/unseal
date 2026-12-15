import Foundation
#if canImport(UIKit)
import UIKit
#endif

public struct PendingItem: Identifiable, Equatable {
    public var id: Data { request.rid }
    public var desktopId: Data
    public var request: UnlockRequest
}

/// State of the whole app. Requests live only here, in memory. The interface shows snapshots of it and sends
/// commands back; whether a command is allowed right now is decided here, never by the interface.
@MainActor
public final class AppController {
    /// Called once on the main queue after any number of changes made in one go.
    public var onChange: (() -> Void)?
    private var changePending = false

    public private(set) var records: [PairingRecord] = [] { didSet { changed() } }
    public private(set) var pending: [PendingItem] = [] { didSet { changed() } }
    public private(set) var status: String = "" { didSet { changed() } }
    public private(set) var fatal: String? { didSet { changed() } }
    public var banner: String? { didSet { changed() } }
    /// The Mac (desktopId) whose error calls for pairing again.
    public var repairSuggested: Data? { didSet { changed() } }

    /// What the main screen shows now (one request at a time).
    public enum Flow: Equatable {
        case idle
        case requested(PendingItem)
        /// System biometrics are running (iOS draws Face ID on top).
        case authenticating(PendingItem)
        /// The share is sent, waiting for `result` from the Mac.
        case sending(PendingItem)
        /// The Mac answered `ok`.
        case success(PendingItem)
        case failure(FlowFailure)

        public var item: PendingItem? {
            switch self {
            case .requested(let i), .authenticating(let i), .sending(let i), .success(let i): return i
            case .failure(let f): return f.retry
            case .idle: return nil
            }
        }
    }
    public struct FlowFailure: Equatable {
        public var title: String
        public var message: String
        /// The request that can be retried (if it is still live).
        public var retry: PendingItem?
    }
    public private(set) var flow: Flow = .idle { didSet { changed() } }
    /// Macs with an open session.
    public private(set) var online: Set<Data> = [] { didSet { changed() } }
    /// Counters that trigger animations and haptics.
    public private(set) var successCount = 0 { didSet { changed() } }
    public private(set) var failureCount = 0 { didSet { changed() } }
    public private(set) var requestCount = 0 { didSet { changed() } }
    private var flowTask: Task<Void, Never>?
    private var approval: Task<Void, Never>?
    /// Confirming is enabled a moment after a new request appears: a touch that began on the previous
    /// screen must not confirm another request.
    public private(set) var armed = false { didSet { changed() } }
    private var armTask: Task<Void, Never>?
    private var shownRequest: Data?
    /// How many times in a row the key of a record has failed (per Mac).
    private var keyFailures: [Data: Int] = [:]

    // Pairing
    public enum PairUI: Equatable { case idle, connecting, sas(String, PairingSession.Known), waitingMac, failed(String) }
    public var pairUI: PairUI = .idle { didSet { changed() } }
    private var pairing: PairingSession?

    private let backend: ProtoBackend
    private let store: PairingStore
    private var provider: UnlockKeyProvider?
    private var monitor: RequestsMonitor?
    private var monitorTask: Task<Void, Never>?

    // Replaced by the tests, which have neither a network nor biometrics.
    var makeMonitor: (ProtoBackend, [PairingRecord]) -> RequestsMonitor = { RequestsMonitor(backend: $0, records: $1) }
    var providerFor: (PairingRecord) throws -> UnlockKeyProvider = UnlockKeyProviders.provider(for:)
    var connectForPairing: @Sendable (PairingInvite, ProtoBackend) async throws -> FrameTransport = { try await Connector.connectForPairing($0, backend: $1) }

    public init(backend: ProtoBackend, store: PairingStore, makeProvider: () throws -> UnlockKeyProvider = UnlockKeyProviders.makeDefault) {
        self.backend = backend; self.store = store
        do { provider = try makeProvider() }
        catch { fatal = (error as? UnsealError)?.errorDescription ?? "\(error)" }
        reload()
    }

    private func changed() {
        guard !changePending else { return }
        changePending = true
        DispatchQueue.main.async { [weak self] in
            self?.changePending = false
            self?.onChange?()
        }
    }

    public func reload() { records = (try? store.all()) ?? [] }

    // MARK: monitoring (only while the app is on screen)

    public func startMonitoring() {
        guard fatal == nil, monitor == nil, !records.isEmpty else { return }
        let m = makeMonitor(backend, records)
        monitor = m
        status = "Ищу Mac в сети…"
        monitorTask = Task { [weak self] in
            await m.start()
            for await ev in m.events { await self?.handle(ev) }
        }
    }

    public func stopMonitoring() {
        let m = monitor; monitor = nil
        monitorTask?.cancel(); monitorTask = nil
        pending = []                     // requests do not outlive the screen
        status = ""
        online = []
        flowTask?.cancel(); flowTask = nil
        approval?.cancel(); approval = nil
        flow = .idle
        if let m { Task { await m.stop() } }
    }

    private func name(_ id: Data) -> String { records.first { $0.desktopId == id }?.desktopName ?? "Mac" }

    func handle(_ ev: MonitorEvent) {
        switch ev {
        case .desktopFound(let id): status = "Подключаюсь к \(name(id))…"
        case .requests(let id, let reqs):
            online.insert(id)
            let before = Set(pending.map(\.id))
            pending.removeAll { $0.desktopId == id }
            pending += reqs.map { PendingItem(desktopId: id, request: $0) }
            if pending.contains(where: { !before.contains($0.id) }) { requestCount += 1 }
            status = ""
            if case .authenticating(let cur) = flow, cur.desktopId == id, !pending.contains(where: { $0.id == cur.id }) {
                // Withdrawn while Face ID was on screen: nothing is left to approve.
                fail(Self.resultTitle(ResultStatus.cancelled.rawValue), Self.resultMessage(ResultStatus.cancelled.rawValue, mac: name(id)), retry: nil)
            } else {
                syncFlow()
            }
        case .result(let id, let rid, let st):
            pending.removeAll { $0.request.rid == rid }
            guard let cur = inFlight, cur.request.rid == rid else { syncFlow(); return }
            if st == ResultStatus.ok.rawValue, case .sending = flow {
                flow = .success(cur); successCount += 1
                settle(after: .milliseconds(2400))
            } else {
                // `ok` before the share has left is no success either.
                if st == ResultStatus.decryptFailed.rawValue { repairSuggested = id }
                fail(Self.resultTitle(st), Self.resultMessage(st, mac: name(id)), retry: nil)
            }
        case .sessionClosed(let id, let err):
            pending.removeAll { $0.desktopId == id }
            online.remove(id)
            if let err, err.suggestsRepairing { repairSuggested = id }
            if let cur = inFlight, cur.desktopId == id {
                fail("Связь с Mac прервалась", err?.errorDescription ?? "Mac закрыл соединение до ответа.", retry: nil)
            } else {
                if let err, err.suggestsRepairing {
                    fail("Нужно сопряжение заново", err.errorDescription ?? "", retry: nil)
                } else if let err, err != .connectionClosed {
                    status = err.errorDescription ?? ""   // quiet: an ordinary network drop must not alarm
                }
                syncFlow()
            }
        }
    }

    // MARK: main screen

    /// The request that biometrics are running for or that waits for the Mac.
    private var inFlight: PendingItem? {
        switch flow {
        case .authenticating(let cur), .sending(let cur): return cur
        default: return nil
        }
    }

    private var busy: Bool {
        switch flow {
        case .authenticating, .sending, .success, .failure: return true
        case .idle, .requested: return false
        }
    }

    private func live(_ item: PendingItem) -> Bool {
        pending.contains { $0.id == item.id } && item.request.remainingSeconds() > 0
    }

    /// Work out idle/requested from the list of requests. Leaves the busy states alone.
    private func syncFlow() {
        guard !busy else { return }
        // The request on screen stays while it is live, even if another Mac sends its own.
        if case .requested(let cur) = flow, live(cur) { return }
        guard let first = pending.first(where: { $0.request.remainingSeconds() > 0 }) else {
            flowTask?.cancel(); flowTask = nil
            flow = .idle; return
        }
        flow = .requested(first)
        arm(first)
        flowTask?.cancel()
        let left = first.request.remaining()
        flowTask = Task { [weak self] in
            try? await Task.sleep(for: left + .milliseconds(150))
            guard !Task.isCancelled, let self else { return }
            self.pending.removeAll { $0.id == first.id }
            self.syncFlow()
        }
    }

    private func arm(_ item: PendingItem) {
        guard shownRequest != item.id else { return }   // back to the same request
        shownRequest = item.id
        armed = false
        armTask?.cancel()
        armTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(600))
            if !Task.isCancelled { self?.armed = true }
        }
    }

    private func settle(after d: Duration) {
        flowTask?.cancel()
        flowTask = Task { [weak self] in
            try? await Task.sleep(for: d)
            guard !Task.isCancelled, let self else { return }
            self.flow = .idle
            self.syncFlow()
        }
    }

    /// Also takes Face ID off the screen.
    private func fail(_ title: String, _ message: String, retry: PendingItem?) {
        flowTask?.cancel(); flowTask = nil
        approval?.cancel(); approval = nil
        flow = .failure(FlowFailure(title: title, message: message, retry: retry))
        failureCount += 1
    }

    /// Whether the request can be retried from the error screen.
    public var canRetry: Bool {
        if case .failure(let f) = flow, let item = f.retry { return live(item) }
        return false
    }

    public func retry() {
        guard canRetry, case .failure(let f) = flow, let item = f.retry else { return }
        approve(item)
    }

    public func dismissFailure() {
        guard case .failure = flow else { return }
        flow = .idle
        syncFlow()
    }

    static func resultTitle(_ st: String) -> String {
        switch st {
        case ResultStatus.expired.rawValue: return "Запрос истёк"
        case ResultStatus.cancelled.rawValue: return "Запрос отменён"
        default: return "Не удалось разблокировать"
        }
    }

    static func resultMessage(_ st: String, mac: String) -> String {
        switch st {
        case ResultStatus.expired.rawValue: return "Повторите разблокировку в браузере на \(mac)."
        case ResultStatus.cancelled.rawValue: return "Браузер на \(mac) больше не ждёт разблокировку."
        case ResultStatus.unknown.rawValue: return "\(mac) не знает этот запрос."
        case ResultStatus.decryptFailed.rawValue: return "\(mac) не смог расшифровать ключ. Удалите сопряжение и добавьте Mac заново."
        default: return "\(mac) ответил: \(st)"
        }
    }

    /// The request with this id, if it is the one on screen.
    public func shown(id: Data) -> PendingItem? { flow.item?.id == id ? flow.item : nil }

    public func approve(_ item: PendingItem) {
        guard provider != nil, let rec = records.first(where: { $0.desktopId == item.desktopId }) else { return }
        switch flow {
        case .requested(let cur): guard cur.id == item.id, armed else { return }
        case .failure(let f): guard f.retry?.id == item.id else { return }
        default: return
        }
        flowTask?.cancel()
        flow = .authenticating(item)
        // Face ID may take its time. An expired request must not be left on the panel of the system.
        let left = item.request.remaining()
        flowTask = Task { [weak self] in
            try? await Task.sleep(for: left)
            guard !Task.isCancelled, let self else { return }
            self.fail(Self.resultTitle(ResultStatus.expired.rawValue),
                      Self.resultMessage(ResultStatus.expired.rawValue, mac: self.name(item.desktopId)), retry: nil)
        }
        approval = Task {
            do {
                guard let s = await monitor?.session(for: item.desktopId) else { throw UnsealError.connectionClosed }
                let p = try providerFor(rec)
                try await s.approve(item.request, provider: p) { try await self.confirmed(item) }
            } catch let e as UnsealError {
                guard !Task.isCancelled, inFlight?.id == item.id else { return }
                if e == .biometryCancelled { flow = .idle; syncFlow(); return }   // back to the request
                if e == .unlockKeyInvalidated {
                    // One failure is no reason to pair again: the system has temporary faults too.
                    keyFailures[item.desktopId, default: 0] += 1
                    if keyFailures[item.desktopId, default: 0] < 2 {
                        fail("Не удалось разблокировать", "Ключ на iPhone не ответил. Попробуйте ещё раз.", retry: item)
                        return
                    }
                }
                if e.suggestsRepairing { repairSuggested = item.desktopId }
                fail("Не удалось разблокировать", e.errorDescription ?? "", retry: e.suggestsRepairing ? nil : item)
            } catch {
                guard !Task.isCancelled, inFlight?.id == item.id else { return }
                fail("Не удалось разблокировать", "\(error)", retry: item)
            }
        }
    }

    /// Face ID has passed and the share is about to leave. Throws if the request has gone meanwhile.
    /// The state changes before the share is sent: the Mac may answer sooner than the sending returns.
    private func confirmed(_ item: PendingItem) throws {
        guard !Task.isCancelled, case .authenticating(let cur) = flow, cur.id == item.id else { throw CancellationError() }
        keyFailures[item.desktopId] = nil
        flow = .sending(item)
        flowTask?.cancel()
        flowTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(10))
            guard !Task.isCancelled, let self, case .sending(let c) = self.flow, c.id == item.id else { return }
            self.fail("Mac не ответил", "Ключ отправлен, но ответа нет. Проверьте браузер на Mac.", retry: nil)
        }
    }

    public func deny(_ item: PendingItem) {
        pending.removeAll { $0.id == item.id }
        if case .requested(let cur) = flow, cur.id == item.id { flow = .idle }
        syncFlow()
        Task { if let s = await monitor?.session(for: item.desktopId) { try? await s.deny(item.request) } }
    }

    // MARK: pairing

    /// Ignored while another pairing is running. One that has failed or was cancelled does not count.
    public func beginPairing(uri: String) {
        guard let provider, pairing == nil else { return }
        pairUI = .connecting
        let b = backend, connect = connectForPairing
        let ps = PairingSession(backend: b, provider: provider, store: store, phoneName: Self.deviceName) { inv in
            try await connect(inv, b)
        }
        pairing = ps
        Task {
            do {
                let sas = try await ps.start(uri: uri)
                let known = await ps.known
                guard pairing === ps else { await ps.cancel(); return }   // cancelled while connecting
                pairUI = .sas(sas, known)
            }
            catch { pairingFailed(ps, error) }
        }
    }

    /// A pairing that was cancelled has nothing more to say: another one may be on screen.
    private func pairingFailed(_ ps: PairingSession, _ error: Error) {
        guard pairing === ps else { return }
        pairing = nil
        pairUI = .failed((error as? UnsealError)?.errorDescription ?? "\(error)")
    }

    public func confirmCodes() {
        guard let ps = pairing, case .sas = pairUI else { return }
        pairUI = .waitingMac
        Task {
            do {
                _ = try await ps.confirm(); reload(); banner = "Mac добавлен"
                if pairing === ps { pairUI = .idle; pairing = nil }
                repairSuggested = nil; keyFailures = [:]
                stopMonitoring(); startMonitoring()      // listen to the new Mac too
            }
            catch { pairingFailed(ps, error) }
        }
    }

    public func cancelPairing() {
        let ps = pairing; pairing = nil; pairUI = .idle
        Task { await ps?.cancel() }
    }

    // MARK: removal

    /// Unpair (if the Mac is reachable) and delete the record with its keys. The Secure Enclave blob goes with it.
    public func remove(_ rec: PairingRecord) {
        Task {
            if let s = await monitor?.session(for: rec.desktopId) { await s.unpair() }
            do { try store.delete(desktopId: rec.desktopId) }
            catch { banner = (error as? UnsealError)?.errorDescription ?? "\(error)" }
            if repairSuggested == rec.desktopId { repairSuggested = nil }
            reload()
            if monitor != nil { stopMonitoring(); startMonitoring() }
        }
    }

    static var deviceName: String {
        #if canImport(UIKit)
        return UIDevice.current.name
        #else
        return Host.current().localizedName ?? "Phone"
        #endif
    }
}
