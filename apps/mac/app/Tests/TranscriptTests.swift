import AppKit
import OpenstyleDesignSystem
import SwiftUI
import XCTest
@testable import Openstyle

/// The table of a long transcript alone, next to the row of the design system. All texts are fictional.
@MainActor final class TranscriptTests: XCTestCase {
    private static let words = "the second draft is ready and the numbers for march are still missing so we send it to the client on friday after lunch when Ana has read the part about the price and Søren agrees".split(separator: " ").map(String.init)

    private func turns(_ count: Int) -> [TranscriptTurn] {
        let names: [(String, OSSpeaker)] = [("Me", .me), ("Søren", .voice(1)), ("Bartholomew Featherstonehaugh", .voice(2)), ("Them 3", .voice(3)), ("Ana", .voice(4)), ("Unidentified", .unknown)]
        // In small steps: the compiler of the CI needs too long for one expression.
        var all: [TranscriptTurn] = []
        for i in 0 ..< count {
            let (name, speaker) = names[i * 7 % names.count]
            let length: Int = 4 + i * 37 % 90
            var some: [String] = []
            for n in 0 ..< length { some.append(Self.words[(i * 5 + n * 3) % Self.words.count]) }
            let text: String = some.joined(separator: " ") + "."
            let action: String = speaker == .me ? "" : "Correct \(name)"
            all.append(TranscriptTurn(id: "t\(i)", name: name, speaker: speaker, nameAction: action, text: text, startMs: Int64(i) * 3_600))
        }
        return all
    }

    private func long(_ turns: [TranscriptTurn], anchor: String? = nil, onAnchor: @escaping (CGRect?) -> Void = { _ in }) -> TranscriptTable<Text, Text> {
        TranscriptTable(turns: turns, plays: true, anchor: anchor, onName: { _ in }, onTime: { _ in }, onAnchor: onAnchor, head: { Text("The head of the page") }, bar: { Text("The bar") })
    }
    /// The row of a turn: the head and the bar come before it.
    private func at(_ turn: Int) -> Int { turn + TranscriptEngine.before }

    private func window(_ view: NSView, _ size: NSSize) -> NSWindow {
        let w = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.contentView = view
        w.orderFrontRegardless()
        return w
    }

    /// The same turns in SwiftUI and in AppKit, one below the other, for the design review.
    func testItLooksLikeTheRowOfTheDesignSystem() throws {
        var some = turns(6)
        (some[1].state, some[2].state, some[3].state, some[4].state) = (.playing, .dimmed, .partial, .found)
        let reference = VStack(alignment: .leading, spacing: OSTranscript.rowGap) {
            ForEach(some) { t in
                OSTranscriptRow(t.text, seconds: Int(t.startMs / 1_000), state: t.state, playLabel: "Play", onPlay: {}) {
                    if t.nameAction.isEmpty { OSSpeakerBadge(t.name, speaker: t.speaker) } else { OSSpeakerBadge(t.name, speaker: t.speaker, actionLabel: t.nameAction) {} }
                }
            }
        }
        let size = NSSize(width: 720, height: 560)
        let one = NSHostingView(rootView: reference.padding(.horizontal, TurnView.side).frame(width: size.width, height: size.height, alignment: .top).background(OSColor.Neutral.background))
        let two = NSHostingView(rootView: long(some).frame(width: size.width, height: size.height).background(OSColor.Neutral.background))
        let (a, b) = (window(one, size), window(two, size))
        defer { a.close(); b.close() }
        try one.picture("transcript-swiftui")
        try two.picture("transcript-table")
        two.settle()
        let scroll = try XCTUnwrap(Self.find(two)), table = try XCTUnwrap(scroll.documentView as? NSTableView)
        let c = scroll.contentView
        XCTAssertEqual(c.bounds.minY, 0, "the first turn is in sight: clip \(c.frame) \(c.bounds) insets \(c.contentInsets) table \(table.frame) row \(table.rect(ofRow: 0))")
        // Each row is as high as that of the design system.
        for (i, turn) in some.enumerated() {
            let row = OSTranscriptRow(turn.text, seconds: 0, playLabel: "Play", onPlay: {}) { OSSpeakerBadge(turn.name, speaker: turn.speaker) }
            let wanted = NSHostingView(rootView: row.frame(width: scroll.contentView.bounds.width - 2 * TurnView.side)).fittingSize.height
            XCTAssertEqual(table.delegate?.tableView?(table, heightOfRow: at(i)) ?? 0, wanted, accuracy: wanted / OSTextStyle.prose.lineHeight / 2, turn.text) // SwiftUI rounds each line
        }
    }

