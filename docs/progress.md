# Progress

**Now:** phase 5 is done and waits in a pull request. Phase 6 is next, in a new session, after the merge.

| Phase | State |
|---|---|
| 0 Project and two risk checks | Done |
| 1 A name index you can trust | Done |
| 2 The search window | Done |
| 3 Browsing | Done |
| 4 Tabs and two panes | Done |
| 5 File actions and right-click | Done |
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
- **Trying out a window beside the installed app.** Both use the same browser folder, and WebView2 refuses the second one when its settings are different, such as a debugging port. Give the test its own folder with the environment variable `WEBVIEW2_USER_DATA_FOLDER`.
- **Trying and measuring the window** goes through WebView2's debugging port. The scripts for typing, scrolling, starting and keys are in `target/drive` on Bekir's laptop. They aren't in git, and `cargo clean` removes them.
- **The virtual drive tests** need admin rights, so only CI runs them. The one of the service prints a seed. The environment variable `KLARSYN_SEED` makes the same random changes again, also for the random file actions of the app.
- **A second drive without admin rights.** `subst T: <a folder in the sandbox>` gives that folder a letter, and then Klarsyn takes it for another drive. `subst T: /d` takes the letter away.
- **A finished app that can't touch real files** comes from `npx tauri build --no-bundle`. The scripts that drive it with the mouse, the keys and a window of Explorer are in `target/e2e` on Bekir's laptop, with the same warning about `cargo clean`.
- **The question for admin rights** has a test that somebody must answer: `cargo test -p klarsyn-winfs -- --ignored --nocapture admin_rights`. Say yes, yes and no. It only uses files in the sandbox, which it makes so that changing them needs admin rights.
- **Windows' engine can ask something itself** when a check of ours is missing, and then a test stands still. Bekir would see that question on his screen. `target/hidden.exe` runs a program on a desktop that nobody sees.

## Phase 5

### Done when

| Line | State |
|---|---|
| A test proves that the sandbox check stops writes outside the sandbox | Yes. It tries every function that changes files, in four places outside the sandbox, two of them through a link, and nothing changes there. Another test tries it with `..` in the path |
| Copy, move, rename, delete, new folder and undo pass every `winfs` test in section 17 | Yes, 72 tests. GitHub's machine runs two more, with a second drive, a full drive and symbolic links. The app also does random copies, moves, renames, deletes and undos on real files, and takes all of them back at the end |
| Copy and paste, and drag and drop, work both ways with Explorer. Files can be dragged into the other pane, and over a tab to open it | Yes, in the finished app with the real mouse, the real clipboard and a window of Explorer |
| The keys for file actions work on a Danish keyboard | Yes. All of them were pressed as physical keys on the Danish layout, and the result was looked up on the disk |
| Deleting a folder that holds a junction leaves the junction's target untouched | Yes, tested for the Recycle Bin and for good |
| The right-click menu opens within its target | Yes, after 12 ms in a folder with 100,000 files. The target is 50 ms |

The other numbers are in `docs/benchmarks.md`.

### What Bekir chose on 1 January 2027

- Tests may put their own files in his real Recycle Bin, and take them out again.
- Closing the window during a copy hides it. The program ends when the copy is done, and comes back when it has a question.
- Deleting search results asks first when some are in system and app folders.
- Folders with the same name are put together, as in Explorer. Only files that are in both are asked about.

### What came out differently

- **Windows' engine has traps** that nobody has written down. The worst one: a file that is too big for the Recycle Bin is deleted for good, and Windows says "to the Recycle Bin" while it does that. Section 12 has all of them.
- **Dragging is our own code.** `tauri-plugin-drag` can't offer a copy and a move at the same time, and Tauri doesn't say which keys are held.
- **Admin rights** didn't work at first. Bekir made a folder in `C:\Program Files` with the installed version, said yes, and was told that it failed, although it was there. Windows' engine reports a file as refused before it reports it as done, when it asks for the rights itself. It also left files out without a word. Now Klarsyn asks first, once for a whole action.
- **Two jobs never work on the same files.** That wasn't in the plan. Without it, somebody could delete a folder that looked empty while its files still waited to be moved.
- **Ctrl+Z waits** while something newer is going on. Otherwise it would take back what was done before that.
- **Five reviews at the end** looked for lost files, crashes and things that aren't true, and proved more than 30 mistakes. All of them are fixed, and nearly all have a test now. The worst: a program saves a file while its folder moves to another drive, and the new version is lost.
- **Mistakes on purpose,** one at a time, to see whether the tests notice. Of 75 in the window code they noticed 55 at first, and of 69 in the Rust code that only looks and shows 61. Now they notice all that matter.
- **The code that deletes and moves wasn't tried like that.** Running it broken is too dangerous on a laptop with real files. It would need a virtual machine.
- **Short names.** On GitHub's machine the way to the temporary folder has one (`RUNNER~1`). Tests that compare paths as text fail there and not here. To see that before a push, run them with a `TEMP` that has a long name and is written the short way.

