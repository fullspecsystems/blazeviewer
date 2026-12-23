# Getting disk space back after browsing a Photos library

For a Mac whose disk fills up because Blaze made Photos download originals (task #88). Written
2026-12-23, while the disk was healthy. **None of these steps has been tried in a real emergency.**

Photos keeps every original it downloads for an app, and an app can't make it let go. Blaze can't
undo it, so the space has to come back another way. Work from the top and stop when there's enough.

## Never do these

- **Don't delete photos in Photos (or anywhere) to make room.** With iCloud Photos on, that deletes
  them from iCloud and every other device too.
- **Don't delete anything inside the Photos Library package.** It can break the library.
- **Don't count on Time Machine for the originals.** With Optimize Mac Storage on, the Mac doesn't
  have most of them, so neither does its backup. iCloud holds them.

## 1. Stop the downloads

Quit Blaze. If it won't quit: `pkill -x "Blaze Viewer"`. Then see where things stand:

```sh
df -h /System/Volumes/Data
```

## 2. Free what can be rebuilt (safest, minutes)

Blaze's debug build is often the largest single thing, and is only build output. From the repo:

```sh
rm -rf target/debug     # the next debug build starts from nothing
```

`scripts/clean-caches.sh` shows how large the build caches are. Then empty the Trash, after a look
at what's in it.

## 3. Let go of local snapshots

Time Machine keeps snapshots on the Mac's own disk. They hold the space of files that are already
deleted, so step 2 may seem to do nothing until they go. macOS normally removes them by itself when
space runs low. To ask for about 50 GB now:

```sh
tmutil listlocalsnapshots /
sudo tmutil thinlocalsnapshots / 50000000000 4
```

This gives up the hourly restore points on this Mac. Backups on the external drive stay.

## 4. Let Photos make room

In Photos > Settings > iCloud, check that **Optimize Mac Storage** is selected. Apple says Photos then
keeps smaller versions on the Mac when space is short, starting with what's used least. Apple gives
no way to start it and doesn't say when it happens, and it can only let go of what has finished
uploading. Leave Photos open with the Mac plugged in and online, and give it a day.

## 5. Start the local library over (last resort, hours)

This comes from users on Apple's forums, not from an Apple guide. It replaces the local library with
a fresh one that fills from iCloud. **Only go on when all of these are true:**

- The bottom of the Library view in Photos says everything is up to date, with nothing uploading.
- icloud.com/photos shows about the same number of items as Photos on the Mac, newest ones included.
- Nothing matters that lives only on this Mac: other libraries, or things that may not sync, such as
  smart albums and projects.

Then:

1. Quit Photos and Blaze. Open Photos while holding **Option**, and choose **Create New**.
2. In the new library: Settings > General > **Use as System Photo Library**.
3. Settings > iCloud: turn on **iCloud Photos** and select **Optimize Mac Storage**.
4. Wait until the new library shows your photos. Check a few old ones and the albums.
5. Only then move the old library to the Trash and empty it. Do step 3 above if the space doesn't
   come back.

If there's no room for a new library, do steps 2 and 3 first, or move the old library to an external
drive instead of deleting it. That copy is also the safest thing to have.

## If the Mac barely runs

- **"No space left on device" even when deleting:** a full APFS disk sometimes needs space to delete.
  Do step 3 first, or empty one large file in place, such as a disk image you don't need:
  `: > /path/to/large-file`.
- **It won't start properly:** try safe mode. Shut down, hold the power button until the startup
  options appear, select the disk, hold Shift and click Continue in Safe Mode. Then do steps 2 and 3.
- **Safe mode doesn't work either:** from the same startup options choose Options for Recovery.
  Utilities > **Share Disk** lets another Mac on the network copy files off. In Utilities > Terminal
  the same build folders can be deleted, but the disk is under `/Volumes` there, so check the path
  with `ls` first.

## Sources

- Apple: [Optimize storage in Photos on Mac](https://support.apple.com/guide/photos/optimize-storage-in-photos-on-mac-phta9b4673b4/mac),
  [Set up and use iCloud Photos](https://support.apple.com/en-us/108782)
- Apple Community, for step 5: [255337975](https://discussions.apple.com/thread/255337975),
  [252992921](https://discussions.apple.com/thread/252992921)
- `man tmutil`, and the measurements in task #88
