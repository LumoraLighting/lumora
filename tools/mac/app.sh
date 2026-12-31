#!/bin/bash
# Build the native menu with the system SDK. No runtime Swift compiler needed.
set -euo pipefail
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || { echo "Build on an Apple silicon Mac" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."
out="$PWD/target/mac"
mkdir -p "$out"
work=$(mktemp -d "$out/.app.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
app="$work/Lumora.app"
bin="$app/Contents/MacOS"
data="$app/Contents/Resources"
mkdir -p "$bin" "$data"
cp "$here/Info.plist" "$app/Contents/"
export MACOSX_DEPLOYMENT_TARGET=$(/usr/bin/plutil -extract LSMinimumSystemVersion raw "$here/Info.plist")
case ${1:-} in
  "") bash "$here/fetch.sh" "$out" ;;
  --offline) test -x "$out/runtime/bin/ffmpeg" ;;
  *) echo "Use app.sh [--offline]" >&2; exit 2 ;;
esac
cargo build --locked --offline --release -p lumora-desk --bin lumora-play --bin lumora-app
release="${CARGO_TARGET_DIR:-target}/release"
cp "$release/lumora-play" "$release/lumora-app" "$bin/"
cp -R "$out/runtime" "$data/"
# Do not ship local imports or plugin caches from a developer checkout.
git archive HEAD profiles gels plugins | tar -xf - -C "$data"
cp LICENCES.md LICENSE "$data/"
# The app delegate is compiled here to keep AppKit out of the Rust workspace.
cat > "$work/main.swift" <<'SWIFT'
import AppKit

let env = ProcessInfo.processInfo.environment
let bin = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS")
let home = URL(fileURLWithPath: env["LUMORA_HOME"] ?? NSHomeDirectory() + "/.lumora")
let quiet = env["LUMORA_NO_BROWSER"] == "1"

func program(_ name: String, _ args: [String]) -> Process {
    let child = Process()
    child.executableURL = bin.appendingPathComponent(name)
    child.arguments = args
    child.currentDirectoryURL = URL(fileURLWithPath: "/")
    child.standardInput = FileHandle.nullDevice
    return child
}

