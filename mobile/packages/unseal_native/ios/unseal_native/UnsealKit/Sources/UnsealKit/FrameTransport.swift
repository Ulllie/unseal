import Foundation
import Network

/// Frame transport: one frame is one Noise packet.
public protocol FrameTransport: AnyObject, Sendable {
    func send(_ frame: Data) async throws
    /// Throws `.connectionClosed` on EOF.
    func receive() async throws -> Data
    func close()
}

public enum Framing {
    public static func encode(_ frame: Data) throws -> Data {
        guard frame.count <= 65_535 else { throw UnsealError.protocolViolation("frame too large") }
        var d = Data([UInt8(frame.count >> 8), UInt8(frame.count & 0xff)])
        d.append(frame)
        return d
    }
}

/// TCP with u16 BE framing on top of NWConnection.
public final class TCPFrameTransport: FrameTransport, @unchecked Sendable {
    private let conn: NWConnection
    private let queue = DispatchQueue(label: "unseal.tcp")

    public init(endpoint: NWEndpoint) {
        let params = NWParameters.tcp
        if let tcp = params.defaultProtocolStack.transportProtocol as? NWProtocolTCP.Options {
            tcp.noDelay = true
            tcp.connectionTimeout = 3
        }
        conn = NWConnection(to: endpoint, using: params)
    }

    public convenience init(host: String, port: UInt16) throws {
        guard let p = NWEndpoint.Port(rawValue: port) else { throw UnsealError.connectFailed("bad port") }
        self.init(endpoint: .hostPort(host: NWEndpoint.Host(host), port: p))
    }

    /// Open the connection; 3 s timeout.
    public func connect(timeout: TimeInterval = 3) async throws {
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
            let once = Once(c)
            conn.stateUpdateHandler = { [weak self] st in
                switch st {
                case .ready: once.resume(.success(()))
                case .failed(let e): once.resume(.failure(UnsealError.connectFailed("\(e)")))
                case .waiting(let e): // no route or refused: do not wait forever
                    once.resume(.failure(UnsealError.connectFailed("\(e)"))); self?.conn.cancel()
                case .cancelled: once.resume(.failure(UnsealError.connectionClosed))
                default: break
                }
            }
            conn.start(queue: queue)
            // Cancel on timeout ONLY if the connection never became .ready:
            // an unconditional cancel() would drop an established connection after 3 s.
            queue.asyncAfter(deadline: .now() + timeout) { [weak self] in
                if once.resume(.failure(UnsealError.timeout("connect"))) { self?.conn.cancel() }
            }
        }
    }

    public func send(_ frame: Data) async throws {
        let data = try Framing.encode(frame)
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
            conn.send(content: data, completion: .contentProcessed { e in
                if let e { c.resume(throwing: UnsealError.connectFailed("\(e)")) } else { c.resume() }
            })
        }
    }

    private func readExactly(_ n: Int) async throws -> Data {
        if n == 0 { return Data() }
        return try await withCheckedThrowingContinuation { c in
            conn.receive(minimumIncompleteLength: n, maximumLength: n) { data, _, isComplete, error in
                if let error { c.resume(throwing: UnsealError.connectFailed("\(error)")); return }
                if let data, data.count == n { c.resume(returning: data); return }
                c.resume(throwing: UnsealError.connectionClosed)
            }
        }
    }

    public func receive() async throws -> Data {
        let h = try await readExactly(2)
        let len = Int(h[h.startIndex]) << 8 | Int(h[h.startIndex + 1])
        return try await readExactly(len)
    }

    public func close() { conn.cancel() }
}

/// Resumes a continuation that several callbacks may want to resume.
private final class Once<T>: @unchecked Sendable {
    private let lock = NSLock(); private var done = false
    private let c: CheckedContinuation<T, Error>
    init(_ c: CheckedContinuation<T, Error>) { self.c = c }
    /// Only the first result counts. Returns whether this was the first.
    @discardableResult func resume(_ r: Result<T, Error>) -> Bool {
        lock.lock(); let first = !done; done = true; lock.unlock()
        if first { c.resume(with: r) }
        return first
    }
}

/// Timeout for an async operation. Does not wait for the losing operation to end
/// (a socket receive is not cancelled cooperatively), otherwise the timeout would never fire.
public func withTimeout<T: Sendable>(_ seconds: Double, _ what: String, _ op: @escaping @Sendable () async throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { (c: CheckedContinuation<T, Error>) in
        let once = Once(c)
        let work = Task { do { once.resume(.success(try await op())) } catch { once.resume(.failure(error)) } }
        Task {
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1e9))
            once.resume(.failure(UnsealError.timeout(what)))
            work.cancel()
        }
    }
}
