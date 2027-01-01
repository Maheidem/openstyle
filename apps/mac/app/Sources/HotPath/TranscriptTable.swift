import AppKit
import OpenstyleDesignSystem
import SwiftUI

/// One turn of a transcript as the table shows it.
struct TranscriptTurn: Equatable, Identifiable {
    let id: String
    var name: String
    var speaker: OSSpeaker
    /// What a click on the name does. Empty: the name is no button.
    var nameAction = ""
    /// Its editor is open.
    var selected = false
    var text: String
    var startMs: Int64
    var state = OSTranscriptState.normal
}

/// A long transcript. SwiftUI is too slow for hundreds of turns, so AppKit draws it: a table that makes only the rows in sight, and TextKit 1 for the text.
/// The measures, colors and fonts are those of OSTranscriptRow.
/// The head of the page is its first row and goes away with the text. The bar has its place in the second row, and stays at the top of the view after that. Both are SwiftUI, in one view each.
struct TranscriptTable<Head: View, Bar: View>: NSViewRepresentable {
    let turns: [TranscriptTurn]
    /// False: there is no sound, so the time is no button.
    let plays: Bool
    /// The turn to show. A new number shows the same one again.
    var target: (id: String, number: Int)?
    /// The name of this turn is the place of an open editor.
    var anchor: String?
    let onName: (String) -> Void
    let onTime: (String) -> Void
    /// Where the name of `anchor` is in this view, at each move. `nil`: it is not in sight any more.
    var onAnchor: (CGRect?) -> Void = { _ in }
    @ViewBuilder let head: Head
    @ViewBuilder let bar: Bar

    func makeNSView(context: Context) -> TranscriptHost { TranscriptHost() }
    func updateNSView(_ view: TranscriptHost, context: Context) {
        let table = view.engine
        (table.onName, table.onTime, table.onAnchor) = (onName, onTime, onAnchor)
        table.enable(context.environment.isEnabled)
        table.put(head: AnyView(head), bar: AnyView(bar))
        table.show(turns, plays: plays)
        table.follow(anchor)
        if let target, table.shown != target.number { table.shown = target.number; table.go(to: target.id) }
    }
}

extension TranscriptEngine {
    /// The rows before the first turn: the head and the bar.
    static let before = 2
}

