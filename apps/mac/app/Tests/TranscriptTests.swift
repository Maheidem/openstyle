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

    private enum Key {
        case tab, back, up, down, left, right, home, end, enter
        var text: String {
            switch self {
            case .tab: "\t"
            case .back: "\u{19}"
            case .enter: "\r"
            case .up: String(UnicodeScalar(NSUpArrowFunctionKey)!)
            case .down: String(UnicodeScalar(NSDownArrowFunctionKey)!)
            case .left: String(UnicodeScalar(NSLeftArrowFunctionKey)!)
            case .right: String(UnicodeScalar(NSRightArrowFunctionKey)!)
            case .home: String(UnicodeScalar(NSHomeFunctionKey)!)
            case .end: String(UnicodeScalar(NSEndFunctionKey)!)
            }
        }
        var code: UInt16 { [.tab: 48, .back: 48, .up: 126, .down: 125, .left: 123, .right: 124, .home: 115, .end: 119, .enter: 36][self]! }
    }
    /// What has the focus after the key.
    private func press(_ key: Key, in w: NSWindow) -> String {
        // A key goes only to the app in front, so the window gets it directly. Then the last click of another test must not be the current event.
        NSApp.postEvent(NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0)!, atStart: true)
        _ = NSApp.nextEvent(matching: .applicationDefined, until: nil, inMode: .default, dequeue: true)
        w.sendEvent(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: key == .back ? .shift : [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, characters: key.text, charactersIgnoringModifiers: key.text, isARepeat: false, keyCode: key.code)!)
        w.contentView!.settle()
        guard let button = w.firstResponder as? RowButton else { return (w.firstResponder as? NSTextView)?.string ?? "nothing" }
        XCTAssertTrue(button.focused, "it draws the ring")
        var parent = button.superview
        while let view = parent, !(view is TranscriptHost) { parent = view.superview }
        if let host = parent as? TranscriptHost {
            let place = host.convert(button.bounds, from: button)
            XCTAssertTrue(place.minY >= host.engine.bar.frame.maxY - 1 && place.maxY <= host.bounds.maxY + 1, "in sight, and not below the bar: \(place) \(button.accessibilityLabel() ?? "")")
        }
        return button.accessibilityLabel() ?? ""
    }
    private func fields(_ table: some View) -> NSHostingView<some View> {
        NSHostingView(rootView: VStack { TextField("before", text: .constant("before")); table; TextField("after", text: .constant("after")) }.frame(width: 720, height: 560))
    }
    private func begin(in w: NSWindow) { XCTAssertTrue(w.makeFirstResponder(Self.all(NSTextField.self, in: w.contentView!).first { $0.stringValue == "before" })) }

    /// One stop for the Tab key, and the arrows inside.
    func testTheKeyboard() throws {
        Voice.turn(on: false)
        var names: [String] = []
        let table = TranscriptTable(turns: turns(60), plays: true, onName: { names.append($0) }, onTime: { _ in }, head: { Text("Head") }, bar: { Text("Bar") })
        let host = fields(table), w = open(host)
        defer { w.close() }
        inFront {
            begin(in: w)
            // The first turn is of the person: it has no name to correct.
            XCTAssertEqual(press(.tab, in: w), "Play from 0 seconds")
            XCTAssertEqual(press(.left, in: w), "Play from 0 seconds", "there is no name")
            XCTAssertEqual(press(.down, in: w), "Correct Søren", "back in the column of the names")
            XCTAssertEqual(press(.right, in: w), "Play from 3 seconds")
            XCTAssertEqual(press(.right, in: w), "Play from 3 seconds")
            XCTAssertEqual(press(.down, in: w), "Play from 7 seconds")
            XCTAssertEqual(press(.left, in: w), "Correct Bartholomew Featherstonehaugh")
            for (key, wanted) in [(Key.down, "Correct Them 3"), (.down, "Correct Ana"), (.down, "Correct Unidentified"), (.down, "Play from 21 seconds"), (.down, "Correct Søren"), (.up, "Play from 21 seconds"), (.up, "Correct Unidentified")] { XCTAssertEqual(press(key, in: w), wanted) }
            _ = press(.enter, in: w)
            XCTAssertEqual(names, ["t5"])
            XCTAssertEqual(press(.end, in: w), "Correct Unidentified")
            XCTAssertEqual(press(.down, in: w), "Correct Unidentified", "the end")
            for _ in 0 ..< 30 { _ = press(.up, in: w) } // each one stays below the bar
            XCTAssertEqual(press(.home, in: w), "Play from 0 seconds")
            XCTAssertEqual(press(.up, in: w), "Play from 0 seconds")

            // Out and in again, on both sides.
            XCTAssertEqual(press(.down, in: w), "Correct Søren")
            XCTAssertEqual(press(.tab, in: w), "after")
            XCTAssertEqual(press(.back, in: w), "Correct Søren", "the last used one, because it is in sight")
            XCTAssertEqual(press(.back, in: w), "before")
            XCTAssertEqual(press(.tab, in: w), "Correct Søren")
            _ = press(.tab, in: w)
            let scroll = Self.find(host)!, list = scroll.documentView as! NSTableView
            scroll.contentView.scroll(to: NSPoint(x: 0, y: list.rect(ofRow: at(30)).minY))
            scroll.reflectScrolledClipView(scroll.contentView)
            host.settle()
            let place = scroll.contentView.bounds.minY
            _ = press(.back, in: w)
            XCTAssertEqual(scroll.contentView.bounds.minY, place, accuracy: 60, "not far away from what the person reads")
            XCTAssertNotEqual(press(.right, in: w), "Play from 3 seconds", "another turn")
        }
    }

    /// A click into a text, for example to select words, and then the Tab key: to the one stop of the table, and on from there.
    func testTheTabKeyAfterAClickIntoAText() throws {
        Voice.turn(on: false)
        let host = fields(TranscriptTable(turns: turns(12), plays: true, onName: { _ in }, onTime: { _ in }, head: { Text("Head") }, bar: { Text("Bar") })), w = open(host)
        defer { w.close() }
        try inFront {
            let text = try XCTUnwrap(Self.all(NSTextView.self, in: host).first { !$0.isEditable && !$0.string.isEmpty })
            click(w.contentView!, in: w) // the first one only brings the window to the front
            for (key, next) in [(Key.tab, "after"), (.back, "before")] {
                click(text, in: w)
                XCTAssertTrue(w.firstResponder === text, "a click into the text: \(String(describing: w.firstResponder))")
                XCTAssertEqual([press(key, in: w), press(key, in: w)], ["Play from 0 seconds", next])
            }
        }
    }

    /// Without the sound, a turn without a name has nothing for the keyboard.
    func testTheKeyboardWithoutTheSound() throws {
        Voice.turn(on: false)
        let host = fields(TranscriptTable(turns: turns(12), plays: false, onName: { _ in }, onTime: { _ in }, head: { Text("Head") }, bar: { Text("Bar") })), w = open(host)
        defer { w.close() }
        inFront {
            begin(in: w)
            XCTAssertEqual(press(.tab, in: w), "Correct Søren")
            XCTAssertEqual(press(.right, in: w), "Correct Søren")
            for wanted in ["Correct Bartholomew Featherstonehaugh", "Correct Them 3", "Correct Ana", "Correct Unidentified", "Correct Søren"] { XCTAssertEqual(press(.down, in: w), wanted) }
        }
        let none = fields(TranscriptTable(turns: [turns(1)[0]], plays: false, onName: { _ in }, onTime: { _ in }, head: { Text("Head") }, bar: { Text("Bar") })), other = open(none)
        defer { other.close() }
        inFront {
            begin(in: other)
            XCTAssertEqual(press(.tab, in: other), "after", "nothing to stop at")
        }
    }

    /// The row with the focus goes out of sight with the wheel. The ring does not go to another turn.
    func testTheFocusStaysWithItsTurn() throws {
        Voice.turn(on: false)
        let host = fields(TranscriptTable(turns: turns(300), plays: true, onName: { _ in }, onTime: { _ in }, head: { Text("Head") }, bar: { Text("Bar") })), w = open(host)
        defer { w.close() }
        inFront {
            begin(in: w)
            _ = press(.tab, in: w)
            XCTAssertEqual(press(.right, in: w), "Play from 0 seconds")
            let scroll = Self.find(host)!, list = scroll.documentView as! NSTableView
            for row in stride(from: 10, to: 290, by: 7) {
                scroll.contentView.scroll(to: NSPoint(x: 0, y: list.rect(ofRow: at(row)).minY))
                scroll.reflectScrolledClipView(scroll.contentView)
                host.layoutSubtreeIfNeeded()
                if let button = w.firstResponder as? RowButton { XCTAssertEqual(button.accessibilityLabel(), "Play from 0 seconds", "row \(row)") }
            }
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