### For later phases

- Not there: redo, files straight from an e-mail or a zip file, and a list that scrolls while files are held at its edge.
- In a narrow window F7 and F8 go to the other pane, although nobody sees that one.
- A new folder in a protected place asks twice, once to make it and once to give it its name.
- Nobody has tried yet: a real USB stick, and a screen with another scale than 100%.
- Copying and deleting many small files is as fast as Windows' own engine, and no faster. Phase 8 is about that.

## Phase 4

### Done when

| Line | State |
|---|---|
| Tabs and panes come back after a restart | Yes. Three tabs, one of them with two panes, were there again after the app was ended by force. The one with a search came back as its folder |
| Every key in the table that doesn't need file actions works on a Danish keyboard | Yes. All of them reach the window when they are pressed on the Danish layout. What they do was checked in the finished app. For Enter, Ctrl+Enter, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+W and Ctrl+Shift+T that was with keys sent to the page, because the laptop was in use, and for all others with physical keys |
| Search results can be selected, sorted and looked at beside the other pane | Yes, on the real index, with results on one side and a folder on the other |

The line about the keys said "every key in the table" before. The keys for files need phase 5, and Win+Shift+E waits for phase 8, so the specification says that now. Dragging files over a tab or into the other pane moved to phase 5 as well.

### What Bekir chose on 29 December 2026

- A new tab shows the folder that is open, with the cursor in the search field.
- The down arrow goes from the search field to the list, because Delete must mean the file in phase 5.
- Results have the same column names as folders. The third click puts the best match first again.
- With more than 100,000 results the best 10,000 are shown, and they can't be sorted.

### What came out differently

- **The service didn't change.** Results go into the same kind of list as folders, so sorting, selecting and live updates were there already. The app fetches all rows for that, which takes at most a quarter of a second for 72,000 results.
- **The service can't sort by size.** A new file has the size 0 in the index until its row is shown. Sorting everything needs those sizes first.
- **Typing puts the best match first again,** also after sorting. Otherwise Enter opens another file than the one somebody is looking for.
- **A search in the other pane** can stop one that is still going on. The window then asks again.
- **Older mistakes that showed up:** after sorting a folder, the down arrow went to where the first file was by then. After a click on a row, the keys were lost when that row was scrolled away. And a heading in the results could stand in the wrong place.

### For later phases

- Tabs can't be moved, and both panes are equally wide.
- Enter opens only the file with the cursor, also when several are selected.
- Sorting by size over the whole drive needs a change in the service, see section 6.

## Phase 3

### Done when

| Line | State |
|---|---|
| The folder and scrolling targets are met | Yes, in the finished app. A folder with 100,000 files is complete after 138 ms, and no frame was late, see `docs/benchmarks.md` |
| The order matches Explorer's in a test folder with numbers, æ, ø, å and mixed capitals | Yes. A test in `winfs` compares every pair of 41 names with Explorer's own comparison |
| A file made in Explorer shows up within half a second without moving the list | Yes, after about 0.3 s, and the first row on the screen stayed on the same pixel. The file was made by a script and not by Explorer |

### What Bekir chose on 28 December 2026

- Æ, Ø and Å go where Explorer puts them. His Windows region is English (Denmark), so `Århus` is under A.
- The window opens with the last folder, and the cursor is in the search field.
- Every folder remembers how it is sorted.
- A button in the pane header pins the open folder.
- The search examples are behind a small "?" in the search field.

Bekir installed it over the phase 2 version on 29 December and finds that it looks good and feels fast.

### What came out differently

- **No `notify`.** While a folder is watched, nobody can rename the one above it. Explorer has that problem too. Klarsyn looks at the date of the folder instead.
- **Ctrl+A** takes only the files that were there when it was pressed.
- **See-through lists scroll slowly** in a browser, unless they are told not to. Only a measurement in the finished app showed it.
- **Icons at the start.** Windows says that a file has no icon when several threads ask before the first one has its answer. A test with a new process shows it every time.
- **Development builds** keep their settings in the sandbox, so they don't change those of the installed app.

### For later phases

- Live search results, and selecting several of them, come in phase 4, when results become an ordinary list. Win+Shift+E waits for phase 8.
- Selecting with a frame drawn by the mouse isn't there, and Enter opens only the file with the cursor.
- The app takes 42 MB without WebView2 while a folder with 100,000 files is open.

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
