// uirun <ui folder> <ui_rig program | mock> <folder> <script.js> [width height [light]]
// Shows Printery's interface in WebKit, in a window far off the screen, and drives it with script.js,
// which can save pictures: `await shot('name')`. With "mock" it's the interface as a browser shows it.
import AppKit
import WebKit

let args = CommandLine.arguments
let ui = URL(fileURLWithPath: args[1]), work = args[3]
let script = try! String(contentsOfFile: args[4], encoding: .utf8)
let size = NSSize(width: args.count > 5 ? Int(args[5])! : 1320, height: args.count > 6 ? Int(args[6])! : 860)

final class Rust: NSObject, WKScriptMessageHandlerWithReply {
    let process = Process(), input = Pipe(), output = Pipe(), queue = DispatchQueue(label: "rust")
    override init() {
        super.init()
        process.executableURL = URL(fileURLWithPath: args[2])
        process.arguments = [work]
        process.standardInput = input
        process.standardOutput = output
        try! process.run()
    }
    var rest = Data()
    func line() -> Data {
        while true {
            if let i = rest.firstIndex(of: 10) { let l = rest[..<i]; rest = Data(rest[(i + 1)...]); return Data(l) }
            let d = output.fileHandleForReading.availableData
            if d.isEmpty { return Data("{\"err\":\"the core stopped\"}".utf8) }
            rest.append(d)
        }
    }
    func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage, replyHandler: @escaping (Any?, String?) -> Void) {
        let request = m.body as! String
        queue.async {
            self.input.fileHandleForWriting.write(Data((request + "\n").utf8))
            let reply = String(decoding: self.line(), as: UTF8.self)
            DispatchQueue.main.async { replyHandler(reply, nil) }
        }
    }
}
final class Shots: NSObject, WKScriptMessageHandlerWithReply {
    func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage, replyHandler: @escaping (Any?, String?) -> Void) {
        web.takeSnapshot(with: nil) { image, _ in
            if let t = image?.tiffRepresentation, let png = NSBitmapImageRep(data: t)?.representation(using: .png, properties: [:]) {
                try? png.write(to: URL(fileURLWithPath: "\(work)/\(m.body).png"))
            }
            replyHandler("ok", nil)
        }
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
app.appearance = NSAppearance(named: args.count > 7 ? .aqua : .darkAqua)
let config = WKWebViewConfiguration()
let mock = args[2] == "mock"
if !mock { config.userContentController.addScriptMessageHandler(Rust(), contentWorld: .page, name: "rust") }
config.userContentController.addScriptMessageHandler(Shots(), contentWorld: .page, name: "shot")
config.userContentController.addUserScript(WKUserScript(source: """
window.errors = [];
window.addEventListener('error', e => errors.push(`${e.message} (${(e.filename || '').split('/').pop()}:${e.lineno})`));
window.addEventListener('unhandledrejection', e => errors.push('promise: ' + (e.reason?.stack || e.reason)));
if (window.webkit.messageHandlers.rust) window.__TAURI__ = { core: { invoke: async (cmd, args) => {
  const r = JSON.parse(await window.webkit.messageHandlers.rust.postMessage(JSON.stringify({ cmd, args: args ?? {} })));
  if ('err' in r) throw r.err;
  return r.ok;
} } };
Element.prototype.setPointerCapture = () => {}; // made-up pointers can't be captured
window.shot = name => window.webkit.messageHandlers.shot.postMessage(name);
""", injectionTime: .atDocumentStart, forMainFrameOnly: true))
let web = WKWebView(frame: NSRect(origin: .zero, size: size), configuration: config)
// Never visible, but animations have to run as if it was.
let window = NSWindow(contentRect: NSRect(origin: NSPoint(x: -30000, y: -30000), size: size), styleMask: .borderless, backing: .buffered, defer: false)
window.contentView = web
window.ignoresMouseEvents = true
if web.responds(to: NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")) { web.setValue(false, forKey: "windowOcclusionDetectionEnabled") }
window.orderBack(nil)
var page = URLComponents(url: ui.appendingPathComponent("index.html"), resolvingAgainstBaseURL: false)!
if mock { page.query = "demo&layout=free" }
web.loadFileURL(page.url!, allowingReadAccessTo: ui)
DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
    web.callAsyncJavaScript(script, arguments: [:], in: nil, in: .page) { result in
        switch result {
        case .success(let v): print(v as? String ?? "\(v)")
        case .failure(let e):
            print("script failed: \((e as NSError).userInfo["WKJavaScriptExceptionMessage"] ?? e)")
            report()
            return
        }
        exit(0)
    }
}
func report() {
    web.evaluateJavaScript("(window.testLog || []).concat(window.errors).join('\\n')") { v, _ in print(v as? String ?? "nothing"); exit(1) }
    DispatchQueue.main.asyncAfter(deadline: .now() + 3) { print("the page hangs"); exit(1) }
}
DispatchQueue.main.asyncAfter(deadline: .now() + 55) { print("timed out after:"); report() }
app.run()
