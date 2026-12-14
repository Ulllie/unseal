import Foundation

public typealias TransportFactory = @Sendable (_ endpointHint: ConnectTarget) async throws -> FrameTransport

public enum ConnectTarget: Sendable {
    case address(host: String, port: UInt16)
    case bonjour(Data) // reserved (Discovery passes its NWEndpoint separately)
}

/// Two-step pairing: `start` → show the SAS → `confirm` (→ record) or `cancel`.
public actor PairingSession {
    public enum State: Sendable, Equatable { case idle, connecting, awaitingUserCode(sas: String), waitingForMac, done, failed }

    private let backend: ProtoBackend
    private let provider: UnlockKeyProvider
    private let store: PairingStore
    private let connect: @Sendable (PairingInvite) async throws -> FrameTransport
    private let phoneName: String
    private let appVersion: String
    private let now: @Sendable () -> UInt64

    /// What is already stored for the Mac in this QR code. The new record will replace it.
    public enum Known: Sendable, Equatable {
        case no
        case sameKey(name: String)
        /// Same identifier, different key: either Unseal was set up again on the Mac, or it is someone else's computer.
        case otherKey(name: String)
    }

    public private(set) var state: State = .idle
    public private(set) var known: Known = .no
    private var channel: SecureChannel?
    private var rawTransport: FrameTransport?
    private var invite: PairingInvite?
    private var pStatic: (priv: Data, pub: Data)?
    private var unlockKey: (blob: Data, publicKey: Data)?
    private var phoneId = Data()

    /// `connect` must try the addresses from the QR code, then mDNS (see `Connector`).
    public init(backend: ProtoBackend, provider: UnlockKeyProvider, store: PairingStore, phoneName: String,
                appVersion: String = "0.1", now: @escaping @Sendable () -> UInt64 = { UInt64(Date().timeIntervalSince1970) },
                connect: @escaping @Sendable (PairingInvite) async throws -> FrameTransport) {
        self.backend = backend; self.provider = provider; self.store = store; self.phoneName = phoneName
        self.appVersion = appVersion; self.now = now; self.connect = connect
    }

    /// Returns the SAS "123 456". The user compares it with the Mac.
    public func start(uri: String) async throws -> String {
        do {
            let inv = try backend.parseInvite(uri)
            guard inv.desktopId.count == 16, inv.desktopStaticPub.count == 32, inv.pskQR.count == 32 else { throw UnsealError.qrMalformed }
            guard now() < inv.expiresAt else { throw UnsealError.qrExpired }
            invite = inv
            state = .connecting
            if let old = try store.all().first(where: { $0.desktopId == inv.desktopId }) {
                known = old.desktopStaticPub == inv.desktopStaticPub ? .sameKey(name: old.desktopName) : .otherKey(name: old.desktopName)
            }
            // Every pairing gets new keys, also when the same Mac is paired again.
            let ps = try backend.generateStaticKeypair()
            pStatic = ps
            let uk = try provider.createKey()
            unlockKey = uk
            phoneId = Data((0..<16).map { _ in UInt8.random(in: 0...255) })

            let tr = try await connect(inv)
            rawTransport = tr
            let ch = try await SecureChannel.handshake(transport: tr, backend: backend, context: .pair,
                                                      psk: inv.pskQR, localPriv: ps.priv, remotePub: inv.desktopStaticPub)
            channel = ch
            try await ch.send(.hello(app: appVersion))
            guard case .helloAck = try await ch.receive() else { throw UnsealError.protocolViolation("expected hello_ack") }
            try await ch.send(.pairReq(phoneId: phoneId, name: phoneName, pUnlock: uk.publicKey))
            let sas = try backend.sas(handshakeHash: ch.handshakeHash)
            state = .awaitingUserCode(sas: sas)
            return sas
        } catch {
            fail()
            throw error
        }
    }

    /// The user confirmed that the codes match. Waits for the confirmation on the Mac and saves the record.
    public func confirm(macTimeout: Double = 120) async throws -> PairingRecord {
        guard let ch = channel, let inv = invite, let ps = pStatic, let uk = unlockKey else { throw UnsealError.protocolViolation("not started") }
        do {
            try await ch.send(.pairConfirm)
            state = .waitingForMac
            let msg = try await withTimeout(macTimeout, "ожидание подтверждения на Mac") { try await ch.receive() }
            switch msg {
            case .pairAccept(let acc):
                guard acc.desktopId == inv.desktopId else { throw UnsealError.protocolViolation("desktop_id mismatch") }
                let rec = PairingRecord(desktopId: inv.desktopId, desktopName: cleanText(acc.name.isEmpty ? inv.desktopName : acc.name, max: 60, fallback: "Mac"),
                                        desktopStaticPub: inv.desktopStaticPub, phoneId: phoneId,
                                        pStaticPriv: ps.priv, pStaticPub: ps.pub,
                                        unlockKeyBlob: uk.blob, unlockPub: uk.publicKey,
                                        pskLT: acc.pskLT, kDisc: acc.kDisc, pairedAt: Date(),
                                        softwareKey: !provider.isHardwareBacked)
                try store.save(rec)
                state = .done
                clearSecrets()
                ch.close()
                return rec
            case .pairReject(let r): throw UnsealError.pairRejected(r)
            default: throw UnsealError.protocolViolation("expected pair_accept")
            }
        } catch {
            fail(); throw error
        }
    }

    public func cancel() async {
        try? await channel?.send(.pairCancel)
        fail()
    }

    private func fail() {
        if state != .done { state = .failed }
        clearSecrets()
        channel?.close(); channel = nil
        rawTransport?.close(); rawTransport = nil
    }

    private func clearSecrets() {
        pStatic?.priv.wipe(); pStatic = nil
        unlockKey?.blob.wipe(); unlockKey = nil
        // The secret copy in `invite` (psk_qr) goes too.
        invite?.pskQR.wipe()
    }
}
