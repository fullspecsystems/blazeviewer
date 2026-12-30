import XCTest

@testable import BlazeViewerMac

final class DeleteCommandsTests: XCTestCase {
    private func commands(
        _ library: [String], file: Bool = false, selected: Int = 0
    ) -> [MenuBar.DeleteCommand] {
        MenuBar.deleteCommands(
            library: library, file: file, selectedFiles: file && selected > 0, selected: selected)
    }

    /// A disabled menu item swallows its key: ⌘⌫ did nothing in a photo library (task #258).
    func testTheDeleteKeyWorksInALibrary() {
        let album = commands(["Remove from Album", "Delete from Library…", "Delete Checked…"])
        XCTAssertEqual(album.map(\.enabled), [true, true, false])
        XCTAssertEqual(album[0].title, "Remove from Album")
        let all = commands(["Delete from Library…", "", "Delete Checked…"], selected: 2)
        XCTAssertEqual(all.map(\.title), ["Delete from Library…", "", "Delete Checked…"])
        XCTAssertTrue(all[0].enabled && all[2].enabled)
    }

    func testInAFolderTheyAreAboutFiles() {
        XCTAssertEqual(commands([]).map(\.enabled), [false, false, false])
        let file = commands([], file: true, selected: 3)
        XCTAssertEqual(
            file.map(\.title), ["Move to Trash", "Delete Immediately…", "Move 3 Checked Files to Trash"])
        XCTAssertEqual(file.map(\.enabled), [true, true, true])
        XCTAssertEqual(commands([], file: true, selected: 0)[2].title, "Move Checked to Trash")
        // Some are in other folders, so it asks first (#385).
        let one = MenuBar.deleteCommands(library: [], file: false, selectedFiles: true, selected: 1, elsewhere: true)
        XCTAssertEqual(one[2].title, "Move 1 Checked File to Trash…")
        XCTAssertEqual(one.map(\.enabled), [false, false, true])
    }

    /// With the keys in Browse it's about the rows there, also with an archive or a photo library in the viewer.
    func testInBrowseItIsAboutTheRows() {
        for library in [[], ["Delete Photo", "", "Delete 2 Photos"]] {
            let commands = MenuBar.deleteCommands(
                library: library, file: false, selectedFiles: true, selected: 2, browsing: 3)
            XCTAssertEqual(commands.map(\.title), ["Move to Trash", "Delete Immediately…", "Move Checked to Trash"])
            XCTAssertEqual(commands.map(\.enabled), [true, false, false])
        }
        let none = MenuBar.deleteCommands(library: [], file: true, selectedFiles: true, selected: 2, browsing: 0)
        XCTAssertEqual(none.map(\.enabled), [false, false, false])
    }
}
