# Progress

**Now:** phase 0 is done and waits in pull request #1. Phase 1 is next, in a new session, after the merge.

| Phase | State |
|---|---|
| 0 Project and two risk checks | Done |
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
| The window looks right and moves smoothly | Yes. Bekir tried moving it, the taskbar, and light, dark and transparency. He finds it not very glassy yet, so look again in phase 2, when the search field arrives |
| The scan of `C:` finishes | Yes, see the numbers |

### Numbers

| What | Number |
|---|---|
| Names on `C:` that a normal user can see | 2,035,402, listed folder by folder in 54 s. The scan found 162,299 more. At least 82,740 of those are in `WindowsApps`, which is closed to a normal user. The trust test in phase 1 has to account for the rest |
| The scan of `C:` (release build) | 2,197,701 names in 25.0 s with at most 223 MB. 1,432,046 files and 385,140 folders, so 380,515 are extra names of files with several |
| The scan of `C:` on GitHub's machine (development build) | 1,465,015 names in 16.9 s with at most 46 MB. 1,181,423 files and 219,033 folders, so 64,559 are extra names of files with several |

**Memory to watch in phase 1.** `C:` has more names than the 1.5 million that sections 6 and 14 count with. At the prototype's rate the index takes about 180 MB here, and section 14's rate allows 220 MB. The scan alone peaks at 223 MB, so the service may reach about 400 MB while it scans and then drop. Measure both.
