# Progress

**Now:** phase 0, project and two risk checks. The code is in pull request #1 and CI is green. Bekir still has to try the window by hand and run the scan of `C:`.

| Phase | State |
|---|---|
| 0 Project and two risk checks | In review |
| 1 A name index you can trust | |
| 2 The search window | |
| 3 Browsing | |
| 4 Tabs and two panes | |
| 5 File actions and right-click | |
| 6 Search inside files | |
| 7 USB and external drives | |
| 8 Speed | |
| 9 Installer and portfolio | |

## Good to know

- **Vitest and `c:\`.** From a folder written with a small `c:`, Vitest says it "failed to find the current suite". It is an open bug in Vitest (#10692, #11872). Claude Code's shell can start there, so `cd` to the project with a capital `C:` before `npm run check`.
- **`npm run release` doesn't work yet.** The `real-files` feature and `windows/hooks.nsh` come in phase 2, with the first installer.

## Phase 0

### The laptop on 27 December 2026

Intel i7-12700H, 16 GB memory, Windows 11 Home 26H2 (build 26300), one NTFS drive. Rust 1.101, Visual Studio Community 2026 with the C++ tools, Node 24.11.1, WebView2 148.

`docs/look.png` is still missing.

### Done when

| Line | State |
|---|---|
| CI is green on GitHub | Yes |
| The window looks right and moves smoothly | Acrylic, both themes, transparency on and off, and the three buttons are checked. Bekir still judges the look, dragging and resizing by hand |
| The scan of `C:` finishes | Bekir runs it, because it needs admin |

### Numbers

| What | Number |
|---|---|
| Names on `C:` that a normal user can see | 2,035,402, listed folder by folder in 54 s. The scan should find a little more |
| The scan of `C:` (release build) | Not measured yet |
| The scan of `C:` on GitHub's machine (development build) | 1,465,015 names in 16.9 s with at most 46 MB. 1,181,423 files and 219,033 folders, so 64,559 are extra names of files with several |

`C:` has more names than the 1.5 million that sections 6 and 14 count with. At the prototype's 124 MB for 1.5 million, the index would take about 170 MB here, so check the memory target early in phase 1.
