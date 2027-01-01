# Benchmarks

Measured on Bekir's laptop: Intel i7-12700H, 16 GB memory, Windows 11 Home 26H2, one NTFS drive, Defender on. Release build, the middle value of five runs.

## Searching names

27 December 2026, 2.2 million names. This is the time inside the search service.

| Typed | Time | Found | Target |
|---|---|---|---|
| `er` | 6.3 ms | 338,974 | 30 ms |
| `in` | 7.8 ms | 453,620 | 30 ms |
| `st` | 6.3 ms | 292,985 | 30 ms |
| `budget` | 2.2 ms | 134 | 30 ms |
| `*.pdf` | 2.1 ms | 543 | 30 ms |
| `kokken` | 1.9 ms | 1 | 30 ms |
| `ext:docx` | 3.0 ms | 728 | 30 ms |
| `windows\sys` | 16.9 ms | 67,848 | 30 ms |
| `e` | 82.9 ms | 1,630,085 | None for one letter |

Since 28 December the service keeps everything it found, so a list stays the same while somebody scrolls. That costs 2 to 4 ms for two letters. This is the old and the new search on the same copy of 2.1 million names:

| Typed | Found | Before | Now | Now, and then to the last page |
|---|---|---|---|---|
| `er` | 323,491 | 6.7 ms | 10.0 ms | 12.2 ms |
| `in` | 432,511 | 8.2 ms | 11.6 ms | 14.4 ms |
| `budget` | 134 | 1.9 ms | 1.9 ms | 2.0 ms |
| `windows\sys` | 44,907 | 16.3 ms | 17.1 ms | 17.2 ms |
| `e` | 1,541,464 | 28.3 ms | 48.5 ms | 60.4 ms |

Before, the whole search was done again, up to three times, when the date of a found file had changed. Now only the list is sorted again.

### Asked through the pipe

28 December 2026, 2.2 million names, the installed service. This is the time from the question until the first 200 rows are there. The first version was slower than on the copy above, because Windows saves power on services. Since then the threads that search tell Windows that somebody is waiting, and after a backslash only names that start with the rest are looked at more closely.

| Typed | Found | First version | Now |
|---|---|---|---|
| `er` | 341,565 | 15.8 ms | 11.5 ms |
| `in` | 456,771 | 20.2 ms | 12.6 ms |
| `*.pdf` | 546 | 3.5 ms | 3.0 ms |
| `windows\s` | 83,888 | 131.8 ms | 21.2 ms |
| `*.` | 1,572,740 | 61.7 ms | 37.0 ms |
| `e` | 1,641,057 | 70.2 ms | 60.9 ms |

## From a key press to the rows on the screen

28 December 2026, the installed app and the installed service. Fourteen searches typed letter by letter, 91 key presses that gave a search of two letters or more. The target is 50 ms for 95 of 100 key presses.

| Typing | Middle | 95 of 100 within | Slowest |
|---|---|---|---|
| 110 ms between two keys | 16 ms | 37 ms | 45 ms for `*.` |
| 60 ms between two keys | 16 ms | 34 ms | 43 ms for `*.` and `windows\s` |

The first installed version needed 75 ms for 95 of 100. A test the night before had said 41 ms, with a copy of the names in an ordinary program. Only the installed service shows the real speed.

29 December 2026, after phase 3, the same fourteen searches in the finished app, 88 key presses. The clock now stops one frame later than before, so these numbers are a little higher.

| Where | Middle | 95 of 100 within |
|---|---|---|
| Everywhere | 21 ms | 40 ms |
| Only in one folder | 21 ms | 48 ms |

29 December 2026, after phase 4, when results became an ordinary list. Fourteen other searches, 67 key presses, and the phase 3 version measured with the same script on the same evening. The screen now shows 144 pictures per second, so all numbers are a little lower than before.

| Where | Phase 3 | Phase 4 |
|---|---|---|
| Everywhere, one run each | 24 ms, and 95 of 100 within 43 ms | 24 ms and 35 ms |
| Everywhere, the finished phase 4, middle of five runs | | 16 ms and 29 ms |
| Only in Documents, middle of three runs | 20 ms and 38 ms | 19 ms and 36 ms |
| Only in a folder where nearly nothing is found, middle of five runs | | 30 ms and 43 ms |

