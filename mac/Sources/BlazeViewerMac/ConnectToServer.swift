// Connect to Server (task #432): a small sheet takes an address and hands it to macOS, which connects the share and asks for the name and password itself. Blaze never sees
// them, and keeps no list of servers. Servers nearby are only looked for while the sheet is open, and only after a click, as macOS asks somebody for that.

import AppKit
import BlazeMacFfi
import NetFS
import Network
import Observation
import SwiftUI
import dnssd

/// What the core reads in an address (`network_place.rs`).
struct ServerPlace: Decodable, Equatable {
    /// With the user's name, for the system's question.
    var address = ""
    /// Only the share: that's what's connected.
    var share = ""
    var server = ""
    /// The folders in the share, for after that.
    var inside: [String] = []
    /// Why it's no address.
    var wrong = ""

    static func read(_ text: String) -> ServerPlace {
        (try? JSONDecoder().decode(ServerPlace.self, from: Data(server_place(text).toString().utf8))) ?? ServerPlace(wrong: "This isn't an address")
    }
}

/// Connects one share at a time. What does it is exchangeable, as a test has no server.
@MainActor @Observable final class ServerConnector {
    enum Step: Equatable {
        case ready
        case connecting(server: String)
        case failed(title: String, why: String)
    }

    static let title = "Connect to Server…"

    /// Starts to connect, says how it went with the folders that are there now, and returns what stops it.
    typealias Mount = @MainActor (URL, @escaping @MainActor (Int32, [String]) -> Void) -> (() -> Void)

    var address = "" {
        didSet { if address != oldValue, case .failed = step { step = .ready } }
    }
    private(set) var step = Step.ready
    /// The sheet is there.
    private(set) var open = false
    let nearby = ServersNearby()
    @ObservationIgnored var mount: Mount = ServerConnector.system
    /// A folder on the share, once it's connected.
    @ObservationIgnored var goes: (String) -> Void = { _ in }
    @ObservationIgnored var closed: () -> Void = {}
    @ObservationIgnored private var stop: (() -> Void)?
    @ObservationIgnored private var turn = 0

    func show(_ address: String = "") {
        guard !open else { return }
        (self.address, step, open) = (address, .ready, true)
    }

    func close() {
        cancel()
        nearby.stop()
        open = false
        closed()
    }

    /// The system's question may still be there. It goes with the connection.
    func cancel() {
        turn += 1
        stop?()
        stop = nil
        if case .connecting = step { step = .ready }
    }

    func connect() {
        if case .connecting = step { return }
        let place = ServerPlace.read(address)
        guard place.wrong.isEmpty, let url = URL(string: place.share) else {
            step = .failed(title: place.wrong.isEmpty ? "This isn't an address" : place.wrong, why: "It looks like smb://server/share.")
            return
        }
        step = .connecting(server: place.server)
        turn += 1
        let now = turn
        stop = mount(url) { [weak self] status, folders in
            guard let self, turn == now else { return }
            stop = nil
            // One that's connected already is as good: macOS says where it is.
            if let folder = folders.first, status == 0 || status == EEXIST {
                close()
                return goes(place.inside.reduce(folder) { ($0 as NSString).appendingPathComponent($1) })
            }
            let said = server_refused(status, address).toString().split(separator: "\n", maxSplits: 1).map(String.init)
            // Nothing: somebody has closed the system's question. The address is still there.
            step = said.count == 2 ? .failed(title: said[0], why: said[1]) : .ready
        }
    }

    /// Two things that `NetFS.h` has as macros.
    private static let ui = ["UIOption": "AllowUI"] as NSMutableDictionary

    private static func system(_ url: URL, _ done: @escaping @MainActor (Int32, [String]) -> Void) -> (() -> Void) {
        var request: AsyncRequestID?
        let status = NetFSMountURLAsync(url as CFURL, nil, nil, nil, ui as CFMutableDictionary, nil, &request, .main) { status, _, folders in
            let folders = folders as? [String] ?? []
            MainActor.assumeIsolated { done(status, folders) }
        }
        if status != 0 { DispatchQueue.main.async { done(status, []) } }
        return { if let request { NetFSMountURLCancel(request) } }
    }
}

/// The servers that say they're there.
@MainActor @Observable final class ServersNearby {
    enum Look: Equatable {
        /// Nobody has asked yet.
        case before
        case looking
        /// macOS doesn't let Blaze.
        case denied
    }

    private(set) var look = Look.before
    private(set) var names: [String] = []
    /// A while has passed, and nobody has answered.
    private(set) var nobody = false
    @ObservationIgnored private var browser: NWBrowser?
    @ObservationIgnored private var waits: Task<Void, Never>?

    func start() {
        stop()
        look = .looking
        let browser = NWBrowser(for: .bonjour(type: "_smb._tcp", domain: nil), using: .tcp)
        browser.stateUpdateHandler = { [weak self] state in
            MainActor.assumeIsolated {
                // Somebody has said no to macOS.
                if case .waiting(.dns(DNSServiceErrorType(kDNSServiceErr_PolicyDenied))) = state { self?.refused() }
                if case .failed = state { self?.refused() }
            }
        }
        browser.browseResultsChangedHandler = { [weak self] found, _ in
            let names = found.compactMap { if case .service(let name, _, _, _) = $0.endpoint { name } else { nil } }
            MainActor.assumeIsolated { self?.found(names) }
        }
        browser.start(queue: .main)
        self.browser = browser
        waitForSomebody()
    }