func bridge(_ action: String) -> String? {
    let control = program("lumora-app", [action])
    let output = Pipe()
    control.standardOutput = output
    control.standardError = FileHandle.nullDevice
    do { try control.run() } catch { return nil }
    control.waitUntilExit()
    guard control.terminationStatus == 0 else { return nil }
    return String(data: output.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?
        .trimmingCharacters(in: .whitespacesAndNewlines)
}

final class Menu: NSObject, NSApplicationDelegate {
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    let status = NSMenuItem(title: "Starting…", action: nil, keyEquivalent: "")
    var desk: Process?
    var page: URL?
    var checking = false
    var quitting = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        item.button?.image = NSImage(systemSymbolName: "light.beacon.max", accessibilityDescription: "Lumora")
        if item.button?.image == nil { item.button?.title = "Lumora" }
        let menu = NSMenu()
        func add(_ name: String, _ selector: Selector, _ key: String) {
            menu.addItem(withTitle: name, action: selector, keyEquivalent: key).target = self
        }
        add("Open Lumora", #selector(openPage), "o")
        menu.addItem(status)
        add("Show the log", #selector(log), "l")
        menu.addItem(.separator())
        add("Quit Lumora", #selector(quit), "q")
        item.menu = menu
        start()
        Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { _ in self.check() }
    }

    func start() {
        let child = program("lumora-play", ["--app"])
        child.terminationHandler = { process in
            DispatchQueue.main.async {
                guard self.desk === process else { return }
                self.desk = nil
                if self.quitting || process.terminationStatus == 0 || quiet {
                    NSApp.terminate(nil)
                } else { self.failed() }
            }
        }
        page = nil
        desk = child
        do { try child.run() } catch { desk = nil; failed(); return }
        DispatchQueue.main.asyncAfter(deadline: .now()+0.4) { self.check() }
    }

    func failed() {
        if quiet { exit(1) }
        let alert = NSAlert()
        alert.messageText = "The Lumora desk stopped."
        alert.informativeText = "Check that the Lumora home folder is writable. If you were sending, check the lights before starting again."
        alert.addButton(withTitle: "Restart")
        alert.addButton(withTitle: "Quit")
        if alert.runModal() == .alertFirstButtonReturn { start() }
        else { NSApp.terminate(nil) }
    }

    func check() {
        guard let child = desk, child.isRunning, !checking, !quitting else { return }
        checking = true
        DispatchQueue.global().async {
            let result = bridge("status")?.split(separator: " ")
            DispatchQueue.main.async {
                self.checking = false
                guard child === self.desk else { return }
                guard let fields = result, fields.count == 2, let port = UInt16(fields[0]) else {
                    self.status.title = "Output unknown"
                    return
                }
                self.status.title = fields[1] == "true" ? "Sending" : "Not sending"
                let first = self.page == nil
                self.page = URL(string: "http://127.0.0.1:\(port)/")
                if first && !quiet { self.openPage() }
            }
        }
    }

    @objc func openPage() {
        if let page = page { NSWorkspace.shared.open(page) } else { check() }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        openPage()
        return true
    }

    @objc func log() { NSWorkspace.shared.open(home.appendingPathComponent("logs/lumora.log")) }

    @objc func quit() { NSApp.terminate(nil) }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let child = desk, child.isRunning else { return .terminateNow }
        if quitting { return .terminateCancel }
        let current = bridge("status")
        if current?.hasSuffix(" false") != true && !quiet {
            let alert = NSAlert()
            alert.messageText = current == nil ? "Output status is unknown." : "Lumora is sending light."
            alert.informativeText = "Keep the engine sending after the desk closes, or stop output too?"
            alert.addButton(withTitle: "Cancel")
            alert.addButton(withTitle: "Keep sending")
            alert.addButton(withTitle: "Stop output")
            switch alert.runModal() {
            case .alertSecondButtonReturn: break
            case .alertThirdButtonReturn:
                guard bridge("stop") != nil else { return .terminateCancel }
            default: return .terminateCancel
            }
        }
        quitting = true
        if child.isRunning { child.terminate() }
        child.waitUntilExit()
        return .terminateNow
    }
}

let app = NSApplication.shared
let delegate = Menu()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
SWIFT
xcrun swiftc -target "arm64-apple-macosx$MACOSX_DEPLOYMENT_TARGET" -O -framework AppKit "$work/main.swift" -o "$bin/Lumora"
cat > "$work/icon.swift" <<'SWIFT'
import AppKit
guard let image = NSImage(contentsOfFile: CommandLine.arguments[1]) else { exit(1) }
for size in [16,32,128,256,512] {
    for scale in [1,2] {
        let pixels = size * scale
        let bitmap = NSBitmapImageRep(bitmapDataPlanes:nil, pixelsWide:pixels, pixelsHigh:pixels,
            bitsPerSample:8, samplesPerPixel:4, hasAlpha:true, isPlanar:false, colorSpaceName:.deviceRGB,
            bytesPerRow:0, bitsPerPixel:0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
        image.draw(in:NSRect(x:0,y:0,width:pixels,height:pixels))
        NSGraphicsContext.restoreGraphicsState()
        let suffix = scale == 1 ? "" : "@2x"
        let file = CommandLine.arguments[2] + "/icon_\(size)x\(size)\(suffix).png"
        try bitmap.representation(using:.png,properties:[:])!.write(to:URL(fileURLWithPath:file))
    }
}
SWIFT
mkdir "$work/Lumora.iconset"
xcrun swift "$work/icon.swift" "$here/icon.svg" "$work/Lumora.iconset"
iconutil -c icns "$work/Lumora.iconset" -o "$data/Lumora.icns"
while IFS= read -r -d '' file; do
    if /usr/bin/file -b "$file" | grep -q 'Mach-O'; then
        codesign --force --sign - "$file"
    fi
done < <(find "$data/runtime" "$bin" -type f \( -perm -111 -o -name '*.so' -o -name '*.dylib' \) -print0)
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
if [[ -e "$out/Lumora.app" ]]; then mv "$out/Lumora.app" "$work/previous.app"; fi
mv "$app" "$out/Lumora.app"
echo "Ad hoc signed $out/Lumora.app"
