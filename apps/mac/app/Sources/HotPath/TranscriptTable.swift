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
    var text: String
    var startMs: Int64
    var state = OSTranscriptState.normal
}

/// A long transcript. SwiftUI is too slow for hundreds of turns, so AppKit draws it: a table that makes only the rows in sight, and TextKit 1 for the text.
/// The measures, colors and fonts are those of OSTranscriptRow.
struct TranscriptTable: NSViewRepresentable {
    let turns: [TranscriptTurn]
    /// False: there is no sound, so the time is no button.
    let plays: Bool
    /// The turn to show. A new number shows the same one again.
    var target: (id: String, number: Int)?
    let onName: (String, NSView) -> Void
    let onTime: (String) -> Void

    func makeCoordinator() -> Engine { Engine() }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.scroll }
    func updateNSView(_ view: NSScrollView, context: Context) {
        let table = context.coordinator
        (table.onName, table.onTime) = (onName, onTime)
        table.show(turns, plays: plays)
        if let target, table.shown != target.number { table.shown = target.number; table.go(to: target.id) }
    }
}

extension TranscriptTable {
    @MainActor final class Engine: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        let scroll = NSScrollView(), table = NSTableView()
        var onName: (String, NSView) -> Void = { _, _ in }, onTime: (String) -> Void = { _ in }
        var shown = 0
        private(set) var turns: [TranscriptTurn] = []
        private var plays = false
        private let ruler = Ruler()
        private var width: CGFloat = 0
        private var placed = false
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
            (table.dataSource, table.delegate) = (self, self)
            scroll.documentView = table
            scroll.drawsBackground = false
            scroll.automaticallyAdjustsContentInsets = false // the title bar of the window is not above it
            scroll.hasVerticalScroller = true
            scroll.contentView.postsFrameChangedNotifications = true
            NotificationCenter.default.addObserver(self, selector: #selector(resized), name: NSView.frameDidChangeNotification, object: scroll.contentView)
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
                for row in changed { (table.view(atColumn: 0, row: row, makeIfNecessary: false) as? TurnView)?.show(new[row], plays: now) }
                return
            }
            measure()
            table.reloadData()
        }

        func go(to id: String) {
            guard let row = turns.firstIndex(where: { $0.id == id }) else { return }
            let place = table.rect(ofRow: row), room = scroll.contentView.bounds.height
            scroll.contentView.scroll(to: NSPoint(x: 0, y: min(max(0, place.midY - room / 2), max(0, table.frame.height - room))))
            scroll.reflectScrolledClipView(scroll.contentView)
        }

        /// The turn at the top stays there, also when all heights change.
        @objc private func resized() {
            let room = scroll.contentView.bounds
            // SwiftUI gives the view its size in steps, and in between AppKit scrolls to the end.
            defer { if !placed, room.height > 0, width > 0 { placed = true; DispatchQueue.main.async { [self] in if shown == 0 { scroll.contentView.scroll(to: .zero); scroll.reflectScrolledClipView(scroll.contentView) } } } }
            let new = room.width
            guard new > 0, new != width else { return }
            // At the first layout there is no place to keep.
            let top = heights.isEmpty || scroll.contentView.bounds.minY <= 0 ? 0 : table.row(at: NSPoint(x: 0, y: scroll.contentView.bounds.minY))
            heights = []
            measure()
            table.noteHeightOfRows(withIndexesChanged: IndexSet(turns.indices))
            if top > 0 { scroll.contentView.scroll(to: NSPoint(x: 0, y: table.rect(ofRow: top).minY)) }
        }

        private func measure() {
            width = scroll.contentView.bounds.width
            guard width > 0, heights.count != turns.count else { return }
            table.tableColumns[0].width = width
            let text = TurnView.textWidth(width)
            heights = turns.map { max(ruler.height($0.text, width: text) + 2 * OSTranscript.textInset.height, OSSize.controlXs + OSTranscript.sideInset) }
        }

        func numberOfRows(in tableView: NSTableView) -> Int { turns.count }
        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat { heights.indices.contains(row) ? heights[row] : OSSize.controlXs }
        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { false }
        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let kind = NSUserInterfaceItemIdentifier("turn")
            let view = tableView.makeView(withIdentifier: kind, owner: nil) as? TurnView ?? TurnView()
            view.identifier = kind
            view.onName = { [weak self] id, place in self?.onName(id, place) }
            view.onTime = { [weak self] in self?.onTime($0) }
            view.show(turns[row], plays: plays)
            return view
        }
    }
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
    var onName: (String, NSView) -> Void = { _, _ in }, onTime: (String) -> Void = { _ in }
    private let name = NameButton(), time = TimeButton(), text: NSTextView
    private var turn: TranscriptTurn?

    override var isFlipped: Bool { true }

    /// The space of a line that is more than its font. SwiftUI puts it only between lines, and AppKit half of it above the first and half below the last.
    static let slack: CGFloat = 2 * ((OSTextStyle.prose.attributes(OSColor.Neutral.foreground)[.baselineOffset] as? CGFloat) ?? 0)

    static func textWidth(_ row: CGFloat) -> CGFloat { max(OSSize.controlXs, row - OSTranscript.speakerColumn - OSTranscript.timeColumn - 2 * OSTranscript.columnGap - 2 * OSTranscript.textInset.width) }

    init() {
        // By hand, so that it is TextKit 1.
        let storage = NSTextStorage(), layout = NSLayoutManager(), container = NSTextContainer(size: NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        container.widthTracksTextView = true
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        text = NSTextView(frame: .zero, textContainer: container)
        super.init(frame: .zero)
        (text.isEditable, text.isSelectable, text.drawsBackground) = (false, true, false)
        text.textContainerInset = .zero
        text.isVerticallyResizable = false
        name.press = { [weak self] in if let self, let turn { onName(turn.id, name) } }
        time.press = { [weak self] in if let self, let turn { onTime(turn.id) } }
        [name, text, time].forEach(addSubview)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
    }
    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    func show(_ new: TranscriptTurn, plays: Bool) {
        if new.text != turn?.text || new.state.ink != turn?.state.ink {
            text.textStorage?.setAttributedString(NSAttributedString(string: new.text, attributes: OSTextStyle.prose.attributes(new.state.ink)))
        }
        text.selectedTextAttributes = [.backgroundColor: OSColor.Focus.border.nsColor]
        turn = new
        alphaValue = new.state.opacity
        let seconds = Int(new.startMs / 1_000), playing = new.state == .playing
        name.show(new.name, new.speaker, action: new.nameAction)
        time.show(seconds, plays: plays, playing: playing)
        setAccessibilityLabel("\(new.name), \(TimeButton.words(seconds))")
        text.setAccessibilityLabel(new.name)
        needsLayout = true
        needsDisplay = true
    }

    private var textBox: NSRect {
        let left = OSTranscript.speakerColumn + OSTranscript.columnGap
        return NSRect(x: left, y: 0, width: max(0, bounds.width - left - OSTranscript.columnGap - OSTranscript.timeColumn), height: bounds.height)
    }

    override func layout() {
        super.layout()
        let size = min(name.wanted, OSTranscript.speakerColumn)
        name.frame = NSRect(x: OSTranscript.speakerColumn - size, y: OSTranscript.sideInset, width: size, height: OSSize.controlXs)
        let inside = textBox.insetBy(dx: OSTranscript.textInset.width, dy: OSTranscript.textInset.height)
        text.frame = NSRect(x: inside.minX, y: inside.minY - Self.slack / 2, width: inside.width, height: inside.height + Self.slack)
        time.frame = NSRect(x: bounds.width - OSTranscript.timeColumn, y: OSTranscript.sideInset, width: OSTranscript.timeColumn, height: OSSize.controlXs)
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

/// A control of a row that draws itself: hover, focus and a click with the mouse, the space bar or VoiceOver.
@MainActor class RowButton: NSView {
    var isEnabled = true
    var press: () -> Void = {}
    private(set) var hover = false { didSet { if hover != oldValue { needsDisplay = true } } }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { isEnabled }
    override var canBecomeKeyView: Bool { isEnabled && super.canBecomeKeyView }
    override func becomeFirstResponder() -> Bool { needsDisplay = true; return super.becomeFirstResponder() }
    override func resignFirstResponder() -> Bool { needsDisplay = true; return super.resignFirstResponder() }
    var focused: Bool { window?.firstResponder === self && window?.isKeyWindow == true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInKeyWindow], owner: self))
    }
    override func mouseEntered(with event: NSEvent) { hover = isEnabled }
    override func mouseExited(with event: NSEvent) { hover = false }
    override func mouseDown(with event: NSEvent) { if !isEnabled { super.mouseDown(with: event) } }
    override func mouseUp(with event: NSEvent) { if isEnabled, bounds.contains(convert(event.locationInWindow, from: nil)) { press() } }
    override func keyDown(with event: NSEvent) { if isEnabled, event.charactersIgnoringModifiers == " " { press() } else { super.keyDown(with: event) } }
    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { isEnabled ? .button : .staticText }
    override func accessibilityPerformPress() -> Bool { if isEnabled { press() }; return isEnabled }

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
    private var title = NSAttributedString(), speaker = OSSpeaker.unknown
    private var dot: CGFloat { speaker == .unknown ? 0 : OSTranscript.dotSize }
    private var gap: CGFloat { speaker == .unknown ? 0 : OSSpace.space1 }
    var wanted: CGFloat { ceil(title.size().width) + dot + gap + 2 * OSSpace.space2 }

    func show(_ name: String, _ who: OSSpeaker, action: String) {
        var style = OSTextStyle.label.attributes(who.ink)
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
        (hover ? OSColor.Neutral.secondary : OSColor.Neutral.surface).nsColor.setFill()
        capsule.fill()
        capsule.lineWidth = OSSize.hairline
        OSColor.Neutral.border.nsColor.setStroke()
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
