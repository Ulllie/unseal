import Foundation

/// The Noise channel: handshake plus CBOR messages on top of `FrameTransport`.
public final class SecureChannel: @unchecked Sendable {
    let transport: FrameTransport
    let backend: ProtoBackend
    private let noise: NoiseTransportState
    public let handshakeHash: Data

    init(transport: FrameTransport, backend: ProtoBackend, noise: NoiseTransportState, handshakeHash: Data) {
        self.transport = transport; self.backend = backend; self.noise = noise; self.handshakeHash = handshakeHash
    }

    public enum HandshakeFailureKind { case pairing, session }

    /// IKpsk2 initiator handshake (2 frames). 3 s timeout.
    public static func handshake(transport: FrameTransport, backend: ProtoBackend, context: NoiseContext,
                                 psk: Data, localPriv: Data, remotePub: Data) async throws -> SecureChannel {
        let hs: NoiseInitiator
        do { hs = try backend.newInitiator(context: context, psk: psk, localPriv: localPriv, remotePub: remotePub) }
        catch { throw UnsealError.backend("\(error)") }
        let msg1 = try hs.writeMessage()
        try await transport.send(msg1)
        let msg2: Data
        do { msg2 = try await withTimeout(3, "handshake") { try await transport.receive() } }
        catch {
            // Until the handshake ends the peer is nobody: in a session any failure only means "not a confirmed Mac".
            transport.close()
            if context == .session { throw UnsealError.macUnconfirmed }
            throw error as? UnsealError == .connectionClosed ? UnsealError.handshakeFailed : error
        }
        // The IKpsk2 reply is exactly 48 bytes; anything shorter is an unencrypted refusal (a hint only, nothing is deleted).
        if msg2.count < 48 {
            transport.close()
            if let code = backend.decodePreHandshakeError(msg2) { throw mapPreHandshake(code, context) }
            throw context == .session ? UnsealError.macUnconfirmed : UnsealError.handshakeFailed
        }
        do { try hs.readMessage(msg2) } catch {
            transport.close()
            throw context == .session ? UnsealError.macUnconfirmed : UnsealError.handshakeFailed
        }
        guard hs.isFinished else { throw UnsealError.handshakeFailed }
        let (t, h) = try hs.finish()
        return SecureChannel(transport: transport, backend: backend, noise: t, handshakeHash: h)
    }

    public func send(_ m: PhoneMessage) async throws {
        let plain = try backend.encode(m)
        try await transport.send(try noise.encrypt(plain))
    }

    public func receive() async throws -> DesktopMessage {
        let frame = try await transport.receive()
        let plain: Data
        do { plain = try noise.decrypt(frame) } catch { throw UnsealError.protocolViolation("decrypt") }
        let m = try backend.decode(plain)
        if case .error(let code) = m { throw Self.mapDesktopError(code) }
        return m
    }

    static func mapDesktopError(_ code: String) -> UnsealError {
        switch code {
        case "unknown_phone", "unpaired", "not_paired": return .macForgotPhone
        default: return .desktopError(code)
        }
    }

    public func close() { transport.close() }
}

/// The refusal is not encrypted: never trusted in a session; while pairing it only refines the text.
func mapPreHandshake(_ code: String, _ ctx: NoiseContext) -> UnsealError {
    if ctx == .session { return .macUnconfirmed }
    switch code {
    case "unknown_phone": return .handshakeFailed
    case "pair_expired": return .qrExpired
    case "pair_used": return .pairRejected("used")
    default: return .desktopError(code)
    }
}