@MainActor final class TranscriptEngine: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    let scroll = NSScrollView(), table: NSTableView = ArrangedTable()
    var onName: (String) -> Void = { _ in }, onTime: (String) -> Void = { _ in }, onAnchor: (CGRect?) -> Void = { _ in }
    private let head = NSHostingView(rootView: AnyView(EmptyView()))
    let bar = NSHostingView(rootView: AnyView(EmptyView()))
    private var tops: [CGFloat] = [1, 1]
    private var anchor: String?, place: CGRect?
    var shown = 0
    private(set) var turns: [TranscriptTurn] = []
    private var plays = false
    private let ruler = Ruler()
    private var width: CGFloat = 0
    private var heights: [CGFloat] = []

    override init() {
        super.init()
        let column = NSTableColumn()
        table.addTableColumn(column)
        table.headerView = nil
        table.backgroundColor = .clear
        table.style = .plain
        table.selectionHighlightStyle = .none
        table.allowsEmptySelection = true
        table.intercellSpacing = NSSize(width: 0, height: OSTranscript.rowGap)
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.refusesFirstResponder = true
        table.setAccessibilityLabel("Transcript")
        (table as? ArrangedTable)?.arranges = { [weak self] in self?.arrange($0) }
        [head, bar].forEach { $0.sizingOptions = [] }
        (table.dataSource, table.delegate) = (self, self)
        scroll.documentView = table
        scroll.drawsBackground = false
        scroll.automaticallyAdjustsContentInsets = false // the title bar of the window is not above it
        scroll.hasVerticalScroller = true
        scroll.contentView.postsFrameChangedNotifications = true
        NotificationCenter.default.addObserver(self, selector: #selector(resized), name: NSView.frameDidChangeNotification, object: scroll.contentView)
        scroll.contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        NotificationCenter.default.addObserver(self, selector: #selector(scrollsByHand), name: NSScrollView.willStartLiveScrollNotification, object: scroll)
    }

    // MARK: the head and the bar

    /// SwiftUI tells how high they are for this width, at each change.
    func put(head new: AnyView, bar other: AnyView) {
        for (at, host, view) in [(0, head, new), (1, bar, other)] {
            host.rootView = AnyView(view.frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { [weak self] in self?.top(at, $0) }
                .frame(maxHeight: .infinity, alignment: .top))
        }
    }
    private func top(_ at: Int, _ height: CGFloat) {
        guard height > 0, abs(tops[at] - height) > 0.5 else { return }
        tops[at] = height
        // Not in the layout that told it. Who is at the top stays there.
        DispatchQueue.main.async { [self] in
            // Also after a way back: AppKit would keep the turns in their place and push the head out.
            let atTop = !moved || scroll.contentView.bounds.minY <= 0
            arrange {
                NSAnimationContext.runAnimationGroup { $0.duration = 0; table.noteHeightOfRows(withIndexesChanged: [at]) }
                scroll.layoutSubtreeIfNeeded() // else it moves the text later
            }
            if atTop { start() }
            reach()
            placeBar()
            tell()
        }
    }

    /// Somebody scrolled: the person, VoiceOver, or the app to show a turn.
    private var moved = false
    /// More than 0 while AppKit gives the rows their places. A move of the text is then not a scroll.
    private var arranging = 0
    private func arrange(_ work: () -> Void) {
        arranging += 1
        defer { arranging -= 1 }
        work()
    }
    private func start() {
        scroll.contentView.scroll(to: .zero)
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    func placeBar() {
        let row = table.numberOfRows > 1 ? table.rect(ofRow: 1).minY : tops[0]
        bar.frame = NSRect(x: 0, y: max(0, row - scroll.contentView.bounds.minY), width: scroll.contentView.bounds.width, height: tops[1])
    }

    // MARK: the place of the editor

    func follow(_ turn: String?) {
        guard turn != anchor else { return }
        (anchor, place) = (turn, nil)
        if turn != nil { DispatchQueue.main.async { [self] in tell() } }
    }
    @objc private func scrolled() {
        if arranging == 0 { wanted = nil }
        // While the head gets its height, AppKit moves the text by some points. All other moves are a wish.
        if !moved, scroll.contentView.bounds.minY != 0 {
            if arranging > 0 { return start() }
            moved = true
        }
        placeBar()
        tell()
    }
    @objc private func scrollsByHand() { (moved, wanted) = (true, nil) }
    private func tell() {
        guard let anchor, let row = turns.firstIndex(where: { $0.id == anchor }) else { return }
        let view = table.view(atColumn: 0, row: row + Self.before, makeIfNecessary: false) as? TurnView
        // In the host, where the top is 0.
        let host = scroll.superview ?? scroll
        let rect = view.map { host.convert($0.nameBox, from: $0) }
        let seen = rect.flatMap { $0.minY >= bar.frame.maxY && $0.maxY <= host.bounds.height ? $0 : nil }
        guard seen != place || seen == nil else { return }
        place = seen
        let call = onAnchor
        DispatchQueue.main.async { call(seen) }
    }

    func show(_ new: [TranscriptTurn], plays now: Bool) {
        guard new != turns || now != plays else { return }
        let old = turns
        let sameTexts = old.count == new.count && zip(old, new).allSatisfy { $0.id == $1.id && $0.text == $1.text }
        let changed = sameTexts && now == plays ? new.indices.filter { old[$0] != new[$0] } : []
        (turns, plays) = (new, now)
        if !sameTexts { heights = [] }
        // A new name or state changes no height, so only the rows in sight are drawn again.
        guard changed.isEmpty else {
            for row in changed { (table.view(atColumn: 0, row: row + Self.before, makeIfNecessary: false) as? TurnView)?.show(new[row], plays: now) }
            return
        }
        measure()
        arrange { table.reloadData() }
    }

    func go(to id: String) {
        (moved, wanted) = (true, id)
        reach()
    }
    /// The turn to show, until the person scrolls. The page can open with it, before the view has its size, its head and the heights of the texts.
    private var wanted: String?
    private func reach() {
        guard let wanted, width > 0, let row = turns.firstIndex(where: { $0.id == wanted }) else { return }
        defer { self.wanted = wanted } // this move is not one of the person
        let place = table.rect(ofRow: row + Self.before), room = scroll.contentView.bounds.height
        scroll.contentView.scroll(to: NSPoint(x: 0, y: min(max(0, place.midY - room / 2), max(0, table.frame.height - room))))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    // MARK: the keyboard

    /// The whole table is one stop for the Tab key. The arrows go from turn to turn in it.
    enum Move { case up, down, left, right, first, last }
    /// The control that had the focus last, and the column that the person chose. A turn without a name to correct does not change the column.
    private var used: (turn: String, time: Bool)?
    private var times = false

    private func takes(_ turn: TranscriptTurn, time: Bool) -> Bool { time ? plays : !turn.nameAction.isEmpty }
    /// In the chosen column, or in the other one. `nil`: this turn has nothing for the keyboard.
    private func column(_ turn: TranscriptTurn) -> Bool? { takes(turn, time: times) ? times : takes(turn, time: !times) ? !times : nil }

    private func focused(_ turn: String, _ time: Bool) { used = (turn, time) }

    private func move(_ way: Move, from id: String, time: Bool) {
        guard let row = turns.firstIndex(where: { $0.id == id }) else { return }
        let found: Int? = switch way {
        case .left, .right:
            if time != (way == .right), takes(turns[row], time: way == .right) { row } else { nil }
        case .up: turns[..<row].lastIndex { column($0) != nil }
        case .down: turns[(row + 1)...].firstIndex { column($0) != nil }
        case .first: turns.firstIndex { column($0) != nil }
        case .last: turns.lastIndex { column($0) != nil }
        }
        guard let found else { return }
        if way == .left || way == .right { times = way == .right }
        focus(found)
    }

    private func focus(_ turn: Int) {
        guard let time = column(turns[turn]) else { return }
        let row = turn + Self.before
        table.scrollRowToVisible(row)
        // The bar covers the top of the view.
        let top = table.rect(ofRow: row).minY - bar.frame.height
        if top < scroll.contentView.bounds.minY { scroll.contentView.scroll(to: NSPoint(x: 0, y: max(0, top))); scroll.reflectScrolledClipView(scroll.contentView) }
        let button = (table.view(atColumn: 0, row: row, makeIfNecessary: true) as? TurnView)?.button(time: time)
        scroll.window?.makeFirstResponder(button)
    }

    /// Where the Tab key comes in: the last used one when it is in sight, or the first one in sight.
    private var entry: Int? {
        guard enabled, !turns.isEmpty else { return nil }
        // Below the bar.
        let top = scroll.contentView.bounds.minY + bar.frame.maxY, end = scroll.contentView.bounds.maxY
        let seen = table.rows(in: NSRect(x: 0, y: top, width: table.bounds.width, height: max(0, end - top)))
        let rows = (seen.lowerBound ..< seen.upperBound).map { $0 - Self.before }.filter { turn in
            guard turns.indices.contains(turn) else { return false }
            let y = table.rect(ofRow: turn + Self.before).minY
            return y >= top - 1 && y + OSSize.controlXs <= end && column(turns[turn]) != nil
        }
        return rows.first { turns[$0].id == used?.turn } ?? rows.first
    }
    var canEnter: Bool { entry != nil }
    func enter() {
        guard let entry else { return }
        if turns[entry].id == used?.turn, let time = used?.time, takes(turns[entry], time: time) { times = time }
        focus(entry)
    }

    /// Behind a modal, nothing here takes the focus or a click.
    private var enabled = true
    func enable(_ on: Bool) {
        guard on != enabled else { return }
        enabled = on
        table.enumerateAvailableRowViews { row, _ in (row.view(atColumn: 0) as? TurnView)?.enable(on) }
        if !on, let window = scroll.window, let focus = window.firstResponder as? NSView, focus.isDescendant(of: scroll) { window.makeFirstResponder(nil) }
    }

    /// The turn at the top stays there, also when all heights change.
    @objc private func resized() { arrange(fit) }
    private func fit() {
        let room = scroll.contentView.bounds
        // SwiftUI gives the view its size in steps, and in between AppKit scrolls to the end.
        let wish = wanted
        defer {
            if room.height > 0, width > 0 {
                wanted = wish // the new size moved the text, and not the person
                DispatchQueue.main.async { [self] in if !moved { start() } else { reach() } }
            }
        }
        let new = room.width
        guard new > 0, new != width else { return }
        // At the first layout there is no place to keep.
        let top = heights.isEmpty || scroll.contentView.bounds.minY <= 0 ? 0 : table.row(at: NSPoint(x: 0, y: scroll.contentView.bounds.minY))
        heights = []
        measure()
        table.noteHeightOfRows(withIndexesChanged: IndexSet(0 ..< turns.count + Self.before))
        if top > 0 { scroll.contentView.scroll(to: NSPoint(x: 0, y: table.rect(ofRow: top).minY)) }
    }

    private func measure() {
        width = scroll.contentView.bounds.width
        guard width > 0, heights.count != turns.count else { return }
        table.tableColumns[0].width = width
        let text = TurnView.textWidth(width)
        heights = turns.map { max(ruler.height($0.text, width: text) + 2 * OSTranscript.textInset.height, OSSize.controlXs + OSTranscript.sideInset) }
    }

    func numberOfRows(in tableView: NSTableView) -> Int { turns.count + Self.before }
    func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
        if row < Self.before { return tops[row] }
        return heights.indices.contains(row - Self.before) ? heights[row - Self.before] : OSSize.controlXs
    }
    func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { false }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        if row < Self.before { return row == 0 ? head : nil }
        let kind = NSUserInterfaceItemIdentifier("turn")
        let view = tableView.makeView(withIdentifier: kind, owner: nil) as? TurnView ?? TurnView()
        view.identifier = kind
        view.onName = { [weak self] in self?.onName($0) }
        view.onTime = { [weak self] in self?.onTime($0) }
        view.onMove = { [weak self] in self?.move($2, from: $0, time: $1) }
        view.onFocus = { [weak self] in self?.focused($0, $1) }
        view.show(turns[row - Self.before], plays: plays)
        view.enable(enabled)
        return view
    }
}

/// Tells when it gives the rows their places.
@MainActor private final class ArrangedTable: NSTableView {
    var arranges: (() -> Void) -> Void = { $0() }
    override func layout() { arranges { super.layout() } }
    override func tile() { arranges { super.tile() } }
}

/// The table, and the bar over it. The bar goes up with the text, and stops at the top.
@MainActor final class TranscriptHost: NSView {
    let engine = TranscriptEngine()
    override var isFlipped: Bool { true }

    init() {
        super.init(frame: .zero)
        [engine.scroll, engine.bar].forEach(addSubview)
    }
    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override func layout() {
        super.layout()
        engine.scroll.frame = bounds
        engine.placeBar()
    }
    /// SwiftUI gives the Tab key only to a view that takes the focus itself. It goes on to one control at once.
    override var acceptsFirstResponder: Bool { engine.canEnter && NSApp.currentEvent?.type != .leftMouseDown }
    override func becomeFirstResponder() -> Bool {
        DispatchQueue.main.async { [self] in if window?.firstResponder === self { engine.enter() } }
        return super.becomeFirstResponder()
    }
    /// The wheel over the bar moves the text too.
    override func scrollWheel(with event: NSEvent) { engine.scroll.scrollWheel(with: event) }
}

/// How high a text is. One TextKit 1 stack for all rows.
@MainActor private final class Ruler {
    private let storage = NSTextStorage(), layout = NSLayoutManager(), container = NSTextContainer(size: .zero)
    private let style = OSTextStyle.prose.attributes(OSColor.Neutral.foreground)

    init() {
        container.lineFragmentPadding = 0
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
    }

    func height(_ text: String, width: CGFloat) -> CGFloat {
        container.size = NSSize(width: width, height: .greatestFiniteMagnitude)
        storage.setAttributedString(NSAttributedString(string: text, attributes: style))
        layout.ensureLayout(for: container)
        // The used rect also counts the offset of the baseline, and SwiftUI does not.
        var lines = 0, glyph = 0
        while glyph < layout.numberOfGlyphs {
            var line = NSRange()
            layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: &line)
            (lines, glyph) = (lines + 1, NSMaxRange(line))
        }
        if layout.extraLineFragmentTextContainer != nil { lines += 1 }
        return CGFloat(max(lines, 1)) * OSTextStyle.prose.lineHeight - TurnView.slack
    }
}

