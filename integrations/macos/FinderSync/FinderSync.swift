// KoopaGit Finder Sync extension.
//
// Thin by design (see CLAUDE.md): statuses and menus come from the bundled
// `koopagit-shell` helper; clicking a menu item asks the host app to run
// `koopagit-shell invoke ...`, so dialogs run outside Finder and outside the
// extension sandbox.

import Cocoa
import FinderSync

/// Deadline for `menu`, which runs on Finder's main thread.
private let MENU_TIMEOUT: TimeInterval = 5
/// Deadline for `status`, which runs on the serial status queue.
private let STATUS_TIMEOUT: TimeInterval = 10
/// How long a successful status listing is reused, counted from when the helper returned.
private let STATUS_TTL: TimeInterval = 2
/// How long a failed or timed-out listing is reused.
private let FAILURE_TTL: TimeInterval = 30
/// Most folders kept in the status cache.
private let CACHE_SIZE = 256
/// The distributed notification `koopagit-proc` posts when a command changed a
/// working tree. Its object is the working tree's root path.
private let STATUS_CHANGED = Notification.Name("dev.koopagit.StatusChanged")

/// Paths as the helper reads them with `--stdin`: UTF-8, each followed by one NUL byte.
private func pathList(_ paths: [String]) -> Data {
    var data = Data()
    for path in paths {
        data.append(contentsOf: path.utf8)
        data.append(0)
    }
    return data
}

/// The helper's output, written by the reader task before it leaves the
/// group and read only after the group is done.
private final class OutputBuffer: @unchecked Sendable {
    var data = Data()
}

/// One folder's status listing in the cache.
private struct CacheEntry {
    var expires: Date
    var lastUsed: UInt64
    var statuses: [String: String]
}

/// Overlay ids printed by `koopagit-shell status`, with badge colour and glyph
/// (same palette as the Nautilus emblems).
private let overlays: [(id: String, color: NSColor, glyph: String, label: String)] = [
    ("conflict", NSColor(srgbRed: 0.84, green: 0.23, blue: 0.29, alpha: 1), "!", "Conflicted"),
    ("modified", NSColor(srgbRed: 0.85, green: 0.51, blue: 0.17, alpha: 1), "✱", "Modified"),
    ("deleted", NSColor(srgbRed: 0.70, green: 0.11, blue: 0.16, alpha: 1), "✕", "Deleted"),
    ("readonly", NSColor(srgbRed: 0.42, green: 0.45, blue: 0.49, alpha: 1), "R", "Assume valid"),
    ("locked", NSColor(srgbRed: 0.42, green: 0.45, blue: 0.49, alpha: 1), "■", "Skip worktree"),
    ("added", NSColor(srgbRed: 0.17, green: 0.48, blue: 0.85, alpha: 1), "+", "Added"),
    ("normal", NSColor(srgbRed: 0.18, green: 0.63, blue: 0.26, alpha: 1), "✓", "Normal"),
    ("ignored", NSColor(srgbRed: 0.55, green: 0.58, blue: 0.62, alpha: 1), "∅", "Ignored"),
    ("unversioned", NSColor(srgbRed: 0.55, green: 0.58, blue: 0.62, alpha: 1), "?", "Unversioned"),
]

private func badgeImage(color: NSColor, glyph: String) -> NSImage {
    NSImage(size: NSSize(width: 64, height: 64), flipped: false) { rect in
        let circle = NSBezierPath(ovalIn: rect.insetBy(dx: 3, dy: 3))
        color.setFill()
        circle.fill()
        NSColor.white.setStroke()
        circle.lineWidth = 5
        circle.stroke()
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.boldSystemFont(ofSize: 38),
            .foregroundColor: NSColor.white,
        ]
        let text = glyph as NSString
        let size = text.size(withAttributes: attrs)
        text.draw(at: NSPoint(x: rect.midX - size.width / 2, y: rect.midY - size.height / 2), withAttributes: attrs)
        return true
    }
}

/// The user's real home directory (the sandbox redirects `HOME` to the container).
private func realHome() -> URL {
    if let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir {
        return URL(fileURLWithPath: String(cString: dir))
    }
    return FileManager.default.homeDirectoryForCurrentUser
}

