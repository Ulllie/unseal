import Foundation

public enum SessionEvent: Sendable {
    case pending([UnlockRequest])
    case result(rid: Data, status: String)
    case closed(UnsealError?)
}

/// A session with one paired Mac. Keeps nothing on disk.
public actor DesktopSession {
    private let record: PairingRecord
    private let backend: ProtoBackend
    private var channel: SecureChannel?
    private var readTask: Task<Void, Never>?
    private var pollTask: Task<Void, Never>?
    private var requests: [Data: UnlockRequest] = [:]
    private var continuation: AsyncStream<SessionEvent>.Continuation?
    public nonisolated let events: AsyncStream<SessionEvent>

    public init(record: PairingRecord, backend: ProtoBackend) {
        self.record = record; self.backend = backend
        var c: AsyncStream<SessionEvent>.Continuation!
        events = AsyncStream { c = $0 }
        continuation = c
    }

    public func open(transport: FrameTransport, appVersion: String = "0.1") async throws {
        do {
            let ch = try await SecureChannel.handshake(transport: transport, backend: backend, context: .session,
                                                      psk: record.pskLT, localPriv: record.pStaticPriv, remotePub: record.desktopStaticPub)
            channel = ch
            try await ch.send(.hello(app: appVersion))
            let ack = try await withTimeout(3, "hello") { try await ch.receive() }
            guard case .helloAck = ack else { throw UnsealError.protocolViolation("expected hello_ack") }
            try await ch.send(.getPending)
        } catch {
            transport.close()
            continuation?.yield(.closed(error as? UnsealError)); continuation?.finish()
            throw error
        }
        let ch = channel!
        readTask = Task { [weak self] in
            do {
                while !Task.isCancelled {
                    let m = try await ch.receive()
                    await self?.handle(m)
                }
            } catch {
                await self?.finish(error as? UnsealError ?? .connectionClosed)
            }
        }
        // The Mac closes an idle session after 30 s: a poll every 10 s keeps it alive until a request arrives.
        pollTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 10_000_000_000)
                await self?.poll()
            }
        }
    }

    private func poll() async { try? await channel?.send(.getPending) }

    private func handle(_ m: DesktopMessage) {
        switch m {
        case .pending(let all):
            var reqs: [UnlockRequest] = []
            for r in all.prefix(20) where !reqs.contains(where: { $0.rid == r.rid }) { reqs.append(r.cleaned()) }
            requests = Dictionary(uniqueKeysWithValues: reqs.map { ($0.rid, $0) })
            continuation?.yield(.pending(reqs))
        case .result(let rid, let st):
            requests[rid] = nil
            continuation?.yield(.result(rid: rid, status: st))
        case .helloAck, .pairAccept, .pairReject, .error: break
        }
    }

    private func finish(_ e: UnsealError?) {
        continuation?.yield(.closed(e)); continuation?.finish(); continuation = nil
        pollTask?.cancel(); readTask?.cancel()
    }

    /// Approve: biometrics → ECDH in the Secure Enclave → HKDF (in unseal-proto) → approve. Z_p and the share are wiped.
    /// `onConfirmed`: biometrics have passed and the share is about to leave. If it throws, nothing is sent.
    public func approve(_ req: UnlockRequest, provider: UnlockKeyProvider, onConfirmed: @Sendable () async throws -> Void = {}) async throws {
        guard let ch = channel else { throw UnsealError.connectionClosed }
        let reason = "Разблокировать «\(req.account)» в \(req.browser) на \(req.desktop)"
        var zp = try await provider.sharedSecret(blob: record.unlockKeyBlob, peerPublicKey: req.ePub, reason: reason)
        defer { zp.wipe() }
        var share = try backend.phoneShare(zp: zp, slotId: req.slotId, desktopId: record.desktopId,
                                           phoneId: record.phoneId, unlockPub: record.unlockPub, ePub: req.ePub)
        defer { share.wipe() }
        try await onConfirmed()
        try await ch.send(.approve(rid: req.rid, share: share))
    }

    public func deny(_ req: UnlockRequest) async throws {
        try await channel?.send(.deny(rid: req.rid))
    }

    /// Unpair started by the phone. Delivery errors are ignored: the local record is deleted anyway.
    public func unpair() async {
        try? await channel?.send(.unpair)
    }

    public func close() {
        finish(nil)
        channel?.close()
    }
}
