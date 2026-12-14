import Foundation
import Network

public struct DiscoveredService: Sendable, Equatable {
    public var name: String
    public var endpoint: NWEndpoint
    public var txt: [String: String]
}

/// mDNS search for `_unseal._tcp` (NWBrowser). Runs only while the app is in the foreground.
public final class Discovery: @unchecked Sendable {
    private var browser: NWBrowser?
    private let queue = DispatchQueue(label: "unseal.discovery")
    public init() {}

    /// Stream of found and updated services. Ends with `stop()` or when the consumer is cancelled.
    public func start() -> AsyncStream<DiscoveredService> {
        AsyncStream { cont in
            let b = NWBrowser(for: .bonjourWithTXTRecord(type: "_unseal._tcp", domain: nil), using: .tcp)
            b.browseResultsChangedHandler = { _, changes in
                for ch in changes {
                    switch ch {
                    case .added(let r), .changed(old: _, new: let r, flags: _):
                        if case .bonjour(let rec) = r.metadata, case .service(let name, _, _, _) = r.endpoint {
                            cont.yield(DiscoveredService(name: name, endpoint: r.endpoint, txt: rec.dictionary))
                        }
                    default: break
                    }
                }
            }
            b.stateUpdateHandler = { st in if case .failed = st { cont.finish() } }
            cont.onTermination = { _ in b.cancel() }
            b.start(queue: queue)
            self.browser = b
        }
    }

    public func stop() { browser?.cancel(); browser = nil }
}