    func testALongTranscriptIsFast() throws {
        let all = turns(2_000), clock = ContinuousClock(), size = NSSize(width: 760, height: 700)
        let host = NSHostingView(rootView: long(all))
        var w: NSWindow!
        let first = clock.measure { w = window(host, size); host.layoutSubtreeIfNeeded(); host.displayIfNeeded() }
        defer { w.close() }
        let scroll = try XCTUnwrap(Self.find(host)), table = try XCTUnwrap(scroll.documentView as? NSTableView)
        XCTAssertEqual(table.numberOfRows, at(2_000))
        var steps: [Duration] = []
        for step in 1 ... 200 {
            steps.append(clock.measure {
                scroll.contentView.scroll(to: NSPoint(x: 0, y: CGFloat(step) * (table.frame.height - 700) / 200))
                scroll.reflectScrolledClipView(scroll.contentView)
                host.layoutSubtreeIfNeeded()
                host.displayIfNeeded()
            })
            XCTAssertGreaterThan(scroll.contentView.bounds.minY, 0, "it does not go back to the start")
        }
        scroll.contentView.scroll(to: table.rect(ofRow: at(1_000)).origin)
        let resize = clock.measure { w.setContentSize(NSSize(width: 620, height: 700)); host.layoutSubtreeIfNeeded(); host.displayIfNeeded() }
        XCTAssertEqual(table.row(at: NSPoint(x: 0, y: scroll.contentView.bounds.minY + 1)), at(1_000), "the same turn is at the top after a resize")
        var changed = all
        changed[1_990].state = .playing
        let play = clock.measure { host.rootView = long(changed); host.layoutSubtreeIfNeeded(); host.displayIfNeeded() }
        steps.sort()
        XCTContext.runActivity(named: "MEASURE first \(first), step median \(steps[100]), 95% \(steps[190]), slowest \(steps[199]), resize \(resize), state \(play), height \(table.frame.height), rows made \(Self.count(table))") { _ in }
        XCTAssertLessThan(Self.count(table), 80, "only the rows in sight, and a few to reuse")
    }

