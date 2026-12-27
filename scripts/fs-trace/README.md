# What Blaze asks the disk

`fs_trace.c` is loaded into a program on the Mac and writes down every question about one folder: what it was, how long it
took, and whether the app's own thread asked. It sees attempts, so a look that was refused counts as well. It can also
play a share that has stopped answering.

**One file on its own (task #316).** `./run.sh` opens a song, a film, a photo and a design with everything Blaze knows how
to find beside them. Opened as usual, their neighbours have to show up in the trace. From a source that only lets the
item be read, nothing else may even be tried. Takes a few seconds once the tests are built.

**The real app (tasks #315 and #317).** In a test Mac, never on a Mac somebody is using, with a build that isn't
hardened (`scripts/build-swift-host.sh`):

```sh
clang -dynamiclib -O1 -mmacosx-version-min=13.0 -o fs_trace.dylib fs_trace.c
open -n -a "Blaze Viewer.app" --env DYLD_INSERT_LIBRARIES=$PWD/fs_trace.dylib --env FS_TRACE=/full/path/of/folder \
  --env FS_TRACE_LOG=$PWD/log --env FS_TRACE_SHARE=1 --env FS_TRACE_STOP=$PWD/stop --args --mute /full/path/of/folder/01.jpg
touch stop    # from now on the folder doesn't answer
rm stop       # and now it does. The log has a line for each wait, with `main` for the app's own thread
```

To open something from the stopped folder in an app that's already running, add `--env FS_TRACE_HANDOVER=1` and use
`open -a "Blaze Viewer.app" /full/path/of/folder/02.jpg`. macOS looks at the file by itself before it tells the app, and
that would be the only wait you see.

A wait on `main` of more than a few milliseconds is a window that stood still. To see who asked, take a `sample` of the
app before removing `stop`.

It doesn't see what other processes ask on Blaze's behalf (the Open dialog, Apple's media server), nor reads from a file
that's open already.
