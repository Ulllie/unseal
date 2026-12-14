import Foundation
import Network

public enum MonitorEvent: Sendable {
    case requests(desktopId: Data, [UnlockRequest])
    case result(desktopId: Data, rid: Data, status: String)
    case sessionClosed(desktopId: Data, UnsealError?)
    case desktopFound(desktopId: Data)
}

/// While the app is on screen: finds Macs over mDNS, opens sessions, collects requests.
public actor RequestsMonitor {
    private let backend: ProtoBackend
    private let records: [PairingRecord]
    private let discovery = Discovery()
    private let connect: @Sendable (NWEndpoint) async throws -> FrameTransport
    /// The confirmed session with each Mac and the name of the advertisement it was opened from.
    private var sessions: [Data: (name: String, session: DesktopSession)] = [:]
    /// Advertisements being connected to. Anyone on the network who has heard the tag of a Mac can advertise it,
    /// so several are tried at once: a false one must not delay the real one.
    private var connecting: [Data: Set<String>] = [:]
    static let maxAttempts = 8
    /// How long a replaced session lives: the answer to a request already on screen may still arrive on it.
    private static let grace: Duration = .seconds(60)
    private var task: Task<Void, Never>?
    private var out: AsyncStream<MonitorEvent>.Continuation?
    public nonisolated let events: AsyncStream<MonitorEvent>

    public init(backend: ProtoBackend, records: [PairingRecord]) {
        self.init(backend: backend, records: records) { ep in
            let t = TCPFrameTransport(endpoint: ep)
            try await t.connect()
            return t
        }
    }

    init(backend: ProtoBackend, records: [PairingRecord], connect: @escaping @Sendable (NWEndpoint) async throws -> FrameTransport) {
        self.backend = backend; self.records = records; self.connect = connect
        var c: AsyncStream<MonitorEvent>.Continuation!
        events = AsyncStream { c = $0 }
        out = c
    }

    public func session(for desktopId: Data) -> DesktopSession? { sessions[desktopId]?.session }

    public func start() {
        guard task == nil, !records.isEmpty else { return }
        let stream = discovery.start()
        task = Task { [weak self] in
            for await svc in stream {
                guard let self else { return }
                Task { await self.consider(svc) }
            }
        }
    }

    func consider(_ svc: DiscoveredService) async {
        guard out != nil, let tag = svc.txt["t"] else { return }
        let nowSec = UInt64(Date().timeIntervalSince1970)
        guard let rec = records.first(where: { backend.matchesSessionTag(kDisc: $0.kDisc, tagHex: tag, unixSeconds: nowSec) }) else { return }
        let id = rec.desktopId
        guard sessions[id]?.name != svc.name, !connecting[id, default: []].contains(svc.name),
              connecting[id, default: []].count < Self.maxAttempts else { return }
        connecting[id, default: []].insert(svc.name)
        if sessions[id] == nil { out?.yield(.desktopFound(desktopId: id)) }
        let s = DesktopSession(record: rec, backend: backend)
        do {
            try await s.open(transport: try await connect(svc.endpoint))
        } catch {
            connecting[id]?.remove(svc.name)
            // Nothing to report while there is a session or another attempt.
            if sessions[id] == nil, connecting[id, default: []].isEmpty {
                out?.yield(.sessionClosed(desktopId: id, error as? UnsealError))
            }
            return
        }
        connecting[id]?.remove(svc.name)
        guard out != nil else { await s.close(); return }   // stopped while connecting
        let old = sessions[id]?.session
        sessions[id] = (svc.name, s)
        Task { [weak self] in
            for await ev in s.events { await self?.handle(ev, of: s, id) }
        }
        if let old {
            retired.append(old)
            Task { [weak self] in
                try? await Task.sleep(for: Self.grace)
                await self?.retire(old)
            }
        }
    }

    private var retired: [DesktopSession] = []
    private func retire(_ s: DesktopSession) async {
        retired.removeAll { $0 === s }
        await s.close()
    }

    /// Requests are shown from the current session only; results are accepted from a replaced one too.
    private func handle(_ ev: SessionEvent, of s: DesktopSession, _ id: Data) {
        let current = sessions[id]?.session === s
        switch ev {
        case .result(let rid, let st): out?.yield(.result(desktopId: id, rid: rid, status: st))
        case .pending(let r) where current: out?.yield(.requests(desktopId: id, r))
        case .closed(let e) where current:
            sessions[id] = nil
            out?.yield(.sessionClosed(desktopId: id, e))
        default: break
        }
    }

    public func stop() async {
        task?.cancel(); task = nil
        discovery.stop()
        out?.finish(); out = nil
        let all = sessions.values.map(\.session) + retired
        sessions = [:]; retired = []
        for s in all { await s.close() }
    }
}