    /// It says that it is the window of the keyboard. In a test, the app is never in front.
    private final class KeyWindow: NSWindow {
        override var isKeyWindow: Bool { true }
        override var canBecomeKey: Bool { true }
    }
    private func open(_ view: NSView) -> NSWindow {
        let w = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 560), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.contentView = view
        w.orderFrontRegardless()
        view.settle()
        return w
    }
    private static func all<V>(_ type: V.Type, in view: NSView) -> [V] { ([view as? V].compactMap { $0 }) + view.subviews.flatMap { all(type, in: $0) } }
    private func click(_ view: NSView, in window: NSWindow) {
        let place = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        // Both at once: a text waits for the "up" after a "down", and without it for ever.
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let event = NSEvent.mouseEvent(with: type, location: place, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
            NSApp.postEvent(event, atStart: false)
        }
        // Through the app, as macOS does it: then it is also the current event.
        while let next = NSApp.nextEvent(matching: [.leftMouseDown, .leftMouseUp], until: Date(timeIntervalSinceNow: 0.2), inMode: .default, dequeue: true) { NSApp.sendEvent(next) }
    }

    /// macOS gives a click to a control only when the app is in front.
    private func inFront(_ work: () throws -> Void) rethrows {
        let yes: @convention(block) (AnyObject) -> Bool = { _ in true }
        let methods = [#selector(getter: NSApplication.isActive), #selector(getter: NSApplication.isFullKeyboardAccessEnabled)].map { class_getInstanceMethod(NSApplication.self, $0)! }
        let old = methods.map { method_setImplementation($0, imp_implementationWithBlock(yes)) }
        defer { zip(methods, old).forEach { method_setImplementation($0, $1) } }
        try work()
    }

    /// The blue ring is for the keyboard. A click presses, and takes no focus.
    func testAClickTakesNoFocusAndTheKeyboardDoes() throws {
        var names: [String] = [], times: [String] = []
        let table = TranscriptTable(turns: turns(4), plays: true, onName: { names.append($0) }, onTime: { times.append($0) }, head: { Text("Head") }, bar: { Text("Bar") })
        let host = NSHostingView(rootView: table.frame(width: 720, height: 560)), w = open(host)
        defer { w.close() }
        let buttons = Self.all(RowButton.self, in: host).filter(\.isEnabled)
        XCTAssertGreaterThan(buttons.count, 4)
        inFront {
            click(w.contentView!, in: w) // the first one only brings the window to the front
            for button in buttons {
                let before = names.count + times.count
                click(button, in: w)
                XCTAssertEqual(names.count + times.count, before + 1, "\(button.accessibilityLabel() ?? "") \(button.convert(button.bounds, to: nil))")
                XCTAssertFalse(w.firstResponder === button, "a click")
                XCTAssertFalse(button.focused)
            }
        }
        XCTAssertEqual(names.count + times.count, buttons.count, "each click works")
        let before = names.count + times.count
        let first = try XCTUnwrap(buttons.first)
        w.makeFirstResponder(first)
        first.keyDown(with: NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: w.windowNumber, context: nil, characters: " ", charactersIgnoringModifiers: " ", isARepeat: false, keyCode: 49)!)
        XCTAssertEqual(names.count + times.count, before + 1, "the space bar")
    }

    /// The Tab key comes in from the field before the table, goes to each name and time, also below the window, and out to the field after it.
    func testTheTabKeyGoesThroughTheTable() throws {
        Voice.turn(on: false)
        let all = turns(30)
        let table = TranscriptTable(turns: all, plays: true, onName: { _ in }, onTime: { _ in }, head: { Text("Head") }, bar: { Text("Bar") })
        let host = NSHostingView(rootView: VStack { TextField("before", text: .constant("before")); table; TextField("after", text: .constant("after")) }.frame(width: 720, height: 560)), w = open(host)
        defer { w.close() }
        // "Keyboard navigation" of macOS, only in this process.
        UserDefaults.standard.setVolatileDomain(["AppleKeyboardUIMode": 2], forName: UserDefaults.argumentDomain)
        defer { UserDefaults.standard.removeVolatileDomain(forName: UserDefaults.argumentDomain) }
        func tab(back: Bool = false) -> String {
            let key = back ? "\u{19}" : "\t"
            // A key goes only to the app in front, so the window gets it directly. Then the last click of another test must not be the current event.
            NSApp.postEvent(NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0)!, atStart: true)
            _ = NSApp.nextEvent(matching: .applicationDefined, until: nil, inMode: .default, dequeue: true)
            w.sendEvent(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: back ? .shift : [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, characters: key, charactersIgnoringModifiers: key, isARepeat: false, keyCode: 48)!)
            host.settle()
            guard let button = w.firstResponder as? RowButton else { return (w.firstResponder as? NSTextView)?.string ?? "nothing" }
            XCTAssertTrue(button.focused, "it draws the ring")
            XCTAssertTrue(button.visibleRect.height > button.bounds.height / 2, "it is in sight: \(button.accessibilityLabel() ?? "")")
            return button.accessibilityLabel() ?? ""
        }
        inFront {
            let stops = all.flatMap { [$0.nameAction, "Play from \(Duration.seconds($0.startMs / 1_000).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .wide)))"] }.filter { !$0.isEmpty }
            XCTAssertTrue(w.makeFirstResponder(Self.all(NSTextField.self, in: host).first { $0.stringValue == "before" }))
            for stop in stops { XCTAssertEqual(tab(), stop) }
            XCTAssertEqual(tab(), "after")
            // And the way back inside the table.
            XCTAssertEqual(tab(), "before")
            _ = tab()
            let two = [tab(), tab()]
            XCTAssertEqual(tab(back: true), two[0])
        }
    }

    /// VoiceOver and the app scroll without the event of a wheel. The text stays where they put it, also after a resize.
    func testAScrollWithoutTheWheelStays() throws {
        let host = NSHostingView(rootView: long(turns(300))), w = open(host)
        defer { w.close() }
        let scroll = try XCTUnwrap(Self.find(host)), table = try XCTUnwrap(scroll.documentView as? NSTableView)
        XCTAssertEqual(scroll.contentView.bounds.minY, 0)
        XCTAssertEqual(table.accessibilityLabel(), "Transcript")
        table.scrollRowToVisible(at(200))
        host.settle()
        let place = scroll.contentView.bounds.minY
        XCTAssertGreaterThan(place, 1_000)
        host.rootView = long(turns(300), anchor: "t199")
        host.settle()
        XCTAssertEqual(scroll.contentView.bounds.minY, place, "a change on the page")
        let top = table.row(at: NSPoint(x: 0, y: place + 1))
        w.setContentSize(NSSize(width: 600, height: 500))
        host.settle()
        XCTAssertEqual(table.row(at: NSPoint(x: 0, y: scroll.contentView.bounds.minY + 1)), top)
        scroll.contentView.scroll(to: .zero)
        host.settle()
        XCTAssertEqual(scroll.contentView.bounds.minY, 0, "and back to the start")
    }

    func testTheWheelOverTheBar() throws {
        let host = NSHostingView(rootView: long(turns(300))), w = open(host)
        defer { w.close() }
        let scroll = try XCTUnwrap(Self.find(host)), engine = try XCTUnwrap(Self.all(TranscriptHost.self, in: host).first).engine
        let event = try XCTUnwrap(CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: -240, wheel2: 0, wheel3: 0).flatMap(NSEvent.init(cgEvent:)))
        engine.bar.scrollWheel(with: event)
        for _ in 0 ..< 10 where scroll.contentView.bounds.minY == 0 { host.settle() }
        XCTAssertGreaterThan(scroll.contentView.bounds.minY, 0)
    }

    /// Behind a modal, no name and no time takes the focus or a click.
    func testNothingWorksBehindAModal() throws {
        var pressed = 0
        func table(_ on: Bool) -> some View { TranscriptTable(turns: turns(4), plays: true, onName: { _ in pressed += 1 }, onTime: { _ in pressed += 1 }, head: { Text("Head") }, bar: { Text("Bar") }).frame(width: 720, height: 560).disabled(!on) }
        let host = NSHostingView(rootView: table(true)), w = open(host)
        defer { w.close() }
        let buttons = Self.all(RowButton.self, in: host).filter(\.isEnabled), one = try XCTUnwrap(buttons.first)
        XCTAssertTrue(w.makeFirstResponder(one))
        host.rootView = table(false)
        host.settle()
        XCTAssertFalse(w.firstResponder === one, "the focus leaves")
        for button in buttons {
            XCTAssertFalse(button.acceptsFirstResponder || button.canBecomeKeyView || button.accessibilityPerformPress())
            click(button, in: w)
        }
        XCTAssertEqual(pressed, 0)
        host.rootView = table(true)
        host.settle()
        XCTAssertTrue(one.acceptsFirstResponder && one.accessibilityPerformPress())
        XCTAssertEqual(pressed, 1)
    }

    /// A row that shows another turn is not under the pointer any more.
    func testNoOldHover() throws {
        let host = NSHostingView(rootView: long(turns(4))), w = open(host)
        defer { w.close() }
        let row = try XCTUnwrap(Self.all(TurnView.self, in: host).first { Self.all(RowButton.self, in: $0).allSatisfy(\.isEnabled) })
        let enter = NSEvent.enterExitEvent(with: .mouseEntered, location: NSPoint(x: -500, y: -500), modifierFlags: [], timestamp: 0, windowNumber: w.windowNumber, context: nil, eventNumber: 0, trackingNumber: 0, userData: nil)!
        let buttons = Self.all(RowButton.self, in: row)
        buttons.forEach { $0.mouseEntered(with: enter) }
        XCTAssertTrue(buttons.allSatisfy(\.hover))
        row.prepareForReuse()
        XCTAssertFalse(buttons.contains(where: \.hover))
        buttons.forEach { $0.mouseEntered(with: enter); $0.updateTrackingAreas() }
        XCTAssertFalse(buttons.contains(where: \.hover), "the text moved away under the pointer")
    }

    private static func find(_ view: NSView) -> NSScrollView? { view as? NSScrollView ?? view.subviews.lazy.compactMap(find).first }
    private static func count(_ view: NSView) -> Int { (view is TurnView ? 1 : 0) + view.subviews.reduce(0) { $0 + count($1) } }
}
