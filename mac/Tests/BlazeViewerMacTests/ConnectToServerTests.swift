import AppKit
import SwiftUI
import XCTest

@testable import BlazeViewerMac

/// Connect to Server (task #432). Nothing here asks the network: what connects is a stand-in.
@MainActor final class ConnectToServerTests: XCTestCase {
    private var asked: [URL] = []
    private var answer: (@MainActor (Int32, [String]) -> Void)?
    private var stopped = 0

    private func connector() -> ServerConnector {
        let it = ServerConnector()
        it.mount = { url, done in
            self.asked.append(url)
            self.answer = done
            return { self.stopped += 1 }
        }
        it.show()
        return it
    }

    func testAShareIsConnectedAndItsFolderGoneInto() {
        let it = connector()
        var went: [String] = []
        it.goes = { went.append($0) }
        it.address = "smb://attic.local/photos/2024/Spring%20Trip"
        it.connect()
        XCTAssertEqual(asked.map(\.absoluteString), ["smb://attic.local/photos"], "only the share is connected")
        XCTAssertEqual(it.step, .connecting(server: "attic.local"))
        it.connect()
        XCTAssertEqual(asked.count, 1, "once")
        answer?(0, ["/Volumes/photos"])
        XCTAssertEqual(went, ["/Volumes/photos/2024/Spring Trip"])
        XCTAssertFalse(it.open)
        // It was there already.
        it.show("attic/photos")
        it.connect()
        answer?(EEXIST, ["/Volumes/photos-1"])
        XCTAssertEqual(went.last, "/Volumes/photos-1")
    }

    func testWhatDoesntWorkIsSaidAndTheAddressStays() {
        let it = connector()
        it.address = "ftp://attic.local"
        it.connect()
        guard case .failed = it.step else { return XCTFail("\(it.step)") }
        XCTAssertTrue(asked.isEmpty, "that's no address for macOS")
        it.address = "smb://cellar.local/scans"
        XCTAssertEqual(it.step, .ready, "somebody is typing again")
        it.connect()
        answer?(ETIMEDOUT, [])
        guard case .failed(let title, let why) = it.step else { return XCTFail("\(it.step)") }
        XCTAssertTrue(title.contains("cellar.local") && !why.isEmpty, title)
        XCTAssertEqual(it.address, "smb://cellar.local/scans")
        // Somebody closes macOS's question: they know that themselves.
        it.connect()
        answer?(ECANCELED, [])
        XCTAssertEqual(it.step, .ready)
        XCTAssertTrue(it.open)
    }

    func testCancelStopsItAndALateAnswerCountsForNothing() {
        let it = connector()
        it.goes = { _ in XCTFail("nobody waits for it any more") }
        it.address = "attic/photos"
        it.connect()
        let late = answer
        it.cancel()
        XCTAssertEqual(stopped, 1)
        XCTAssertEqual(it.step, .ready)
        late?(0, ["/Volumes/photos"])
        XCTAssertTrue(it.open)
        it.close()
        XCTAssertFalse(it.open)
    }

    /// Nothing is looked for before somebody asks, and it ends with the sheet.
    func testServersNearbyComeOnlyWhileTheSheetIsThere() {
        let it = connector()
        XCTAssertEqual(it.nearby.look, .before)
        it.nearby.found(["Garden Shed", "Attic", "Attic", "attic 10", "attic 2"])
        XCTAssertEqual(it.nearby.names, ["Attic", "attic 2", "attic 10", "Garden Shed"])
        it.close()
        XCTAssertEqual(it.nearby.names, [])
        XCTAssertEqual(it.nearby.look, .before)
        it.nearby.refused()
        XCTAssertEqual(it.nearby.look, .denied)
        XCTAssertEqual(ServersNearby.address(host: "attic.local.", port: 445), "smb://attic.local")
        XCTAssertEqual(ServersNearby.address(host: "attic.local.", port: 4450), "smb://attic.local:4450")
    }

    func testNobodyIsMissedWhileMacOSStillAsks() async throws {
        let all = ServersNearby()
        var asks = true
        all.waitForSomebody(.milliseconds(1)) { asks }
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertFalse(all.nobody, "macOS's question is still there")
        asks = false
        for _ in 0..<2000 where !all.nobody { try await Task.sleep(for: .milliseconds(1)) }
        XCTAssertTrue(all.nobody)
        all.stop()
        XCTAssertFalse(all.nobody)
    }

