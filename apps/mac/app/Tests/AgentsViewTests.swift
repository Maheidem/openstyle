import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// The settings of the AI apps, the last step of the first run, and the help. The commands of the apps are false ones in a folder of the test.
@MainActor final class AgentsViewTests: XCTestCase {
    private var screen: Screen!, folder: URL!
    private var app: AppModel { screen.model }
    private var model: AgentsModel { app.agents }
    private var view: NSView { screen.app.window!.contentView! }

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appending(path: "agents-\(UUID().uuidString.prefix(8))")
        for name in ["bin", "pi"] { try FileManager.default.createDirectory(at: folder.appending(path: name), withIntermediateDirectories: true) }
        // A real path of an app is long too.
        let program = "/Applications/Openstyle Native Dev.app/Contents/Resources/mcp/openstyle-mcp"
        let data = "/Users/ana/Library/Application Support/Openstyle Native Dev for the tests of the new version/data of the first week"
        screen = try Screen(Programs(agents: AgentProgram(name: "openstyle", program: program, args: ["--user-data", data], path: "\(folder.path)/bin:/usr/bin:/bin", pi: "\(folder.path)/pi")))
    }
    override func tearDown() async throws {
        await screen.app.end()
        screen.close()
        try? FileManager.default.removeItem(at: folder)
    }

    /// It keeps one entry, as the real command does. The file `broken` makes each change fail.
    private func install(_ app: AgentApp, other: Bool = false) throws {
        let name = switch app { case .claude: "claude"; case .pi: "pi"; case .codex: "codex" }
        let text = """
        #!/usr/bin/python3 -I
        import json, os, sys, time
        here, name, args = \(pythonText(folder.path)), "\(name)", sys.argv[1:]
        file = f"{here}/pi/mcp.json" if name == "pi" else f"{here}/{name}.json"
        entry = json.load(open(file))["mcpServers"].get("openstyle") if os.path.exists(file) else None
        def save(value): json.dump({"mcpServers": {"openstyle": value} if value else {}}, open(file, "w"))
        if args[1] == "get":
            if not entry: sys.exit(1)
            print("  Command: " + entry["command"] if name == "claude" else json.dumps({"transport": entry}))
            sys.exit()
        if os.path.exists(f"{here}/broken"): sys.exit(1)
        if args[1] == "add-json": save(json.loads(args[5]))
        elif args[1] == "add": save({"command": args[4]})
        else: save(None)
        """
        let file = folder.appending(path: "bin/\(name)")
        try text.write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        if other { try #"{"mcpServers":{"openstyle":{"command":"/other/openstyle-mcp"}}}"#.write(to: folder.appending(path: app == .pi ? "pi/mcp.json" : "\(name).json"), atomically: true, encoding: .utf8) }
    }
    private func pythonText(_ text: String) -> String { "\"\(text)\"" }
    private func set(broken: Bool) throws {
        let file = folder.appending(path: "broken")
        if broken { try Data().write(to: file) } else { try FileManager.default.removeItem(at: file) }
    }

    private func words() -> [String] { view.settle(); return view.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } }
    private func says(_ text: String, _ there: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        let all = words()
        XCTAssertEqual(all.contains { $0.contains(text) }, there, "“\(text)” in \(all)", file: file, line: line)
    }
    private func can(_ label: String) -> Bool { view.settle(); return view.voices.contains { $0.label == label && $0.isControl && $0.enabled } }
    private func rest() async { await screen.until("the commands ended") { !self.model.looks && self.model.rows?.contains(where: \.isBusy) != true }; view.settle() }
    /// All of the settings at once.
    private func tall(_ on: Bool = true) { screen.app.window!.setContentSize(NSSize(width: 1_080, height: on ? 3_000 : 720)); view.settle() }
    /// The section of the agents, in the normal window and in the smallest one.
    private func section(_ name: String, in window: NSWindow? = nil) throws {
        let window = window ?? screen.app.window!, view = window.contentView!
        for (size, more) in [(NSSize(width: 1_080, height: 720), ""), (NSSize(width: 760, height: 480), "-small")] {
            window.setContentSize(size)
            view.settle()
            func all(_ x: NSView) -> [NSView] { [x] + x.subviews.flatMap(all) }
            let scroll = try XCTUnwrap(all(view).compactMap { $0 as? NSScrollView }.max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) })
            let title = try XCTUnwrap(view.voices.first { $0.label.lowercased() == "agents (mcp)" || $0.value.lowercased() == "agents (mcp)" })
            let top = window.convertToScreen(view.frame).maxY - title.frame.maxY
            var origin = scroll.contentView.bounds.origin
            origin.y += top - 24
            scroll.contentView.scroll(to: origin)
            scroll.reflectScrolledClipView(scroll.contentView)
            view.settle()
            try view.picture(name + more)
        }
        tall()
    }
    private func small(_ name: String) throws {
        for (size, more) in [(NSSize(width: 1_080, height: 720), ""), (NSSize(width: 760, height: 480), "-small")] {
            screen.app.window!.setContentSize(size)
            view.settle()
            try view.picture(name + more)
        }
    }

    func testAddAndRemove() async throws {
        try install(.claude)
        try install(.pi, other: true)
        XCTAssertNil(model.rows, "nothing looks before a screen asks")
        app.page = .settings
        tall()
        await screen.until("the rows") { self.model.rows != nil }
        await rest()
        XCTAssertEqual(model.rows?.map(\.state), [.notAdded, .other, .notFound])
        says("Lets AI apps on this Mac work with Openstyle."); says("but it cannot check that they did"); says("its provider gets what the app reads")
        says("Ready"); says("Another Openstyle is added here."); says("Not found on this Mac. Install it, then press Check again.")
        for control in view.voices where control.isControl { XCTAssertFalse(control.label.isEmpty, "a control without a name") }
        try section("agents-on")

        view.press("Add to Claude Code")
        await rest()
        says("Start a new Claude Code session to load it.")
        view.press("Use this one in pi")
        await rest()
        says("Run /reload in pi to load it."); says("Another Openstyle", false)
        try install(.codex)
        view.press("Check again")
        await rest()
        XCTAssertTrue(can("Add to Codex"))
        try section("agents-added")

        // The two faults, each with its command.
        try set(broken: true)
        view.press("Add to Codex")
        await rest()
        view.press("Remove from Claude Code")
        await rest()
        says("Openstyle could not add itself. Run this command in Terminal."); says("Openstyle could not remove itself. Run this command in Terminal.")
        says("claude mcp remove -s user openstyle")
        let command = try XCTUnwrap(model.rows?.last?.add)
        XCTAssertGreaterThan(command.count, 200)
        says(command)
        try section("agents-faults")
        view.press("Copy the command for Codex")
        XCTAssertEqual(screen.mac.board.string(forType: .string), command)
        try set(broken: false)
        model.add(.codex)
        await rest()
        XCTAssertEqual(model.rows?.map(\.state), [.added, .added, .added])
        says("could not add itself", false)
        model.remove(.claude)
        await rest()
        XCTAssertEqual(model.rows?.first?.state, .notAdded)
        says("could not remove itself", false)
    }

    func testTheSwitchAndTheDoor() async throws {
        try install(.claude)
        try install(.pi)
        app.page = .settings
        tall()
        await screen.until("the rows") { self.model.rows != nil }
        model.add(.pi)
        await rest()
        model.set(on: false)
        XCTAssertEqual(try app.core.setting(key: "mcp_enabled"), "false")
        says("Turn on Agent access first."); says("Ready", false)
        XCTAssertFalse(can("Add to Claude Code"))
        XCTAssertTrue(can("Remove from pi"))
        try section("agents-off")
        model.set(on: true)
        XCTAssertTrue(can("Add to Claude Code"))
        tall(false)

        // A file is in the place of the folder of the socket.
        let core = screen.app.core!, place = screen.dir.appending(path: "agents")
        await Task.detached { core.stop() }.value
        try FileManager.default.removeItem(at: place)
        try Data().write(to: place)
        let second = AppDelegate()
        try second.begin(screen.dir, MemorySecrets(), screen.mac.devices)
        let other = second.model!
        other.finishSetup()
        other.page = .settings
        second.window!.setContentSize(NSSize(width: 1_080, height: 3_000))
        let view = second.window!.contentView!
        view.settle()
        XCTAssertEqual(other.agents.fault, "AI apps cannot reach Openstyle now. Try again. If it stays like this, start Openstyle again.")
        XCTAssertFalse(view.voices.contains { $0.label == "Ready" || $0.value == "Ready" })
        try section("agents-door", in: second.window)
        second.window!.setContentSize(NSSize(width: 1_080, height: 3_000))
        try FileManager.default.removeItem(at: place)
        view.press("Try again")
        XCTAssertNil(other.agents.fault)
        await second.end()
        second.window?.orderOut(nil)
        second.tray.panel.close()
    }

    func testTheFirstRun() async throws {
        app.setup = .permissions
        XCTAssertFalse(model.looks || model.rows != nil)
        app.setup = .model
        await screen.until("the rows") { self.model.rows != nil }
        app.setup = .ready
        says("Use it with your AI apps", false)
        try small("setup-ready-none")
        try install(.claude)
        try install(.pi)
        model.look()
        await rest()
        says("Use it with your AI apps"); says("Optional. Found on this Mac: Claude Code, pi.")
        XCTAssertTrue(can("Open Openstyle"))
        try small("setup-ready-agents")
        view.press("Set up…")
        says("but it cannot check that they did"); says("Not found on this Mac.")
        try small("setup-agents")
        view.press("Add to pi")
        await rest()
        says("Run /reload in pi to load it.")
        view.press("Done")
        XCTAssertFalse(model.shows)
    }

    func testTheHelp() throws {
        app.settings.set(asksAnywhere: true)
        app.page = .help
        says("Hold it while you speak."); says("Ask from any app"); says("⌃ ⌥"); says("⌘ 6")
        try small("help")
        app.settings.set(toggles: true)
        app.settings.set(hotkey: try XCTUnwrap(OSHotkey(accelerator: "Command+Shift+J")))
        says("Press it to start, and press it again to stop."); says("⌘ ⇧ J")
        view.press("Report an issue on GitHub")
        XCTAssertEqual(screen.mac.done.last, "open new")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 1_400))
        says("Openstyle \(AppDelegate.version)")
        try view.picture("help-all")
        view.press("Change in Settings")
        XCTAssertEqual(app.page, .settings)
    }

    /// Each page is in the sidebar, also in the smallest window.
    func testTheSidebar() throws {
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        let bounds = view.window!.convertToScreen(view.frame)
        for page in Page.allCases {
            let item = try XCTUnwrap(view.voices.first { $0.label == page.title && $0.isControl }, page.title)
            XCTAssertTrue(bounds.contains(item.frame), "\(page.title) \(item.frame) in \(bounds)")
        }
        let menu = Menus.make(screen.app)
        XCTAssertEqual(menu.items.last?.submenu?.items.map(\.title), ["Openstyle Help"])
        XCTAssertEqual(menu.items.flatMap { $0.submenu?.items ?? [] }.first { $0.title == "Import" }?.keyEquivalent, "6")
        for page in [Page.importing, .help] { app.page = page; view.settle(); try small("sidebar-\(page.title.lowercased())") }
    }
}