/// One row: who, what and when.
@MainActor final class TurnView: NSView {
    /// The margin of the page at both sides.
    static let side = OSSpace.space5
    var onName: (String) -> Void = { _ in }, onTime: (String) -> Void = { _ in }
    /// The turn, and whether it is its time.
    var onMove: (String, Bool, TranscriptEngine.Move) -> Void = { _, _, _ in }, onFocus: (String, Bool) -> Void = { _, _ in }
    func button(time isTime: Bool) -> RowButton { isTime ? time : name }
    var nameBox: NSRect { name.frame }
    private let name = NameButton(), time = TimeButton(), text: TurnText
    private var turn: TranscriptTurn?

    override var isFlipped: Bool { true }

    /// The space of a line that is more than its font. SwiftUI puts it only between lines, and AppKit half of it above the first and half below the last.
    static let slack: CGFloat = 2 * ((OSTextStyle.prose.attributes(OSColor.Neutral.foreground)[.baselineOffset] as? CGFloat) ?? 0)

    static func textWidth(_ row: CGFloat) -> CGFloat { max(OSSize.controlXs, row - 2 * side - OSTranscript.speakerColumn - OSTranscript.timeColumn - 2 * OSTranscript.columnGap - 2 * OSTranscript.textInset.width) }

    init() {
        // By hand, so that it is TextKit 1.
        let storage = NSTextStorage(), layout = NSLayoutManager(), container = NSTextContainer(size: NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        container.widthTracksTextView = true
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        text = TurnText(frame: .zero, textContainer: container)
        super.init(frame: .zero)
        (text.isEditable, text.isSelectable, text.drawsBackground) = (false, true, false)
        text.textContainerInset = .zero
        text.isVerticallyResizable = false
        name.press = { [weak self] in if let self, let turn { onName(turn.id) } }
        time.press = { [weak self] in if let self, let turn { onTime(turn.id) } }
        for (button, isTime) in [(name as RowButton, false), (time, true)] {
            button.move = { [weak self] way in if let self, let turn { onMove(turn.id, isTime, way) } }
            button.onFocus = { [weak self] in if let self, let turn { onFocus(turn.id, isTime) } }
        }
        [name, text, time].forEach(addSubview)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
    }
    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    /// The row shows another turn now.
    override func prepareForReuse() {
        super.prepareForReuse()
        [name, time].forEach { $0.leave() }
    }
    func enable(_ on: Bool) {
        (name.blocked, time.blocked, text.isSelectable) = (!on, !on, on)
    }

    func show(_ new: TranscriptTurn, plays: Bool) {
        if new.text != turn?.text || new.state.ink != turn?.state.ink {
            text.textStorage?.setAttributedString(NSAttributedString(string: new.text, attributes: OSTextStyle.prose.attributes(new.state.ink)))
        }
        text.selectedTextAttributes = [.backgroundColor: OSColor.Focus.border.nsColor]
        turn = new
        alphaValue = new.state.opacity
        let seconds = Int(new.startMs / 1_000), playing = new.state == .playing
        name.show(new.name, new.speaker, action: new.nameAction, selected: new.selected)
        time.show(seconds, plays: plays, playing: playing)
        setAccessibilityLabel("\(new.name), \(TimeButton.words(seconds))")
        text.setAccessibilityLabel(new.name)
        needsLayout = true
        needsDisplay = true
    }

    private var textBox: NSRect {
        let left = Self.side + OSTranscript.speakerColumn + OSTranscript.columnGap
        return NSRect(x: left, y: 0, width: max(0, bounds.width - Self.side - left - OSTranscript.columnGap - OSTranscript.timeColumn), height: bounds.height)
    }

    override func layout() {
        super.layout()
        let size = min(name.wanted, OSTranscript.speakerColumn)
        name.frame = NSRect(x: Self.side + OSTranscript.speakerColumn - size, y: OSTranscript.sideInset, width: size, height: OSSize.controlXs)
        let inside = textBox.insetBy(dx: OSTranscript.textInset.width, dy: OSTranscript.textInset.height)
        text.lays = true
        defer { text.lays = false }
        text.frame = NSRect(x: inside.minX, y: inside.minY - Self.slack / 2, width: inside.width, height: inside.height + Self.slack)
        time.frame = NSRect(x: bounds.width - Self.side - OSTranscript.timeColumn, y: OSTranscript.sideInset, width: OSTranscript.timeColumn, height: OSSize.controlXs)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let state = turn?.state else { return }
        if let fill = state.fill {
            fill.nsColor.setFill()
            NSBezierPath(roundedRect: textBox, xRadius: OSTranscript.radius, yRadius: OSTranscript.radius).fill()
        }
        if let line = state.line {
            let half = OSTranscript.lineWidth / 2
            let path = NSBezierPath(roundedRect: textBox.insetBy(dx: half, dy: half), xRadius: OSTranscript.radius, yRadius: OSTranscript.radius)
            path.lineWidth = OSTranscript.lineWidth
            line.nsColor.setStroke()
            path.stroke()
        }
    }
}

/// The mouse selects it, and the Tab key goes past it.
@MainActor private final class TurnText: NSTextView {
    override var canBecomeKeyView: Bool { false }
    /// A new size makes AppKit scroll to the cursor, and the whole transcript would jump.
    var lays = false
    override func scrollToVisible(_ rect: NSRect) -> Bool { lays ? false : super.scrollToVisible(rect) }
}

/// A control of a row that draws itself: hover, focus and a click with the mouse, the space bar or VoiceOver.
@MainActor class RowButton: NSView {
    var isEnabled = true
    /// A modal is over it.
    var blocked = false { didSet { if blocked { hover = false } } }
    private var works: Bool { isEnabled && !blocked }
    var press: () -> Void = {}
    private(set) var hover = false { didSet { if hover != oldValue { needsDisplay = true } } }