class FinderSync: FIFinderSync {
    private let queue = DispatchQueue(label: "koopagit.status")
    /// directory path -> listing. Read and written only on `queue`.
    private var statusCache: [String: CacheEntry] = [:]
    /// Grows by one per cache lookup; orders entries for least-recently-used eviction.
    private var lookups: UInt64 = 0
    /// The folders Finder shows (begin/endObservingDirectory). Read and written only on `queue`.
    private var observed: Set<String> = []
    /// The invoke arrays of one menu item: the default, and those for Shift and Ctrl held.
    private struct ItemActions {
        let invoke: [String]
        let shift: [String]?
        let ctrl: [String]?
    }

    /// Invoke arrays of the last menu, indexed by NSMenuItem.tag (Finder drops representedObject).
    private var menuActions: [ItemActions] = []

    private var hostApp: URL {
        // KoopaGit.app/Contents/PlugIns/KoopaGitFinderSync.appex
        Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    }

    private var helper: URL {
        hostApp.appendingPathComponent("Contents/MacOS/koopagit-shell")
    }

    /// The app icon on the "KoopaGit" submenu, as TortoiseGit's submenu shows its logo.
    private lazy var menuIcon: NSImage? = {
        let image = NSImage(contentsOf: hostApp.appendingPathComponent("Contents/Resources/AppIcon.icns"))
        image?.size = NSSize(width: 16, height: 16)
        return image
    }()

