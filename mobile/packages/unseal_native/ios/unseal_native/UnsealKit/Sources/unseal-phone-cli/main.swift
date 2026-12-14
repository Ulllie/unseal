import Foundation
import UnsealKit
import UnsealFFIBackend

#if DEBUG
// Phone emulator for macOS with a SOFTWARE P_unlock (DEBUG only).
// For end-to-end tests against the real desktop agent without an iPhone. State: ~/.unseal-phone-cli (0700).

setvbuf(stdout, nil, _IOLBF, 0)
let args = Array(CommandLine.arguments.dropFirst())
let home = ProcessInfo.processInfo.environment["UNSEAL_CLI_HOME"].map { URL(fileURLWithPath: $0) }
    ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".unseal-phone-cli")
let store = FilePairingStore(directory: home)
let backend = UnsealProtoFFIBackend()
let provider = SoftwareUnlockKeyProvider()

func usage() -> Never {
    print("""
    unseal-phone-cli (DEBUG, software P_unlock)
      pair '<unseal://pair/v1#…>' [--name <phone name>] [--yes]   pair; --yes confirms the SAS without asking
      list                                                         paired Macs
      watch [--approve|--deny] [--once] [--timeout <sec>]          find Macs, show requests; asks by default
      unpair <desktop_id hex prefix>                               unpair (if the Mac is reachable) and delete the keys
    State: \(home.path)
    """)
    exit(2)
}

func opt(_ n: String) -> String? { args.firstIndex(of: n).flatMap { $0 + 1 < args.count ? args[$0 + 1] : nil } }
func has(_ n: String) -> Bool { args.contains(n) }
func fail(_ e: Error) -> Never {
    print("ERROR: \((e as? LocalizedError)?.errorDescription ?? "\(e)")")
    if let u = e as? UnsealError, u.suggestsRepairing { print("-> pair again") }
    exit(1)
}

guard let cmd = args.first else { usage() }

switch cmd {
case "pair":
    guard args.count > 1 else { usage() }
    let uri = args[1]
    let name = opt("--name") ?? "unseal-phone-cli"
    let ps = PairingSession(backend: backend, provider: provider, store: store, phoneName: name) { inv in
        try await Connector.connectForPairing(inv, backend: backend)
    }
    do {
        let sas = try await ps.start(uri: uri)
        print("SAS: \(sas)")
        if !has("--yes") {
            print("Compare with the code on the Mac. Do they match? [y/N] ", terminator: "")
            guard readLine()?.lowercased() == "y" else { await ps.cancel(); print("cancelled"); exit(1) }
        }
        print("pair_confirm sent; confirm on the Mac…")
        let rec = try await ps.confirm()
        print("OK: paired with \"\(rec.desktopName)\" desktop_id=\(rec.desktopId.hex)")
    } catch { fail(error) }

case "list":
    for r in try store.all() { print("\(r.desktopId.hex)  \(r.desktopName)  paired=\(r.pairedAt)  softwareKey=\(r.softwareKey)") }

case "watch":
    let records = try store.all()
    guard !records.isEmpty else { print("no paired Macs"); exit(1) }
    let timeout = Double(opt("--timeout") ?? "") ?? 60
    let mon = RequestsMonitor(backend: backend, records: records)
    await mon.start()
    print("Looking for the Mac over mDNS (_unseal._tcp), timeout \(Int(timeout)) s…")
    let deadline = Task { try? await Task.sleep(nanoseconds: UInt64(timeout * 1e9)); await mon.stop(); print("timeout"); exit(3) }
    var seen = Set<Data>()
    for await ev in mon.events {
        switch ev {
        case .desktopFound(let id): print("found Mac \(id.hex.prefix(8))")
        case .sessionClosed(let id, let e): print("session \(id.hex.prefix(8)) closed: \(e?.errorDescription ?? "ok")"); if e != nil { exit(1) }
        case .result(_, let rid, let st): print("result rid=\(rid.hex.prefix(8)) status=\(st)"); if has("--once") { exit(st == "ok" ? 0 : 1) }
        case .requests(let id, let reqs):
            for r in reqs where !seen.contains(r.rid) {
                seen.insert(r.rid)
                print("REQUEST rid=\(r.rid.hex.prefix(8)) \(r.desktop) / \(r.browser) / \(r.account) ttl=\(r.ttlMs)ms")
                guard let s = await mon.session(for: id) else { continue }
                var decision = has("--approve") ? "y" : has("--deny") ? "n" : nil
                if decision == nil { print("Allow? [y/N] ", terminator: ""); decision = readLine()?.lowercased() }
                do {
                    if decision == "y" { try await s.approve(r, provider: provider); print("approve sent") }
                    else { try await s.deny(r); print("deny sent") }
                } catch { fail(error) }
            }
        }
    }
    deadline.cancel()

case "unpair":
    guard args.count > 1 else { usage() }
    let recs = try store.all().filter { $0.desktopId.hex.hasPrefix(args[1]) }
    guard let rec = recs.first, recs.count == 1 else { print("not found or ambiguous"); exit(1) }
    let mon = RequestsMonitor(backend: backend, records: [rec])
    await mon.start()
    var sent = false
    let t = Task { try? await Task.sleep(nanoseconds: 8_000_000_000); await mon.stop() }
    for await ev in mon.events {
        if case .requests = ev, let s = await mon.session(for: rec.desktopId) { await s.unpair(); sent = true; break }
        if case .desktopFound = ev { try? await Task.sleep(nanoseconds: 1_500_000_000); if let s = await mon.session(for: rec.desktopId) { await s.unpair(); sent = true; break } }
    }
    t.cancel(); await mon.stop()
    try store.delete(desktopId: rec.desktopId)
    print(sent ? "unpair sent, keys deleted" : "Mac not reachable: unpair not sent, keys deleted locally")

default: usage()
}
#else
print("unseal-phone-cli exists only in DEBUG builds (a software P_unlock is not allowed in release).")
exit(1)
#endif