    override var isFlipped: Bool { true }
    /// As each button of macOS: a click with the mouse does not take the focus.
    override var acceptsFirstResponder: Bool { works && NSApp.currentEvent?.type != .leftMouseDown }
    override var canBecomeKeyView: Bool { works && super.canBecomeKeyView }
    var move: (TranscriptEngine.Move) -> Void = { _ in }, onFocus: () -> Void = {}
    override func becomeFirstResponder() -> Bool { needsDisplay = true; onFocus(); return super.becomeFirstResponder() }
    override func resignFirstResponder() -> Bool { needsDisplay = true; return super.resignFirstResponder() }
    var focused: Bool { window?.firstResponder === self && window?.isKeyWindow == true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow], owner: self))
        // The text moved under the pointer, and then no event comes.
        if hover, let window, !bounds.contains(convert(window.mouseLocationOutsideOfEventStream, from: nil)) { hover = false }
    }
    func leave() { hover = false }
    override func mouseEntered(with event: NSEvent) { hover = works }
    override func mouseExited(with event: NSEvent) { hover = false }
    override func mouseDown(with event: NSEvent) { if !works { super.mouseDown(with: event) } }
    override func mouseUp(with event: NSEvent) { if works, bounds.contains(convert(event.locationInWindow, from: nil)) { press() } }
    override func keyDown(with event: NSEvent) {
        guard works, let window, event.modifierFlags.isDisjoint(with: [.command, .control, .option]) else { return super.keyDown(with: event) }
        let way: TranscriptEngine.Move? = switch event.specialKey {
        case .upArrow: .up
        case .downArrow: .down
        case .leftArrow: .left
        case .rightArrow: .right
        case .home: .first
        case .end: .last
        default: nil
        }
        if let way { return move(way) }
        if event.specialKey == .carriageReturn || event.specialKey == .enter || event.charactersIgnoringModifiers == " " { return press() }
        guard event.keyCode == 48 else { return super.keyDown(with: event) } // 48: Tab. It leaves the table, and what comes next belongs to SwiftUI.
        var host = superview
        while let view = host, !(view is TranscriptHost) { host = view.superview }
        if let host { event.modifierFlags.contains(.shift) ? window.selectKeyView(preceding: host) : window.selectKeyView(following: host) }
    }
    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { isEnabled ? .button : .staticText }
    override func accessibilityPerformPress() -> Bool { if works { press() }; return works }

    /// The blue line of the one control with the focus.
    func drawFocus(_ path: NSBezierPath) {
        guard focused else { return }
        path.lineWidth = OSSize.focusRing
        OSColor.Focus.ring.nsColor.setStroke()
        path.stroke()
    }
}

