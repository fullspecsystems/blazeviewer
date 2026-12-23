# Selecting photos, and the overview: plan (tasks #259, #260)

> Status: **ideas and mockups, 2026-12-23.** The owner wants this done well, not fast: a first-class,
> well-considered experience. Which mockup gets built is theirs to choose. What every variant needs can be
> built first, unseen.

## What the owner asked for (2026-12-23)

- Mark things, then act on all of them: delete, export, perhaps Quick Sort.
- A large checkmark in a circle in the corner of a selected photo.
- A variant of the Thumbnails strip that shows only what's selected.
- Later, thumbnails across the whole window, somewhat like Finder or Explorer: an overview of all files, and
  a place to search, without leaving Blaze.

## One idea of "selected"

The interface says **selected**, the word people know. Two things look different and never mix:

- **Where you are**: the blue outline. One photo.
- **What's selected**: the checkmark. Any number, on screen or not.

In the overview, a click moves the outline. Cmd-click adds or removes, Shift-click takes a range, Cmd+A takes
all, as in Finder. So there's no second kind of selection to learn there.

**Commands act on what you can see.** With one photo on screen they act on that photo, however many are
selected elsewhere. In the overview and wherever the selected ones are laid out, they act on the selection.
Nobody trashes photos they can't see.

## Keys (proposed)

| Key | What |
|---|---|
| V | Select or deselect the photo on screen. Free today |
| Shift+V | See what's selected, and act on it. Free today |
| G | Overview and back. Free today |
| Cmd+Delete (Mac), Delete (PC) | Trash, as today. **Never plain Delete on the Mac**: that's Previous, and a habit would trash the lot |
| 1 to 7 | Quick Sort, as today |

## Rules

- A selection lives in memory, for as long as its folder or library is open. Nothing about it is ever saved.
- It holds photos by identity, not position. Sorting, rescanning, deleting and albums don't change what's selected.
  A file that disappears leaves the selection.
- One question for a whole batch, where a question is needed. One Undo for a whole batch, where Undo is possible.
- Some may fail. Those stay selected, and the message says how many.
- In a photo library, deleting can't be undone from Blaze.

## Variants in the mockups

**Selecting.** The checkmark is the same in all three. What differs is where the selected ones live.

| | A: in the Thumbnails panel | B: a tray along the bottom | C: a review sheet |
|---|---|---|---|
| Idea | All and Selected at the top of the panel, actions at its foot | Selected photos collect in a row, with the actions beside them | Only a small count. Shift+V lays them all out, with the actions |
| For | Uses what's there. Next and Previous go through the selected ones | You always see what you have | The photo stays clear. You look at all of them before acting |
| Against | Needs the panel open, and shows three at a time | Every photo gets smaller while something is selected | One more step |

**Overview.**

| | Grid | Mosaic | List |
|---|---|---|---|
| Idea | Today's thumbnail cells, across the window | Photos in their own shape, by day | Rows with a large preview |
| For | Works at once in any folder. Names are visible | The nicest to look at | Best for names, sizes and dates. Sorting by column |
| Against | Portraits come out small | Needs each photo's size and date before it can lay them out. A photo library has them ready, a folder on a slow drive doesn't | Pictures are small |

Rowan's suggestion: C, with Grid and List as two views of one overview, and Mosaic later, first for the photo
library. C's sheet is a small overview of its own, so building it is a first step toward the large one.

## What every variant needs

1. **The selection in the shared core.** `blaze-core` or a small module in `blaze-app-core`: toggle, range, all,
   none, count, order of selecting, following identities when the deck changes. No interface.
2. **Doing one thing to many files.** Trash and Quick Sort work on one photo today. Off the main thread, in order,
   with progress, one Undo entry for the batch, and a list of what failed. Export joins later (#161).
3. **What kind of place is open**, asked in one spot: folder, archive, PDF, disc, photo library. Menus, keys and
   words follow from it. See "One Blaze, two kinds of places" in `photos-library-plan.md`.
4. **More tiles than the strip needs.** The overview shows 20 to 100 at a time and scrolls fast. The tile store,
   its budget and its planning were made for a strip, so measure first.

## Handoff

- 2026-12-23 (Rowan): twelve clickable mockups, private to the owner. Their link is in the owner's chat, not here.
  Nothing is built.
