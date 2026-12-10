// An app extension's entry point is Foundation's NSExtensionMain, which Xcode sets with
// `-e _NSExtensionMain`. SwiftPM links executables with its own `_main` handling, so instead of
// fighting the link line this trampoline is the program's main and hands over at once.
import Foundation

@_silgen_name("NSExtensionMain")
func NSExtensionMain(_ argc: Int32, _ argv: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) -> Int32

exit(NSExtensionMain(CommandLine.argc, CommandLine.unsafeArgv))