A search in one folder that finds nothing takes longer, because the app then asks if the service knows that drive at all.

## All results of a search

29 December 2026, asked through the pipe of the installed service, 2.2 million names. The app needs all rows to sort them. This is the time after the first 500 rows.

| Typed | Found | Time | Size |
|---|---|---|---|
| `ext:txt` | 10,955 | 55 ms | 1.9 MB |
| `bu` | 34,035 | 196 ms | 6.6 MB |
| `ext:png` | 55,010 | 187 ms | 11.0 MB |
| `ext:dll` | 72,755 | 226 ms | 13.0 MB |
| `kind:file`, the first 100,000 | 1,837,147 | 381 ms | 19.2 MB |
| `e`, the first 100,000 | 1,643,654 | 1,401 ms | 18.3 MB |

The service reads the size of a file again when it has changed since it was shown last, which is why `e` takes so long. 13 of 19 searches found fewer than 100,000 names, and all of those were there within 240 ms.

Memory: with 10,000 results for `e` in one pane and 69,065 for `index` in the other, the app takes 64 MB without WebView2, and 33 MB at the start. The service takes 241 MB for 2.23 million names, and 259 MB while the results for `e` are on the screen.

A new, renamed or deleted file was in the results after 0.6 to 1.1 seconds, and in the folder beside them after 0.2 to 0.3 seconds.

## Starting

29 December 2026, from starting the program until its window shows files, the middle of five starts right after each other: 443 ms, and 477 ms for the phase 3 version.

## Opening a folder with 100,000 files

29 December 2026, the finished app, from the key press until the rows are painted. The files are empty, on the internal drive, and Windows had them in memory. For Explorer it is the time until its status bar says "100,000 items", as another program sees it.

| | First time | Middle of the next five | Target |
|---|---|---|---|
| Klarsyn, first rows and all of it | 142 ms | 138 ms | 300 ms, and 1 second for all of it |
| Explorer | 986 ms | 524 ms | |

After phase 4 it is 139 ms, and 153 ms the first time.

A new file in this folder was on the screen after 142 to 315 ms. In a folder with 300 files it took 254 ms. The target is half a second.

## Scrolling

29 December 2026, the finished app, the same 100,000 files, a screen with 60 pictures per second. A frame is late when more than 25 ms pass between two of them.

| Scrolling | Frames | Late at first | Late now |
|---|---|---|---|
| 1,500 pixels per second | 228 | 1 | 0 |
| 8,000 pixels per second | 229 | 1 | 0 |
| With a mouse wheel, 60 steps | 182 | 48 of 134 | 0 |

The list is see-through, and the browser scrolls such a box on the same thread that draws the page. `will-change: scroll-position` moves it to the graphics card. No row was ever empty, and a jump to the middle of the list took 9 ms.

After phase 4, with two panes beside each other and a screen with 144 pictures per second: the same folder on the left, and 69,082 results on the right. No frame was late in any of the six, the longest took 17 ms, and no row was empty. A jump to the middle of the results took 13 ms.

## Right-click menu

1 January 2027, the finished app, a folder with 100,000 files, from the click until the menu is painted. Twenty clicks, each on another row. The target is 50 ms.

| Where | Middle | Fastest and slowest |
|---|---|---|
| On a file | 12 ms | 4 and 17 ms |
| On empty space | 10 ms | 3 and 16 ms |

## File actions

1 January 2027, the finished app, files of 1 KB on the internal drive, from the key press. Windows' own engine does the deleting, and `CopyFileExW` the copying, one file after the other. Phase 8 is about doing this faster, so the numbers for the whole job are there to compare with.

| What | The rows change | The whole job |
|---|---|---|
| Copying 10,000 files to the other pane | After 135 ms | 6.8 s |
| Putting 3,000 files in the Recycle Bin | After 122 ms | 10.1 s |

The first version asked Windows three times about each of the 10,000 files before it showed anything, and that took 733 ms. Now it reads their folder once.
