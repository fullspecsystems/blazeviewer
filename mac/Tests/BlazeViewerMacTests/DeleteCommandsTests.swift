import XCTest

@testable import BlazeViewerMac

/// Which files Rename and Delete are about is the core's to say (`command_target.rs`). The menu shows it.
@MainActor
final class DeleteCommandsTests: XCTestCase {
    func testTheMenuTakesTheCoresWords() {
        let all = MenuBar.FileCommand.all("rename\tRename…\t1\nadvanced_rename\t\t0\nrename_checked\tRename 12 Checked Files…\t1")
        XCTAssertEqual(all.map(\.id), ["rename", "advanced_rename", "rename_checked"])
        XCTAssertEqual(all.map(\.title), ["Rename…", "", "Rename 12 Checked Files…"])
        XCTAssertEqual(all.map(\.enabled), [true, false, true])
        XCTAssertEqual(MenuBar.FileCommand.all(""), [])
    }

    /// Each has its own id, so that none can stand in for another.
    func testTheCoreHasThemAll() {
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let ids = ["rename", "advanced_rename", "rename_checked", "delete", "delete_permanent", "delete_selected", "deselect_all", "toggle_selected"]
        XCTAssertEqual(model.fileCommands.map(\.id), ids)
        XCTAssertEqual(model.fileCommands.first?.title, "Rename…")
        XCTAssertFalse(model.fileCommands.contains(where: \.enabled), "there's no photo, and nothing is checked")
    }
}
