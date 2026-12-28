# Progress

**Now:** phase 3 is under way on the branch `phase-3-browsing`. Bekir has approved the plan, see below.

| Phase | State |
|---|---|
| 0 Project and two risk checks | Done |
| 1 A name index you can trust | Done |
| 2 The search window | Done |
| 3 Browsing | Under way |
| 4 Tabs and two panes | |
| 5 File actions and right-click | |
| 6 Search inside files | |
| 7 USB and external drives | |
| 8 Speed | |
| 9 Installer and portfolio | |

## Good to know

- **Vitest and `c:\`.** From a folder written with a small `c:`, Vitest says it "failed to find the current suite". It is an open bug in Vitest (#10692, #11872). Claude Code's shell can start there, so `cd` to the project with a capital `C:` before `npm run check`.
- **The trust test.** `npm run service:dev -- audit C:` compares the index with the drive. What the admin window prints is also in `target\service.log`.
- **The installed service and `npm run service:dev`** use the same pipe, so only one of them can run. Stop the installed one first, in an admin terminal: `& "C:\Program Files\Klarsyn\klarsyn-service.exe" stop`.
- **The window in development** talks to whichever of the two is running. Its status line shows how fast typing is. `npm run tauri dev -- --release` has the speed of a finished build.
- **What needs the installed service** is tested by `scripts/test-installer.ps1`, only on GitHub's machine.
- **GitHub runs the tests for free,** because the repo is public since 28 December 2026. When it was private, another project had used up the account's minutes.
- **The virtual drive test** needs admin rights, so only CI runs it. It prints a seed. The environment variable `KLARSYN_SEED` makes the same random changes again.

## Phase 3 (under way)

### What Bekir chose on 28 December 2026

- Æ, Ø and Å go where Explorer puts them. His Windows region is English (Denmark), so `Århus` is under A.
- The window opens with the last folder, and the cursor is in the search field.
- Every folder remembers how it is sorted.
- A button in the pane header pins the open folder. Desktop, Documents and Downloads are pinned from the start.
- The search examples move behind a small "?" in the search field.
- Hidden files follow Explorer's setting at first, without the ones that Windows protects. The status line says how many are left out.
- Searches are steps in the history too. There is no Up button, only Alt+Up and the path in the header.
- Not in this phase: live search results and selecting several of them (phase 4), and Win+Shift+E (phase 8).

### Still to be changed in INSTRUCTIONS.md

- **No `notify`.** While a folder is watched, nobody can rename the one above it. Tested here, and an Explorer window has the same problem. Klarsyn asks for the date of the open folder four times a second instead, and reads the folder again when it is another one. Saving a file doesn't change that date, so the folder is also read every two seconds.
- **Ctrl+A** takes only the files that were there when it was pressed. "Everything except these ids" would also take files that come later.
- **The first 200 rows** are only shown early when a folder takes more than 0.1 s. All of a folder with 100,000 files took about 0.1 s.
- **Section 11** says that Æ, Ø and Å come after Z, which is only true with a Danish region. The table of commands has other names now, see `src-tauri/src/lists.rs`.
- **Development builds** keep their settings in the sandbox, so they don't change those of the installed app.

### Written so far

- `crates/winfs`: `folder.rs`, `drives.rs`, `icons.rs`, and shortcuts to folders in `shell.rs`
- `src-tauri`: `list.rs` (rows, order, ids), `lists.rs` (open folders and changes from outside), `places.rs` (address, sidebar), `icons.rs`, and the new settings

### Next

1. Search in this folder: put `in:"the real path"` in front of the query. When nothing is found, ask if the service knows the drive at all. Without the service, or when the query gets longer than 512 characters, walk through the folder.
2. The window: sidebar, pane header, folder list, history, selection, keys, "This folder" in the search field, and texts in both languages. `src/lib/api.ts` still calls `show_in_folder`, which is gone from Rust.
3. Measure the folder and scrolling targets, update the documents, and open the pull request.

## Phase 2

### Done when

| Line | State |
|---|---|
| The typing target in section 14 is met | Yes, 95 of 100 key presses within 37 ms, measured on the installed app. The first installed version needed 75 ms, see `docs/benchmarks.md` |
| Stopping the service gives the right message and the app keeps working | Yes, with a stand-in for the service that was stopped and started while the window was open. The window says it within a second, and shows results again by itself. Stopping the installed service is part of the installer test |
| The pipe tests in section 17 pass | Yes, `cargo test -p klarsyn-service`, as a normal user |
| `npm run release` makes an installer, and after installing it search works without an admin terminal | Yes. Bekir installed it on the laptop, and it had 2,221,699 names, up to date. On GitHub's machine `scripts/test-installer.ps1` also stops it, crashes it, installs over it and removes it |

### Numbers

| What | Number |
|---|---|
| A new file is found | 0.04 to 0.14 s after it was made, on GitHub's machine |
| Memory of the installed service | 215 MB for 2.2 million names, which is 97 MB for a million. Section 14 allows 100. At most 282 MB since it started |
| The installer | 2.2 MB |

Bekir tried the installed app on 28 December. A new file on the desktop was there at once, Danish came without starting the window again, and the look fits the picture. He stopped the service in an admin terminal, and the button in the window started it again.

**After a restart** the installed service starts by itself. Checked on 28 December, after a full restart: it started 19 s after Windows did. When it was asked, about a minute after the start, it had 2,223,186 names, up to date, and it found a file that was made after the installation.

### What came out differently

- **Windows slows services down** to save power, so every search in the installed service took one and a half times as long. Measure speed with the installed service, and not with a program that does the same.
- **A program could have stopped the service** by never closing its side of the pipe. The test for eight connections found it.
- **Opening files.** Windows' shell can't open everything it can list, see "Long and odd names" in section 11. The window says so when it happens.
- **The new picture.** Bekir replaced `docs/look.png` during the phase. Red took the place of green, and section 13 has the new colours with their contrast.
- **`Dokumenter`.** Windows runs in English here, but it still shows some folders under another name. `Public Documents` and `Start-up` are good for trying it.

### For later phases

- Results with rows stay as they were found until something is typed again. Phase 3 builds live updates for folders, and phase 4 makes the results an ordinary list. One of them should make results live too.
- Phase 3 brings Windows' own icons, and the search in the current folder for when the service isn't running.

## Phase 1

### Done when

| Line | State |
|---|---|
| Every row in the section 6 table passes, and so do the random tests | Yes, `cargo test -p klarsyn-core`. The random test also ran 24,000 random drives with 288,000 queries once, and it caught all eight mistakes that were put in the code on purpose |
| `audit C:` finds nothing missing and nothing extra, right after a scan and after a restart | Yes. Right after a scan on 27 December 2026: 2,205,138 names compared, 0 missing, 0 extra, and every folder could be opened. After a restart on 28 December: 2,204,979 names, 0 missing, 0 extra. That time the console had been closed without saving, so the saved index was almost an hour and a half old |
| The virtual drive test is green in CI | Yes, with 10,000 changes while the log is followed, five scans in the middle of them, a restart, and a log that is thrown away |
| Queries of two letters or more take under 30 ms on the real index | Yes, 2 to 8 ms for names and 17 ms for part of a path, see `docs/benchmarks.md`. On a copy of the names that a normal user can see, all 1,521 pairs of letters, digits, `.`, `_` and `-` stayed under 30 ms, and the slowest took about 12 ms |

### Numbers

| What | Number |
|---|---|
| The scan of `C:` | 2,205,146 names in 28.8 s, no unreadable records |
| Reading the whole change log after it | 376,548 changes in 1.2 s |
| Saving the index | 173 MB in 0.2 s |
| Listing every folder for the audit, on all cores | 19 s |
| Loading the saved index | 2,205,151 names in 0.25 s, and in 0.43 s just after a restart |
| Catching up after the restart | 30,291 changes in 0.16 s |
| Memory | 204 MB while it follows the drive, which is 97 MB for a million names. Section 14 allows 100. At most 274 MB while loading, and 460 MB in the run with the scan and the audit |

Bekir tried the console on 28 December. A new file was there in the next search, `in:` with a folder's name found only what is in it, and `*.pdf` had the newest files first.

The names that phase 0 couldn't explain are in folders that are closed to a normal user. With the right to make backups, the audit lists every one of them.

### For phase 2 (all done, except one letter)

- `Dokumenter` must find `Documents` (section 6). The app does that, so it isn't there yet.
- The console follows only `C:`. The service must do it for every internal NTFS drive.
- The service is ready to say how complete the index is (`State` in `drive.rs`). The window must show it.
- One letter takes 83 ms. On a copy of the names it was 23 to 41 ms, without reading changed sizes and dates again. If typing feels slow, look there first.

## Phase 0

### The laptop on 27 December 2026

Intel i7-12700H, 16 GB memory, Windows 11 Home 26H2 (build 26300), one NTFS drive. Rust 1.101, Visual Studio Community 2026 with the C++ tools, Node 24.11.1, WebView2 148.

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
