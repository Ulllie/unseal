// Settings of the user that the window respects.
import AppKit

@_cdecl("unseal_reduce_motion")
public func unseal_reduce_motion() -> Int32 { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? 1 : 0 }
