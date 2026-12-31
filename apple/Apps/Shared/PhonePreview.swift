#if os(macOS)
import SwiftUI
import Network
import WebKit
import CoreImage.CIFilterBuiltins

/// Only the bundled phone demo is served. There is no application-state endpoint.
@MainActor @Observable
final class PhonePreview {
    private(set) var url: URL?
    private(set) var error: String?
    private var listener: NWListener?
    var starting: Bool { listener != nil && url == nil }
    private let queue = DispatchQueue(label: "dev.miniloop.proactive.preview", qos: .utility)

    func start() {
        #if DEBUG
        if CommandLine.arguments.contains("--ui-check") {
            listen(on: LocalNetwork(host: .loopback, mask: Data(repeating: 255, count: 4)))
            return
        }
        #endif
        listen(on: LocalNetwork.find())
    }

    private func listen(on network: LocalNetwork?) {
        guard listener == nil else { return }
        error = nil
        guard let lan = network, let root = Bundle.main.resourceURL?.appendingPathComponent("Phone") else {
            error = "Join the same Wi-Fi network as your iPhone."
            return
        }
        let address = lan.host
        let params = NWParameters.tcp
        params.requiredLocalEndpoint = .hostPort(host: .ipv4(address), port: 48577)
        do {
            let server = try NWListener(using: params)
            listener = server
            server.newConnectionHandler = { [queue] connection in
                guard case .hostPort(.ipv4(let peer), _) = connection.endpoint, lan.contains(peer) else {
                    connection.cancel()
                    return
                }
                connection.start(queue: queue)
                queue.asyncAfter(deadline: .now() + 6) { connection.cancel() }
                PhoneAssets.read(connection, root: root)
            }
            server.stateUpdateHandler = { [weak self, weak server] state in
                Task { @MainActor in
                    guard let self, let server, self.listener === server else { return }
                    switch state {
                    case .ready:
                        if let port = server.port {
                            self.url = URL(string: "http://\(address):\(port.rawValue)/phone.html")
                        }
                    case .failed, .waiting:
                        self.stop()
                        self.error = "Unable to share. Check local network access and port 48577."
                    default: break
                    }
                }
            }
            server.start(queue: queue)
        } catch {
            self.error = error.localizedDescription
        }
    }

    func stop() {
        listener?.cancel()
        listener = nil
        url = nil
    }
}

private struct LocalNetwork: Sendable {
    let host: IPv4Address
    let mask: Data

    func contains(_ peer: IPv4Address) -> Bool {
        for i in 0..<4 where (peer.rawValue[i] & mask[i]) != (host.rawValue[i] & mask[i]) {
            return false
        }
        return true
    }

    static func find() -> LocalNetwork? {
        var info: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&info) == 0, let first = info else { return nil }
        defer { freeifaddrs(first) }
        for item in sequence(first: first, next: { $0.pointee.ifa_next }) {
            let interface = item.pointee
            guard String(cString: interface.ifa_name).hasPrefix("en"),
                  let socket = interface.ifa_addr, socket.pointee.sa_family == AF_INET,
                  let netmask = interface.ifa_netmask else { continue }
            let raw = socket.withMemoryRebound(to: sockaddr_in.self, capacity: 1) {
                withUnsafeBytes(of: $0.pointee.sin_addr) { Data($0) }
            }
            let mask = netmask.withMemoryRebound(to: sockaddr_in.self, capacity: 1) {
                withUnsafeBytes(of: $0.pointee.sin_addr) { Data($0) }
            }
            guard raw[0] == 10 || (raw[0] == 172 && (16...31).contains(raw[1])) ||
                    (raw[0] == 192 && raw[1] == 168), let host = IPv4Address(raw) else { continue }
            return LocalNetwork(host: host, mask: mask)
        }
        return nil
    }
}

private enum PhoneAssets {
    static let types = [
        "phone.html": "text/html; charset=utf-8", "phone.webmanifest": "application/manifest+json",
        "phone.css": "text/css", "phone.js": "text/javascript", "phone-projects.js": "text/javascript",
        "work-sample.js": "text/javascript", "phone-sw.js": "text/javascript",
        "apple-touch-icon.png": "image/png"
    ]

    static func read(_ client: NWConnection, root: URL, buffered: Data = Data()) {
        client.receive(minimumIncompleteLength: 1, maximumLength: 8192) { part, _, finished, error in
            guard error == nil, let part, !part.isEmpty else { client.cancel(); return }
            let data = buffered + part
            guard data.count <= 8192 else { client.cancel(); return }
            guard let end = data.range(of: Data("\r\n\r\n".utf8)) else {
                if finished { client.cancel() } else { read(client, root: root, buffered: data) }
                return
            }
            let headers = String(decoding: data[..<end.lowerBound], as: UTF8.self)
            let request = headers.components(separatedBy: "\r\n")[0].split(separator: " ")
            guard request.count == 3, request[0] == "GET" || request[0] == "HEAD",
                  request[1].hasPrefix("/") else { reply(client, status: "405 Method Not Allowed"); return }
            let path = request[1].dropFirst().prefix { $0 != "?" }
            let name = path.isEmpty ? "phone.html" : String(path)
            guard let type = types[name], let content = try? Data(contentsOf: root.appendingPathComponent(name)) else {
                reply(client, status: "404 Not Found")
                return
            }
            reply(client, status: "200 OK", mime: type, content: content, head: request[0] == "HEAD")
        }
    }