    override init() {
        super.init()
        // A helper that exits before reading its input makes the write fail
        // with an error instead of killing the extension.
        signal(SIGPIPE, SIG_IGN)
        let controller = FIFinderSyncController.default()
        controller.directoryURLs = Set(watchedRoots())
        for o in overlays {
            controller.setBadgeImage(badgeImage(color: o.color, glyph: o.glyph), label: o.label, forBadgeIdentifier: o.id)
        }
        // Observed by name, never nil, as the sandbox requires.
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(statusChanged(_:)), name: STATUS_CHANGED, object: nil
        )
    }

    /// Finder Sync only observes configured folders: one path per line in
    /// `~/.config/koopagit/finder-roots`, defaulting to the home directory.
    private func watchedRoots() -> [URL] {
        let file = realHome().appendingPathComponent(".config/koopagit/finder-roots")
        guard let text = try? String(contentsOf: file, encoding: .utf8) else {
            return [realHome()]
        }
        let roots = text.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.hasPrefix("#") }
            .map { URL(fileURLWithPath: ($0 as NSString).expandingTildeInPath.replacingOccurrences(of: NSHomeDirectory(), with: realHome().path)) }
        return roots.isEmpty ? [realHome()] : roots
    }

    /// Runs the helper with `input` on its standard input and returns its output.
    /// Returns nil when it cannot start, exits non-zero, or misses `timeout`; a
    /// helper past its deadline gets SIGTERM, then SIGKILL one second later.
    private func runHelper(_ args: [String], input: Data? = nil, timeout: TimeInterval) -> Data? {
        let process = Process()
        process.executableURL = helper
        process.arguments = args
        var env = ProcessInfo.processInfo.environment
        env["HOME"] = realHome().path
        env["KOOPAGIT_SETTINGS"] = realHome().appendingPathComponent(".config/koopagit/settings.ini").path
        process.environment = env
        let output = Pipe()
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        let inputPipe = input == nil ? nil : Pipe()
        process.standardInput = inputPipe ?? FileHandle.nullDevice

        let done = DispatchGroup()
        let exited = DispatchSemaphore(value: 0)
        done.enter()
        process.terminationHandler = { _ in
            exited.signal()
            done.leave()
        }
        do {
            try process.run()
        } catch {
            return nil
        }
        // Write and read on separate tasks, so a helper that fills its output
        // pipe before it has read all its input cannot deadlock.
        if let input, let inputPipe {
            DispatchQueue.global().async {
                let handle = inputPipe.fileHandleForWriting
                // A write error (the helper exited early) is ignored: the exit status decides.
                try? handle.write(contentsOf: input)
                try? handle.close()
            }
        }
        let buffer = OutputBuffer()
        done.enter()
        DispatchQueue.global().async {
            buffer.data = output.fileHandleForReading.readDataToEndOfFile()
            done.leave()
        }
        if done.wait(timeout: .now() + timeout) == .timedOut {
            process.terminate()
            if exited.wait(timeout: .now() + 1) == .timedOut {
                kill(process.processIdentifier, SIGKILL)
            }
            return nil
        }
        guard process.terminationStatus == 0 else { return nil }
        return buffer.data
    }

    // MARK: - Badges

    override func requestBadgeIdentifier(for url: URL) {
        let dir = url.deletingLastPathComponent().path
        let path = url.path
        queue.async {
            // Status `none`, a path missing from the listing, or a failed call
            // clears the badge, so a stale one does not stay.
            let id = self.directoryStatus(dir)[path] ?? "none"
            FIFinderSyncController.default().setBadgeIdentifier(id == "none" ? "" : id, for: url)
        }
    }

    override func beginObservingDirectory(at url: URL) {
        let dir = url.path
        queue.async { self.observed.insert(dir) }
    }

    override func endObservingDirectory(at url: URL) {
        let dir = url.path
        queue.async { self.observed.remove(dir) }
    }

    /// `koopagit-proc` finished a command that changed the working tree at the
    /// notification's object. A notification without a root is ignored.
    @objc private func statusChanged(_ notification: Notification) {
        guard let root = notification.object as? String, !root.isEmpty else { return }
        queue.async { self.refresh(root: root) }
    }

    /// Drops the listings of the folders `root` affects and sets the badges of
    /// every entry of the affected folders Finder shows. Finder has no call that
    /// makes it ask `requestBadgeIdentifier` again. Runs on `queue`.
    private func refresh(root: String) {
        var roots = [root]
        let resolved = URL(fileURLWithPath: root).resolvingSymlinksInPath().path
        if resolved != root { roots.append(resolved) }
        for dir in statusCache.keys where isAffected(dir, roots: roots) {
            statusCache.removeValue(forKey: dir)
        }
        let controller = FIFinderSyncController.default()
        for dir in observed where isAffected(dir, roots: roots) {
            lookups += 1
            let listing = fetchStatus(dir)
            store(dir, ok: listing.ok, statuses: listing.statuses)
            for path in listing.paths {
                // As requestBadgeIdentifier decides: `none` or a missing path clears the badge.
                let id = listing.statuses[path] ?? "none"
                controller.setBadgeIdentifier(id == "none" ? "" : id, for: URL(fileURLWithPath: path))
            }
        }
    }

    /// Whether the listing of `dir` can change when the working tree at one of
    /// `roots` changes: the root itself, a folder under it, or the root's parent,
    /// which lists the root folder.
    private func isAffected(_ dir: String, roots: [String]) -> Bool {
        roots.contains { root in
            dir == root || dir.hasPrefix(root + "/") || dir == (root as NSString).deletingLastPathComponent
        }
    }

    /// The cached listing of `dir`, fetched when missing or expired. Runs on `queue`.
    private func directoryStatus(_ dir: String) -> [String: String] {
        lookups += 1
        if var entry = statusCache[dir], entry.expires > Date() {
            entry.lastUsed = lookups
            statusCache[dir] = entry
            return entry.statuses
        }
        let listing = fetchStatus(dir)
        store(dir, ok: listing.ok, statuses: listing.statuses)
        return listing.ok ? listing.statuses : [:]
    }

    /// Caches a listing fetched just now and bounds the cache. Runs on `queue`.
    private func store(_ dir: String, ok: Bool, statuses: [String: String]) {
        // Stamped now, when the helper returned, not when it started.
        let now = Date()
        statusCache[dir] = CacheEntry(
            expires: now.addingTimeInterval(ok ? STATUS_TTL : FAILURE_TTL),
            lastUsed: lookups,
            statuses: ok ? statuses : [:]
        )
        statusCache = statusCache.filter { $0.value.expires > now }
        if statusCache.count > CACHE_SIZE {
            let oldest = statusCache.sorted { $0.value.lastUsed < $1.value.lastUsed }
            for (key, _) in oldest.prefix(statusCache.count - CACHE_SIZE) {
                statusCache.removeValue(forKey: key)
            }
        }
    }

    /// (ok, listed paths, [path: overlay id]) for the entries of `dir`. A folder
    /// that cannot be listed, or a helper that fails, is a failure with no statuses.
    private func fetchStatus(_ dir: String) -> (ok: Bool, paths: [String], statuses: [String: String]) {
        guard let names = try? FileManager.default.contentsOfDirectory(atPath: dir) else {
            return (false, [], [:])
        }
        let paths = names.filter { $0 != ".git" }.map { (dir as NSString).appendingPathComponent($0) }
        if paths.isEmpty { return (true, [], [:]) }
        guard let out = runHelper(["status", "--stdin"], input: pathList(paths), timeout: STATUS_TIMEOUT) else {
            return (false, paths, [:])
        }
        var result: [String: String] = [:]
        // NUL-terminated `<id>\t<path>` records; a record that is not UTF-8 is
        // skipped on its own instead of dropping the whole listing.
        for record in out.split(separator: 0) {
            guard let text = String(data: Data(record), encoding: .utf8) else { continue }
            let parts = text.split(separator: "\t", maxSplits: 1).map(String.init)
            if parts.count == 2 { result[parts[1]] = parts[0] }
        }
        return (true, paths, result)
    }

    // MARK: - Context menu

    override func menu(for menuKind: FIMenuKind) -> NSMenu {
        let menu = NSMenu(title: "")
        menuActions = []
        let controller = FIFinderSyncController.default()
        var args = ["menu"]
        var input: Data?
        switch menuKind {
        case .contextualMenuForItems:
            let items = controller.selectedItemURLs() ?? []
            if items.isEmpty { return menu }
            args.append("--stdin")
            input = pathList(items.map(\.path))
        case .contextualMenuForContainer:
            guard let target = controller.targetedURL() else { return menu }
            args += ["--background", target.path]
        default:
            return menu
        }
        if NSEvent.modifierFlags.contains(.shift) {
            args.insert("--extended", at: 1)
        }
        guard let data = runHelper(args, input: input, timeout: MENU_TIMEOUT),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return menu }

        for node in json["top"] as? [[String: Any]] ?? [] {
            if let item = makeItem(node) { menu.addItem(item) }
        }
        if let sub = json["submenu"] as? [String: Any],
           let children = sub["children"] as? [[String: Any]], !children.isEmpty
        {
            let root = NSMenuItem(title: sub["label"] as? String ?? "KoopaGit", action: nil, keyEquivalent: "")
            root.image = menuIcon
            let submenu = NSMenu(title: root.title)
            for child in children {
                if let item = makeItem(child) { submenu.addItem(item) }
            }
            root.submenu = submenu
            menu.addItem(root)
        }
        return menu
    }

    private func makeItem(_ node: [String: Any]) -> NSMenuItem? {
        switch node["kind"] as? String {
        case "separator":
            return NSMenuItem.separator()
        case "submenu":
            let item = NSMenuItem(title: node["label"] as? String ?? "", action: nil, keyEquivalent: "")
            let submenu = NSMenu(title: item.title)
            for child in node["children"] as? [[String: Any]] ?? [] {
                if let c = makeItem(child) { submenu.addItem(c) }
            }
            item.submenu = submenu
            return item
        case "item":
            let item = NSMenuItem(title: node["label"] as? String ?? "", action: #selector(menuAction(_:)), keyEquivalent: "")
            item.toolTip = node["help"] as? String
            item.tag = menuActions.count
            menuActions.append(ItemActions(
                invoke: node["invoke"] as? [String] ?? [],
                shift: node["shiftInvoke"] as? [String],
                ctrl: node["ctrlInvoke"] as? [String]
            ))
            return item
        default:
            return nil
        }
    }

    @IBAction func menuAction(_ sender: AnyObject?) {
        guard let item = sender as? NSMenuItem, menuActions.indices.contains(item.tag) else { return }
        let actions = menuActions[item.tag]
        // The keys held at the click choose the array, as upstream's InvokeCommand.
        // Ctrl means Control or Command, as in the dialogs.
        let flags = NSEvent.modifierFlags
        let ctrlDown = flags.contains(.control) || flags.contains(.command)
        let invoke: [String]
        if ctrlDown, let ctrl = actions.ctrl {
            invoke = ctrl
        } else if flags.contains(.shift), let shift = actions.shift {
            invoke = shift
        } else {
            invoke = actions.invoke
        }
        // Run through the (unsandboxed) host app so dialogs can write to repositories.
        // Launch arguments are dropped for sandboxed callers, so the invoke array
        // travels as a request file (in our container) that the host app opens.
        let request = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("koopagit-invoke")
        do {
            try JSONSerialization.data(withJSONObject: invoke).write(to: request)
        } catch {
            NSLog("koopagit: failed to write request: \(error)")
            return
        }
        let config = NSWorkspace.OpenConfiguration()
        config.createsNewApplicationInstance = true
        config.activates = false
        NSWorkspace.shared.open([request], withApplicationAt: hostApp, configuration: config) { _, error in
            if let error {
                NSLog("koopagit: failed to launch host app: \(error)")
            }
        }
    }
}
