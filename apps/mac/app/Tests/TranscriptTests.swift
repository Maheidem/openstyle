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
        return (0 ..< count).map { i in
            let (name, speaker) = names[i * 7 % names.count]
            let text = (0 ..< 4 + i * 37 % 90).map { Self.words[(i * 5 + $0 * 3) % Self.words.count] }.joined(separator: " ")
            return TranscriptTurn(id: "t\(i)", name: name, speaker: speaker, nameAction: speaker == .me ? "" : "Correct \(name)", text: text + ".", startMs: Int64(i) * 3_600)
        }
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
        }
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: scroll)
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

    private static func find(_ view: NSView) -> NSScrollView? { view as? NSScrollView ?? view.subviews.lazy.compactMap(find).first }
    private static func count(_ view: NSView) -> Int { (view is TurnView ? 1 : 0) + view.subviews.reduce(0) { $0 + count($1) } }
}