    static func reply(_ client: NWConnection, status: String, mime: String = "text/plain",
                      content: Data = Data(), head: Bool = false) {
        let headers = ["HTTP/1.1 " + status, "Content-Type: " + mime, "Content-Length: \(content.count)",
                       "Connection: close", "X-Content-Type-Options: nosniff", "Cache-Control: no-cache", "", ""]
        var response = Data(headers.joined(separator: "\r\n").utf8)
        if !head { response.append(content) }
        client.send(content: response, completion: .contentProcessed { _ in client.cancel() })
    }
}

// The local web view gets read access only to the packaged phone resources.
// Loading the page here needs neither a listener nor permission to access the LAN.
private struct PhonePage: NSViewRepresentable {
    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.defaultWebpagePreferences.preferredContentMode = .mobile
        let page = WKWebView(frame: .zero, configuration: config)
        if let root = Bundle.main.resourceURL?.appendingPathComponent("Phone", isDirectory: true) {
            page.loadFileURL(root.appendingPathComponent("phone.html"), allowingReadAccessTo: root)
        }
        return page
    }
    func updateNSView(_ page: WKWebView, context: Context) {}
}

struct PhoneView: View {
    @Environment(BotStore.self) private var space

    var body: some View {
        let server = space.preview
        HStack(spacing: 0) {
            PhonePage().frame(width: 402).frame(maxHeight: 874)
            Rectangle().fill(Color.rule).frame(width: 1)
            ScrollView {
                VStack(spacing: 20) {
                    VStack(spacing: 8) {
                        Text("iPhone 16 Pro").font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader)
                        Text("Interactive web preview at 402 pt. Bot histories are separate from the Mac app.")
                            .foregroundStyle(Color.muted)
                    }
                    Divider()
                    if let url = server.url {
                        Text("Scan from the same Wi-Fi network").font(.headline).accessibilityAddTraits(.isHeader)
                        if let qr = qrImage(url) {
                            // Preserve the white quiet zone for scanning in either appearance.
                            Image(nsImage: qr).interpolation(.none).resizable().frame(width: 186, height: 186)
                                .padding(12).background(.white, in: RoundedRectangle(cornerRadius: Corner.card))
                                .accessibilityLabel("QR code for the iPhone preview")
                        }
                        Text(verbatim: url.absoluteString).font(.callout.monospaced())
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        HStack {
                            Chip("Copy URL", "doc.on.doc", prominent: true) {
                                NSPasteboard.general.clearContents()
                                NSPasteboard.general.setString(url.absoluteString, forType: .string)
                                space.notify("Preview URL copied")
                            }
                            Chip("Stop sharing", "stop.fill") { server.stop() }
                        }
                        VStack(spacing: 8) {
                            Text("Keep this Mac awake with sharing on to reload in Safari.")
                            Text("Your Mac may ask for permission to accept incoming connections.")
                                .foregroundStyle(Color.muted)
                        }
                    } else if server.starting {
                        ProgressView("Starting preview…")
                    } else {
                        VStack(spacing: 12) {
                            Image(systemName: "qrcode.viewfinder").font(.system(size: 40))
                                .foregroundStyle(Color.brand).accessibilityHidden(true)
                            Text("Try it on your iPhone").font(.headline)
                            if let error = server.error {
                                Label(error, systemImage: "exclamationmark.circle")
                                    .foregroundStyle(Color.danger)
                            }
                            Chip("Share QR code", "iphone", prominent: true) { server.start() }
                        }
                    }
                    Divider()
                    Text("Sharing makes sample files available over HTTP to devices on your subnet. The preview cannot read your Mac conversations. Use sample data only.")
                        .font(.callout).foregroundStyle(Color.muted)
                }
                .multilineTextAlignment(.center).padding(20).lineSpacing(3)
            }
            .foregroundStyle(Color.ink).background(Color.rail)
        }
    }

    private func qrImage(_ url: URL) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(url.absoluteString.utf8)
        filter.correctionLevel = "M"
        guard let result = filter.outputImage?.transformed(by: .init(scaleX: 8, y: 8)),
              let image = CIContext().createCGImage(result, from: result.extent) else { return nil }
        return NSImage(cgImage: image, size: result.extent.size)
    }
}
#endif