/// OSSpeakerBadge for a row of AppKit.
@MainActor private final class NameButton: RowButton {
    private var title = NSAttributedString(), speaker = OSSpeaker.unknown, selected = false
    private var dot: CGFloat { speaker == .unknown ? 0 : OSTranscript.dotSize }
    private var gap: CGFloat { speaker == .unknown ? 0 : OSSpace.space1 }
    var wanted: CGFloat { ceil(title.size().width) + dot + gap + 2 * OSSpace.space2 }

    func show(_ name: String, _ who: OSSpeaker, action: String, selected on: Bool) {
        selected = on
        var style = OSTextStyle.label.attributes(on ? OSColor.Focus.ink : who.ink)
        let paragraph = (style[.paragraphStyle] as? NSParagraphStyle)?.mutableCopy() as? NSMutableParagraphStyle ?? NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byTruncatingTail
        style[.paragraphStyle] = paragraph
        (title, speaker, isEnabled) = (NSAttributedString(string: name, attributes: style), who, !action.isEmpty)
        toolTip = action.isEmpty ? name : action
        setAccessibilityLabel(action.isEmpty ? name : action)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let half = OSSize.hairline / 2, box = bounds.insetBy(dx: half, dy: half)
        let capsule = NSBezierPath(roundedRect: box, xRadius: box.height / 2, yRadius: box.height / 2)
        (selected ? OSColor.Focus.wash : hover ? OSColor.Neutral.secondary : OSColor.Neutral.surface).nsColor.setFill()
        capsule.fill()
        capsule.lineWidth = OSSize.hairline
        (selected ? OSColor.Focus.border : OSColor.Neutral.border).nsColor.setStroke()
        capsule.stroke()
        if speaker != .unknown {
            speaker.ink.nsColor.setFill()
            NSBezierPath(ovalIn: NSRect(x: OSSpace.space2, y: (bounds.height - dot) / 2, width: dot, height: dot)).fill()
        }
        let left = OSSpace.space2 + dot + gap, size = title.size()
        title.draw(with: NSRect(x: left, y: (bounds.height - size.height) / 2, width: bounds.width - left - OSSpace.space2, height: size.height), options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine])
        drawFocus(capsule)
    }
}