    /// The row in the sidebar, the menu and an address in Browse's bar all lead to the same sheet.
    func testEveryWayLeadsToTheSheet() {
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        model.server.mount = { url, done in
            self.asked.append(url)
            self.answer = done
            return {}
        }
        XCTAssertTrue(BrowseSideRow.all(model.browse).contains(.connect))
        model.menuAction("connect_server")
        XCTAssertEqual(model.activeSheet, .server)
        XCTAssertTrue(asked.isEmpty)
        model.userDismissedSheet()
        XCTAssertNil(model.activeSheet)
        model.browse.toggle()
        model.browse.openAddress()
        model.browse.addressTyped("smb://attic.local/photos")
        model.browse.addressGo()
        XCTAssertEqual(model.activeSheet, .server)
        XCTAssertEqual(asked.count, 1, "an address that's typed there connects at once")
        answer?(ETIMEDOUT, [])
        XCTAssertEqual(model.activeSheet, .server, "and says there what went wrong")
        model.server.close()
        XCTAssertNil(model.activeSheet)
    }

    /// The system's own list, in turns: where a drive is, and what it comes from. This Mac may have some or none, and neither is looked at here.
    func testTheNetworkDrivesAreReadInPairs() {
        XCTAssertEqual(BrowsePlaces.shares().count % 2, 0)
    }

    /// A pinned folder whose drive isn't connected is grey, and the list says where it is and offers to connect it.
    func testAPinnedFolderOnADriveThatsAway() throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString).path
        let drive = folder + "/photos"
        var shares = [drive, "//robin@attic.local/photos"]
        let places = BrowsePlaces(reading: { [] }, { [] }, shares: { [] })
        let model = CoreModel(testPlaces: places)
        model.browse.toggle()
        places.sharesAre(shares)
        model.browse.pin(drive + "/Spring Trip")
        XCTAssertEqual(model.browse.pinsAway, [])
        shares = []
        places.sharesAre(shares)
        XCTAssertEqual(model.browse.pinsAway, [drive + "/Spring Trip"])
        let row = BrowseSideRow.all(model.browse).compactMap { if case .place(let place, pinned: true) = $0 { place } else { nil } }
        XCTAssertEqual(row.map(\.away), [true])
        model.browse.goTo(drive + "/Spring Trip")
        let end = Date(timeIntervalSinceNow: 20)
        while model.browse.state.connect.isEmpty, Date() < end {
            model.pump()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.01))
        }
        XCTAssertEqual(model.browse.state.connect, "smb://attic.local/photos/Spring%20Trip")
        XCTAssertTrue(model.browse.state.trouble.hasPrefix("“photos” isn't connected\nIt's on attic.local"), model.browse.state.trouble)
        // Its button connects the share, and goes on to the folder in it.
        model.server.mount = { url, done in
            self.asked.append(url)
            self.answer = done
            return {}
        }
        model.browse.connectToServer(model.browse.state.connect)
        XCTAssertEqual(asked.map(\.absoluteString), ["smb://attic.local/photos"])
    }

    /// To look at: `BLAZE_TEXT_SHOTS=folder`.
    func testTheSheetToLookAt() throws {
        guard let out = ProcessInfo.processInfo.environment["BLAZE_TEXT_SHOTS"] else { throw XCTSkip("no folder") }
        for step in ["before", "servers", "connecting", "failed", "denied"] {
            let it = connector()
            switch step {
            case "servers":
                it.nearby.found(["Attic", "Cellar", "Garden Shed"])
                it.address = "smb://attic.local"
            case "connecting", "failed":
                it.address = "smb://cellar.local/scans"
                it.connect()
                if step == "failed" { answer?(ETIMEDOUT, []) }
            case "denied": it.nearby.refused()
            default: break
            }
            for dark in [true, false] {
                let host = NSHostingView(rootView: ConnectToServerView(connector: it).background(Color(nsColor: .windowBackgroundColor)))
                host.frame = NSRect(origin: .zero, size: host.fittingSize)
                let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
                window.isReleasedWhenClosed = false
                window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                window.contentView = host
                RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.3))
                let bits = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bits)
                try XCTUnwrap(bits.representation(using: .png, properties: [:])).write(to: URL(filePath: out).appending(path: "server-\(step)-\(dark ? "dark" : "light").png"))
            }
        }
    }
}