    /// After four seconds without an answer it says so. They don't count while macOS asks whether Blaze may look: its question has the keys then, and no window of ours.
    func waitForSomebody(_ tick: Duration = .milliseconds(250), asks: @escaping @MainActor () -> Bool = { NSApp.keyWindow == nil }) {
        waits = Task { [weak self] in
            var left = 16
            while left > 0, !Task.isCancelled {
                try? await Task.sleep(for: tick)
                if !asks() { left -= 1 }
            }
            if !Task.isCancelled { self?.nobody = true }
        }
    }

    func stop() {
        browser?.cancel()
        browser = nil
        waits?.cancel()
        (look, names, nobody) = (.before, [], false)
    }

    func found(_ all: [String]) {
        names = Set(all).sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    func refused() {
        stop()
        look = .denied
    }

    /// A port is only said when it isn't the usual one.
    nonisolated static func address(host: String, port: UInt16) -> String {
        "smb://" + (host.hasSuffix(".") ? String(host.dropLast()) : host) + (port == 445 || port == 0 ? "" : ":\(port)")
    }

    /// Where a name leads: `smb://attic.local`. macOS knows, as it has just heard it.
    nonisolated static func address(of name: String) async -> String? {
        final class Answer {
            var host: String?
            var port: UInt16 = 0
        }
        return await Task.detached(priority: .userInitiated) {
            let answer = Answer()
            var service: DNSServiceRef?
            let heard: DNSServiceResolveReply = { _, _, _, error, _, host, port, _, _, context in
                guard error == kDNSServiceErr_NoError, let host, let context else { return }
                let answer = Unmanaged<Answer>.fromOpaque(context).takeUnretainedValue()
                (answer.host, answer.port) = (String(cString: host), UInt16(bigEndian: port))
            }
            let context = Unmanaged.passUnretained(answer).toOpaque()
            guard DNSServiceResolve(&service, 0, 0, name, "_smb._tcp", "local", heard, context) == kDNSServiceErr_NoError, let service else { return nil }
            defer { DNSServiceRefDeallocate(service) }
            var ready = pollfd(fd: DNSServiceRefSockFD(service), events: Int16(POLLIN), revents: 0)
            guard poll(&ready, 1, 3_000) > 0, DNSServiceProcessResult(service) == kDNSServiceErr_NoError, let host = answer.host else { return nil }
            return address(host: host, port: answer.port)
        }.value
    }
}

struct ConnectToServerView: View {
    @Bindable var connector: ServerConnector
    @FocusState private var typing: Bool
    @State private var chosen: String?

    private var busy: Bool { if case .connecting = connector.step { true } else { false } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Connect to Server").font(.headline).padding(.bottom, 12)
            TextField("smb://server/share", text: $connector.address)
                .textFieldStyle(.roundedBorder)
                .font(.body)
                .autocorrectionDisabled()
                .focused($typing)
                .disabled(busy)
                .onSubmit { connector.connect() }
                .accessibilityLabel("Server address")
            switch connector.step {
            case .ready: nearby
            case .connecting(let server):
                HStack(spacing: 9) {
                    ProgressView().controlSize(.small)
                    Text("Connecting to \(server)…").foregroundStyle(.secondary)
                }
                .padding(.top, 12)
            case .failed(let title, let why):
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).fontWeight(.semibold).foregroundStyle(.red)
                    Text(why).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                .padding(.top, 12)
                .accessibilityElement(children: .combine)
            }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { busy ? connector.cancel() : connector.close() }.keyboardShortcut(.cancelAction)
                Button(failed ? "Try Again" : "Connect") { connector.connect() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(busy || connector.address.trimmingCharacters(in: .whitespaces).isEmpty)
            }
            .padding(.top, 20)
        }
        .padding(20)
        .frame(width: 430)
        .onAppear { typing = true }
    }

    private var failed: Bool { if case .failed = connector.step { true } else { false } }

    @ViewBuilder private var nearby: some View {
        let all = connector.nearby
        HStack {
            Text("Servers Nearby").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            Spacer()
            if all.look == .looking, !all.nobody || !all.names.isEmpty { ProgressView().controlSize(.mini) }
        }
        .padding(.top, 18)
        .padding(.bottom, 6)
        Group {
            if !all.names.isEmpty {
                List(all.names, id: \.self, selection: $chosen) { name in
                    Label(name, systemImage: "server.rack")
                }
                .listStyle(.plain)
                .contextMenu(forSelectionType: String.self) { _ in } primaryAction: { _ in connector.connect() }
                .onChange(of: chosen) { _, name in
                    guard let name else { return }
                    Task { if let address = await ServersNearby.address(of: name), chosen == name { connector.address = address } }
                }
                .frame(height: min(CGFloat(all.names.count) * 28 + 10, 150))
            } else {
                VStack(spacing: 10) {
                    Text(words(all)).multilineTextAlignment(.center).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    switch all.look {
                    case .before: Button("Look for Servers") { all.start() }
                    case .looking: if all.nobody { Button("Look Again") { all.start() } }
                    case .denied:
                        Button("Open System Settings") {
                            URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork").map { _ = NSWorkspace.shared.open($0) }
                        }
                    }
                }
                .padding(.horizontal, 24)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, minHeight: 112)
            }
        }
        .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(.separator) }
    }

    private func words(_ all: ServersNearby) -> String {
        switch all.look {
        case .before: "Blaze can look for servers on your network. macOS may ask you first."
        case .looking: all.nobody ? "No servers found. One may be asleep, or not say that it's there. Its address works all the same." : "Looking for servers…"
        case .denied: "macOS doesn't let Blaze look on your network. You can change that in System Settings, under Privacy & Security, Local Network."
        }
    }
}
