import Foundation
@testable import UnsealKit

/// A pair of connected in-memory transports.
final class MemoryFrameTransport: FrameTransport, @unchecked Sendable {
    private let lock = NSLock()
    private var queue: [Data] = []
    private var waiters: [CheckedContinuation<Data, Error>] = []
    private var closed = false
    weak var peer: MemoryFrameTransport?
    init() {}
    static func pair() -> (MemoryFrameTransport, MemoryFrameTransport) {
        let a = MemoryFrameTransport(), b = MemoryFrameTransport()
        a.peer = b; b.peer = a
        return (a, b)
    }
    fileprivate func deliver(_ d: Data) {
        lock.lock()
        if let w = waiters.first { waiters.removeFirst(); lock.unlock(); w.resume(returning: d) }
        else { queue.append(d); lock.unlock() }
    }
    func send(_ frame: Data) async throws {
        if closed { throw UnsealError.connectionClosed }
        peer?.deliver(frame)
    }
    func receive() async throws -> Data {
        try await withCheckedThrowingContinuation { c in
            lock.lock()
            if !queue.isEmpty { let d = queue.removeFirst(); lock.unlock(); c.resume(returning: d) }
            else if closed { lock.unlock(); c.resume(throwing: UnsealError.connectionClosed) }
            else { waiters.append(c); lock.unlock() }
        }
    }
    func close() {
        lock.lock(); closed = true; let ws = waiters; waiters = []; lock.unlock()
        ws.forEach { $0.resume(throwing: UnsealError.connectionClosed) }
        if let p = peer, !p.closed { p.close() }
    }
}

final class MemoryPairingStore: PairingStore, @unchecked Sendable {
    private let lock = NSLock()
    private var items: [Data: PairingRecord] = [:]
    init() {}
    func all() throws -> [PairingRecord] { lock.lock(); defer { lock.unlock() }; return items.values.sorted { $0.pairedAt < $1.pairedAt } }
    func save(_ r: PairingRecord) throws { lock.lock(); items[r.desktopId] = r; lock.unlock() }
    func delete(desktopId: Data) throws { lock.lock(); items[desktopId] = nil; lock.unlock() }
}
