import AppKit
import ObjectiveC
@testable import Openstyle

/// The tests run while a person works on the same Mac. Their windows are real, but nobody sees them, and they never take the keyboard, the mouse or the front.
/// The pictures do not change: a window draws itself into them. This class starts before the first test.
@objc(Quiet) final class Quiet: NSObject {
    /// The window that a person would type in. The system does not know about it.
    nonisolated(unsafe) static weak var key: NSWindow?
    /// What the newest open panel does after a click in another app. The real clicks of the person do not come here: they closed the panels in the middle of a test.
    nonisolated(unsafe) static var clickOutside: ((NSEvent) -> Void)?
    override init() { super.init(); MainActor.assumeIsolated { Self.start() } }
    @MainActor static func start() {
        NSApp.setActivationPolicy(.accessory)
        let w = NSWindow.self
        put(NSApplication.self, "activate") { _ in { (_: NSApplication) in } as @convention(block) (NSApplication) -> Void }
        put(NSApplication.self, "activateIgnoringOtherApps:") { _ in { (_: NSApplication, _: Bool) in } as @convention(block) (NSApplication, Bool) -> Void }
        // all ways to show a window end here, also those of menus and popovers
        put(w, "orderWindow:relativeTo:") { old in { (x: NSWindow, m: Int, n: Int) in
            hide(x); if m == NSWindow.OrderingMode.out.rawValue, key === x { resign(x) }
            unsafeBitCast(old, to: (@convention(c) (NSWindow, Selector, Int, Int) -> Void).self)(x, Selector(("orderWindow:relativeTo:")), m, n); hide(x)
        } as @convention(block) (NSWindow, Int, Int) -> Void }
        put(w, "setAlphaValue:") { old in { (x: NSWindow, _: CGFloat) in unsafeBitCast(old, to: (@convention(c) (NSWindow, Selector, CGFloat) -> Void).self)(x, Selector(("setAlphaValue:")), 0) } as @convention(block) (NSWindow, CGFloat) -> Void }
        for n in ["orderFrontRegardless", "orderFront:", "orderBack:"] { put(w, n) { old in { (x: NSWindow, a: UnsafeRawPointer?) in
            hide(x); unsafeBitCast(old, to: (@convention(c) (NSWindow, Selector, UnsafeRawPointer?) -> Void).self)(x, Selector((n)), a); hide(x)
        } as @convention(block) (NSWindow, UnsafeRawPointer?) -> Void } }
        put(w, "makeKeyAndOrderFront:") { _ in { (x: NSWindow, _: Any?) in x.orderFrontRegardless(); take(x) } as @convention(block) (NSWindow, Any?) -> Void }
        put(w, "makeKeyWindow") { _ in { (x: NSWindow) in take(x) } as @convention(block) (NSWindow) -> Void }
        put(w, "isKeyWindow") { _ in { (x: NSWindow) in key === x } as @convention(block) (NSWindow) -> Bool }
        put(NSApplication.self, "keyWindow") { _ in { (_: NSApplication) in key } as @convention(block) (NSApplication) -> NSWindow? }
        put(object_getClass(NSEvent.self)!, "addGlobalMonitorForEventsMatchingMask:handler:") { _ in { (_: AnyClass, _: UInt64, handler: @escaping (NSEvent) -> Void) in clickOutside = handler; return nil } as @convention(block) (AnyClass, UInt64, @escaping (NSEvent) -> Void) -> Any? }
    }
    private static func hide(_ x: NSWindow) { x.animationBehavior = .none; x.ignoresMouseEvents = true; x.alphaValue = 0 }
    private static func take(_ x: NSWindow) { guard x.canBecomeKey, key !== x else { return }; if let k = key { resign(k) }; key = x; x.becomeKey() }
    private static func resign(_ x: NSWindow) { key = nil; x.resignKey() }
    private static func put(_ c: AnyClass, _ s: String, _ make: (IMP) -> Any) { let q = Selector((s)); guard let m = class_getInstanceMethod(c, q) else { fatalError("no \(s)") }; class_replaceMethod(c, q, imp_implementationWithBlock(make(method_getImplementation(m))), method_getTypeEncoding(m)) }
}
