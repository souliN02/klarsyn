# Progress

**Now:** phase 0, project and two risk checks. The code is written. Bekir still has to try the window by hand and run the scan of `C:`.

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
| CI is green on GitHub | |
| The window looks right and moves smoothly | Bekir tries it by hand |
| The scan of `C:` finishes | Bekir runs `npm run service:dev` |

### Numbers

Not measured yet.
