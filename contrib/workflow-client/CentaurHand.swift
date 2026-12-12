import AppKit

// Only pass the two identifiers to a fixed local command. In particular, a
// link cannot supply an origin, a Rex session name, a path or shell arguments.
struct Target {
    let run: String
    let hand: String

    init?(_ input: String) {
        guard input.range(
            of: #"\Acentaur-hand://attach/[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}/hnd_[0-9a-f]{12}\z"#,
            options: .regularExpression
        ) != nil else { return nil }
        let parts = input.split(separator: "/")
        run = String(parts[2])
        hand = String(parts[3])
    }
}

@MainActor
final class Handler: NSObject, NSApplicationDelegate {
    var received = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        if !received { NSApp.terminate(nil) }
    }

    func application(_ app: NSApplication, open urls: [URL]) {
        received = true
        defer { app.terminate(nil) }
        guard urls.count == 1, let target = Target(urls[0].absoluteString) else { return }
        app.activate(ignoringOtherApps: true)
        let prompt = NSAlert()
        prompt.messageText = "Open \(target.hand) in Rex?"
        prompt.informativeText = "Run \(target.run)\nThis opens a shell in the agent’s workspace."
        prompt.addButton(withTitle: "Connect")
        prompt.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        guard prompt.runModal() == .alertFirstButtonReturn else { return }

        let bin = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin")
        let process = Process()
        process.executableURL = bin.appendingPathComponent("rex")
        process.arguments = ["window", "new", "Centaur \(target.run.prefix(7))", "--shell", "none",
                             "--", bin.appendingPathComponent("centaur").path, "attach",
                             target.run, "--hand", target.hand]
        do {
            try process.run()
            process.waitUntilExit()
            if process.terminationStatus == 0 {
                NSWorkspace.shared.open(URL(fileURLWithPath: "/Applications/Rex.app"))
                return
            }
        } catch {}
        let alert = NSAlert()
        alert.messageText = "Rex could not open the terminal."
        alert.informativeText = "In your preferred session, run centaur attach \(target.run) --hand \(target.hand)"
        alert.runModal()
    }
}

if CommandLine.arguments.count == 3 && CommandLine.arguments[1] == "--check-link" {
    exit(Target(CommandLine.arguments[2]) == nil ? 1 : 0)
}
let app = NSApplication.shared
let handler = Handler()
app.delegate = handler
app.setActivationPolicy(.accessory)
app.run()
