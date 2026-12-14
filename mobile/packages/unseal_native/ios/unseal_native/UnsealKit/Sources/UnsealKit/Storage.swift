import Foundation
import Security

public protocol PairingStore: Sendable {
    func all() throws -> [PairingRecord]
    func save(_ record: PairingRecord) throws
    func delete(desktopId: Data) throws
}

/// Keychain: `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, no iCloud sync.
public final class KeychainPairingStore: PairingStore, @unchecked Sendable {
    private let service: String
    public init(service: String = "app.unseal.pairing") { self.service = service }

    private func base(_ id: Data? = nil) -> [String: Any] {
        var q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
        ]
        #if os(iOS)
        q[kSecAttrSynchronizable as String] = false   // not iCloud Keychain
        #endif
        if let id { q[kSecAttrAccount as String] = id.hex }
        return q
    }

    public func all() throws -> [PairingRecord] {
        // On macOS kSecReturnData with kSecMatchLimitAll gives -50: list the accounts first, then read the data.
        var q = base()
        q[kSecReturnAttributes as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitAll
        var out: CFTypeRef?
        let st = SecItemCopyMatching(q as CFDictionary, &out)
        if st == errSecItemNotFound { return [] }
        guard st == errSecSuccess, let arr = out as? [[String: Any]] else { throw UnsealError.keychain(st) }
        let dec = JSONDecoder()
        var res: [PairingRecord] = []
        for item in arr {
            guard let acct = item[kSecAttrAccount as String] as? String else { continue }
            var g = base(); g[kSecAttrAccount as String] = acct
            g[kSecReturnData as String] = true; g[kSecMatchLimit as String] = kSecMatchLimitOne
            var d: CFTypeRef?
            guard SecItemCopyMatching(g as CFDictionary, &d) == errSecSuccess, let data = d as? Data else { continue }
            res.append(try dec.decode(PairingRecord.self, from: data))
        }
        return res.sorted { $0.pairedAt < $1.pairedAt }
    }

    public func save(_ record: PairingRecord) throws {
        let data = try JSONEncoder().encode(record)
        // The previous record is put back if the new one cannot be saved.
        var get = base(record.desktopId)
        get[kSecReturnData as String] = true; get[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        let old = SecItemCopyMatching(get as CFDictionary, &out) == errSecSuccess ? out as? Data : nil
        try delete(desktopId: record.desktopId)
        let st = add(data, record.desktopId)
        guard st == errSecSuccess else {
            if let old { _ = add(old, record.desktopId) }
            throw UnsealError.keychain(st)
        }
    }

    private func add(_ data: Data, _ desktopId: Data) -> OSStatus {
        var q = base(desktopId)
        q[kSecValueData as String] = data
        #if os(iOS)
        q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        #else
        // The macOS file-based keychain (tests and CLI only) does not support kSecAttrAccessible (-50).
        #endif
        return SecItemAdd(q as CFDictionary, nil)
    }

    public func delete(desktopId: Data) throws {
        let st = SecItemDelete(base(desktopId) as CFDictionary)
        guard st == errSecSuccess || st == errSecItemNotFound else { throw UnsealError.keychain(st) }
    }
}

public final class MemoryPairingStore: PairingStore, @unchecked Sendable {
    private let lock = NSLock()
    private var items: [Data: PairingRecord] = [:]
    public init() {}
    public func all() throws -> [PairingRecord] { lock.lock(); defer { lock.unlock() }; return items.values.sorted { $0.pairedAt < $1.pairedAt } }
    public func save(_ r: PairingRecord) throws { lock.lock(); items[r.desktopId] = r; lock.unlock() }
    public func delete(desktopId: Data) throws { lock.lock(); items[desktopId] = nil; lock.unlock() }
}

#if DEBUG
/// JSON files for the macOS CLI emulator (DEBUG). Not for the phone.
public final class FilePairingStore: PairingStore, @unchecked Sendable {
    private let dir: URL
    private let lock = NSLock()
    public init(directory: URL) {
        dir = directory
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    }
    public func all() throws -> [PairingRecord] {
        lock.lock(); defer { lock.unlock() }
        let files = (try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? []
        let dec = JSONDecoder()
        return files.filter { $0.pathExtension == "json" }
            .compactMap { try? dec.decode(PairingRecord.self, from: Data(contentsOf: $0)) }
            .sorted { $0.pairedAt < $1.pairedAt }
    }
    public func save(_ r: PairingRecord) throws {
        lock.lock(); defer { lock.unlock() }
        let url = dir.appendingPathComponent(r.desktopId.hex + ".json")
        try JSONEncoder().encode(r).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }
    public func delete(desktopId: Data) throws {
        lock.lock(); defer { lock.unlock() }
        try? FileManager.default.removeItem(at: dir.appendingPathComponent(desktopId.hex + ".json"))
    }
}
#endif