/// OSTimeButton for a row of AppKit.
@MainActor private final class TimeButton: RowButton {
    private var text = "", playing = false
    /// One of each for all rows. They follow light and dark.
    private static let icons = [OSSymbol.play.nsImage(size: OSTranscript.timeIconSize, ink: OSColor.Neutral.mutedForeground), OSSymbol.pause.nsImage(size: OSTranscript.timeIconSize, ink: OSColor.Focus.ink)]

    static func words(_ seconds: Int) -> String { Duration.seconds(seconds).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .wide)) }

    func show(_ seconds: Int, plays: Bool, playing now: Bool) {
        let (hours, rest) = (seconds / 3_600, seconds % 3_600)
        text = hours > 0 ? String(format: "%d:%02d:%02d", hours, rest / 60, rest % 60) : String(format: "%02d:%02d", rest / 60, rest % 60)
        (playing, isEnabled) = (now, plays)
        let label = plays ? now ? "Stop" : "Play from \(Self.words(seconds))" : Self.words(seconds)
        toolTip = plays ? label : nil
        setAccessibilityLabel(label)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        // Blue and not coral: this is playback.
        let ink = playing ? OSColor.Focus.ink : hover ? OSColor.Neutral.foreground : OSColor.Neutral.mutedForeground
        let title = NSAttributedString(string: text, attributes: OSTextStyle.monoLabel.attributes(ink)), size = title.size()
        let left = bounds.width - ceil(size.width)
        title.draw(at: NSPoint(x: left, y: (bounds.height - size.height) / 2))
        if isEnabled {
            let image = Self.icons[playing ? 1 : 0], side = OSTranscript.timeIconSize
            image.draw(in: NSRect(x: left - OSSpace.space1 - side + (side - image.size.width) / 2, y: (bounds.height - image.size.height) / 2, width: image.size.width, height: image.size.height), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
        }
        drawFocus(NSBezierPath(roundedRect: bounds.insetBy(dx: OSSize.focusRing / 2, dy: OSSize.focusRing / 2), xRadius: OSRadius.xs, yRadius: OSRadius.xs))
    }
}
