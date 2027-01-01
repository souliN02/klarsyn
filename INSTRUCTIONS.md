# Klarsyn: build instructions

Klarsyn is a file explorer for Windows 11 that finds every file, reacts at once and looks like glass. This file is the full specification, written so any coding agent or person can build from it. `CLAUDE.md` holds the short working rules for Claude Code.

**How to use it.** Read sections 1 to 4 once. After that, open the phase you are working on in section 18 and read the sections it names.

1 Goal · 2 Decisions · 3 Parts · 4 Repo layout · 5 Setup · 6 Search by name · 7 A complete index · 8 The search service · 9 Search inside files · 10 USB drives · 11 Folders, tabs, panes · 12 File actions · 13 The look · 14 Speed targets · 15 Settings and privacy · 16 Words in the app · 17 Tests · 18 Phases · 19 Later · 20 Traps

---

## 1. Goal

Explorer is slow to open, slow in big folders, slow on right-click and slow to copy. Its search also misses files that are there: only some folders are in its index, it looks for words so a piece from the middle of a name can be missed, and the index can be out of date.

Klarsyn makes four promises. When two of them pull in different directions, the one higher up wins.

1. **Never lose or damage a file.**
2. **Never miss a file without saying so.** A search finds every name that contains what was typed, wherever in the name it is. If the index isn't complete right now, the app says that.
3. **Never make the user wait for the disk.** The window reacts at once and fills in as data arrives.
4. **Look good.** Glass, in light and dark.

Klarsyn isn't the first of its kind. [Arke](https://github.com/Koimsurai/Arke) is also a Rust explorer with a service that reads the drive's file table. Its licence is AGPL-3.0 and ours is MIT, so never copy code from it.

---

## 2. Decisions

### Chosen by Bekir

| Question | Answer |
|---|---|
| What is it for? | His daily explorer on his own PC, and a public portfolio project |
| Built with | Rust for all file and search work, Tauri 2 and React for the window, VS Code as editor |
| Admin rights | Approved once, at install. A background service reads the drive. The app runs as a normal user |
| Search covers | Names on the internal drive, names on USB and external drives, text inside files in his own folders |
| Must be in version 1 | Tabs, and two panes side by side |
| Where speed matters | Opening a window, big folders, right-click, and copying, moving and deleting |
| Look | Its own look: glass, like an iPhone |
| App language | English, with Danish as a setting |

### Defaults (change them here first, then in the code)

| Default | Value |
|---|---|
| Name and id | Klarsyn (Danish for seeing clearly), `dk.bekir.klarsyn`, repo `souliN02/klarsyn` |
| Windows | 11 only, 64-bit |
| Licence | MIT |
| Not in version 1 | Preview pane, thumbnails, the full Windows right-click menu, network drives, extras for OneDrive |
| Delete | Always to the Recycle Bin. Permanent only with Shift+Delete and a question |
| Internet | Never used. No telemetry, no update check |
| Win+E and double-clicking folders | Stay with Explorer until Bekir turns it on (phase 9) |

---

## 3. How the parts fit together

```
┌─ klarsyn.exe ─── normal user ──────────┐        ┌─ klarsyn-service.exe ─── system ──┐
│ React window: draws the rows on screen │        │ Name index in memory              │
│ Rust core: folder lists, file actions, │◄─pipe─►│ Reads the drive's file table      │
│ text search, settings                  │        │ Follows the drive's change log    │
└───────────────┬────────────────────────┘        │ Answers searches, changes nothing │
                │ starts                          └───────────────────────────────────┘
┌───────────────▼────────────────────────┐
│ klarsyn.exe --text-worker              │
│ Pulls text out of PDF and Word files   │
│ Low priority, allowed to crash         │
└────────────────────────────────────────┘
```

Why it is split like this:

- Only the service has extra rights, so it is kept tiny. It can read the file table and answer questions, nothing else.
- Everything that changes files runs in the app as the user, so Windows' own permissions apply.
- Files from strangers can crash a PDF reader. That happens in the worker, where it can't take the window down.

### Libraries (versions checked 27 December 2026)

| Job | Use |
|---|---|
| App shell | `tauri` 2.13 with `single-instance`, `global-shortcut`, `autostart`, `window-state` plugins |
| Windows calls | `windows` 0.101, `windows-service` 0.8 |
| File table and change log | `ntfs-reader` 0.6 |
| Fast text matching, threads | `memchr` 2.8, `rayon` 1.12, `unicode-normalization` 0.1 |
| Pipe | `tokio` 1.55 named pipes, `serde_json` |
| Text search | `rusqlite` 0.44 with `bundled`, `zstd` 0.14, `pdf-extract` 0.12, `zip` 9, `quick-xml` 0.43, `calamine` 0.41, `encoding_rs` 0.8 |
| Watching the folders of the text search (phase 6) | `notify` 9 |
| Errors and logs | `thiserror` 2, `tracing` 0.1 with `tracing-appender` 0.2 and `tracing-subscriber` 0.3 |
| Rust types to TypeScript | `ts-rs` 12 |
| Window | React 19, TypeScript, Vite 8, Tailwind 4, `@tanstack/react-virtual` 3. What must outlive a component is in a small `Store` of our own (`src/lib/store.ts`) |
| Icons and font | `@phosphor-icons/react` 2, `@fontsource-variable/inter` 6 |
| Tests and lint | `proptest`, `tempfile`, Vitest, Biome, clippy, rustfmt |

Another library needs a reason in the pull request.

---

## 4. Repo layout

```
klarsyn/
  Cargo.toml          workspace (crates/* and src-tauri), and the release profile
  crates/
    core/             matching, ranking, query parsing, names for files. No Windows calls, no Tauri
    protocol/         the messages between app and service
    winfs/            everything that calls Windows: folder lists, file actions, clipboard, dragging, drives, icons, shell
    service/          klarsyn-service.exe
  src-tauri/          the app: commands, windows, pipe client, jobs and undo, text index, text worker
    tauri.conf.json, tauri.release.conf.json
    windows/hooks.nsh installer steps for the service
  src/                React: components/, features/, lib/api.ts, locales/en.ts, locales/da.ts
  scripts/            dev-service.ps1
  docs/               progress.md, benchmarks.md, look.png
```

- The packages are called `klarsyn-core`, `klarsyn-protocol`, `klarsyn-winfs` and `klarsyn-service`. The app itself is `klarsyn`.
- `core` starts with `#![forbid(unsafe_code)]`. Unsafe code lives only in `winfs` and `service`, and every block has a `// SAFETY:` line saying why it is fine.
- React calls Rust only through `src/lib/api.ts`, one function per command. `cargo test` writes the types for it to `src/lib/rust/` with `ts-rs`.

---

## 5. Setting up the computer

Rust was not installed on Bekir's laptop when this was written, so start here.

1. **C++ build tools.** In Visual Studio Installer, tick "Desktop development with C++". If Visual Studio is already there, choose Modify and add it. If not, install Visual Studio Build Tools and tick the same box.
2. **Rust.** Then open a new terminal.
   ```powershell
   winget install --id Rustlang.Rustup
   rustup default stable-msvc
   rustc --version      # 1.94 or newer
   node --version       # an LTS version, 22.12 or newer
   ```
3. **VS Code extensions:** rust-analyzer, Tauri, Even Better TOML, CodeLLDB, Tailwind CSS IntelliSense, Biome.
4. **The project.** On Bekir's laptop the folder is called `fileExplorer`. Only the repo is called `klarsyn`.
   ```powershell
   npm install
   npm run tauri dev
   ```
   Never run `create-tauri-app` in this folder. It deletes everything in the folder it is given, apart from `.git`.

VS Code and Claude Code always run as a normal user, never as administrator.

### Scripts in package.json

```json
{
  "dev": "vite",
  "build": "tsc && vite build",
  "build:all": "cargo build --release -p klarsyn-service && npm run build",
  "tauri": "tauri",
  "service:dev": "powershell -ExecutionPolicy Bypass -File scripts/dev-service.ps1",
  "test": "vitest run && cargo test --workspace",
  "check": "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && biome check . && tsc --noEmit && npm run test",
  "release": "tauri build --features real-files --config src-tauri/tauri.release.conf.json"
}
```

`scripts/dev-service.ps1` builds as a normal user and starts only the finished program as admin, so no build files end up owned by the administrator:

```powershell
# Builds the search service and starts it in an admin window. What it prints is also added to
# target\service.log. Another command goes after two dashes: npm run service:dev -- audit C:
$command = if ($args) { "$args" } else { "console" }
# Optimized, because a development build is far too slow for a whole drive
cargo build --release -p klarsyn-service
if ($LASTEXITCODE -ne 0) { exit 1 }
$run = "[Console]::OutputEncoding = [Text.Encoding]::UTF8; & { Get-Date; & '$PWD\target\release\klarsyn-service.exe' $command } | Tee-Object -Append '$PWD\target\service.log'"
Start-Process -Verb RunAs powershell -ArgumentList "-NoProfile", "-Command", $run
```

### src-tauri/tauri.conf.json

Both files are checked against Tauri's own schema. Three settings are easy to get wrong: `perMachine` (section 8), `dragDropEnabled` (section 12) and `visible: false` (the window is shown after React has painted, so there is no white flash).

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "Klarsyn",
  "version": "0.1.0",
  "identifier": "dk.bekir.klarsyn",
  "build": {
    "beforeDevCommand": "npm run dev",
    "devUrl": "http://localhost:1420",
    "beforeBuildCommand": "npm run build:all",
    "frontendDist": "../dist"
  },
  "app": {
    "windows": [
      {
        "label": "main",
        "title": "Klarsyn",
        "width": 1240,
        "height": 780,
        "minWidth": 720,
        "minHeight": 480,
        "visible": false,
        "decorations": false,
        "transparent": true,
        "noRedirectionBitmap": true,
        "dragDropEnabled": true,
        "browserAcceleratorKeys": false,
        "windowEffects": { "effects": ["acrylic"] }
      }
    ],
    "security": {
      "csp": {
        "default-src": "'self'",
        "img-src": "'self' data: http://icon.localhost",
        "style-src": "'self' 'unsafe-inline'",
        "connect-src": "ipc: http://ipc.localhost"
      }
    }
  },
  "bundle": {
    "active": true,
    "targets": ["nsis"],
    "windows": {
      "nsis": {
        "installMode": "perMachine",
        "installerHooks": "./windows/hooks.nsh"
      }
    }
  }
}
```

### src-tauri/tauri.release.conf.json

`npm run release` adds this file on top. It has to be separate, because Tauri's build script stops when a file listed under `resources` doesn't exist, and in development the finished service isn't there.

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "bundle": {
    "resources": { "../target/release/klarsyn-service.exe": "klarsyn-service.exe" }
  }
}
```

---

## 6. Search by name

### What counts as a match

- What was typed is split at spaces. Every part must be in the name, in any order. `"Quotes"` keep spaces together.
- A part matches **anywhere** in the name, with capitals ignored.
- Hyphens, underscores, dots and brackets are ordinary characters. That is why leaving something out is written `not:old` and never `-old`.
- Danish letters: `å` typed as one letter or as `a` plus a ring is the same. Plain letters also find the Danish ones, so `kokken` and `koekken` both find `Køkken`. A typed `ø` finds only `ø`.
- `*` is any text and `?` is one character. The part can still sit anywhere in the name.
- A part with `\` or `/` in it is matched against the whole path.
- Filters: `ext:pdf,docx`, `kind:folder`, `kind:file`, `in:"C:\School"`, `not:old`. Any other word before a colon is ordinary text.
  - `ext:` finds only files. `in:School`, without the whole path, is every folder called School.
  - A filter without a value, such as a lone `ext:`, is skipped, because the rest of it is still being typed.
- Windows shows some folders under a Danish name, so `Dokumenter` must find `Documents`. The app adds those folders itself by comparing with their display names.

Use these two functions as they are. A search built on them was compared with a plain one-by-one check of 1.5 million names and gave the same answers.

```rust
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Names: one form for "Å" typed as one letter or as "A" plus a ring, and no capitals.
pub fn fold_name(s: &str) -> String {
    s.nfc().flat_map(char::to_lowercase).nfc().collect()
}

/// Plain-letter spellings of an already folded name: "køkken" gives "kokken" and "koekken".
/// Empty for names that are plain ASCII, which is nearly all of them.
pub fn ascii_spellings(folded: &str) -> Vec<String> {
    if folded.is_ascii() {
        return Vec::new();
    }
    let spell = |danish_pairs: bool| -> String {
        let mut out = String::with_capacity(folded.len() + 4);
        for c in folded.chars() {
            match c {
                'æ' => out.push_str("ae"),
                'ø' => out.push_str(if danish_pairs { "oe" } else { "o" }),
                'å' if danish_pairs => out.push_str("aa"),
                _ => out.extend(c.nfd().filter(|c| !is_combining_mark(*c))),
            }
        }
        out
    };
    let mut forms = vec![spell(false), spell(true)];
    forms.dedup();
    forms.retain(|f| f != folded);
    forms
}
```

A part matches when the folded name contains it or, if the part is plain ASCII, when one of the name's ASCII spellings contains it. Check part by part, so `køkken cafe` finds `Køkken på café.txt`.

### Test table

Names: `Budget 2026.xlsx`, `husholdningsbudget.csv`, `Gammelt BUDGET.pdf`, `Køkken.pdf`, `Køkken på café.txt`, `cafe.txt`, `Århus.docx`, `Århus rejse.md` (with `Å` written as `A` + U+030A), `aarhus.docx`, `rapport-2026_final(2).docx`, `uge 2.md`, `Uge 10.md`

| Typed | Must find exactly |
|---|---|
| `budget` | `Budget 2026.xlsx`, `husholdningsbudget.csv`, `Gammelt BUDGET.pdf` |
| `kokken`, `koekken` or `KØK` | `Køkken.pdf`, `Køkken på café.txt` |
| `køkken cafe` | `Køkken på café.txt` |
| `cafe` | `Køkken på café.txt`, `cafe.txt` |
| `café` | `Køkken på café.txt` |
| `århus` | `Århus.docx`, `Århus rejse.md` |
| `aarhus` or `arhus` | `Århus.docx`, `Århus rejse.md`, `aarhus.docx` |
| `final rapport`, `-2026_` or `(2)` | `rapport-2026_final(2).docx` |
| `*.pdf` | `Gammelt BUDGET.pdf`, `Køkken.pdf` |
| `uge ?.md` | `uge 2.md`, `Uge 10.md` |
| `"uge ?.md"` | `uge 2.md` |

### How the index is stored

- One long text buffer holds every folded name, each ending in a zero byte. A second, small buffer holds the ASCII spellings. Beside them sit plain arrays: where each name starts, the original name, the file id, the parent's id, size, date, attributes.
- The longest part of the query is searched for with `memchr::memmem` over the whole buffer, split over all cores. A binary search in the start positions turns each hit into an entry. The other parts are then checked on that entry only.
- Entries are looked up by the full 64-bit file id, never by path. Paths are built from the parent ids when a row is shown, so renaming a folder costs one change.
- **A file can have several names (hard links). Give every name its own entry** with `file.hard_links()`. `FileInfo` gives only one name per file, and the others would silently be missing.
- Removed entries are marked dead. Rebuild the buffers when more than 10% are dead.

A prototype of this design searched 1.5 million names on two CPU cores in 1 to 9 ms for ordinary words. The worst case, the single letter `e` with a million hits, took 122 ms including ranking. It used 124 MB and gave the same answers as checking every name one by one.

### Order of the results

1. The name is exactly what was typed (with or without the extension), wherever it is.
2. Ordinary folders: name starts with it, then a word in the name starts with it, then anywhere.
3. System and app folders, sorted the same way. At the top of a drive: `Windows`, `Program Files`, `Program Files (x86)`, `ProgramData` and the Recycle Bin (`$Recycle.Bin`). Anywhere: `AppData`, `node_modules`, `.git`, `target`.

A word starts with a letter or a digit. So for `*.pdf` only the date counts, and `Budget (1).pdf` doesn't come before `Budget.pdf`.

Newest first within each step. Group 3 gets its own heading with the number of files in it. Nothing is ever left out of the count.

### While typing

Search on every key press, with no built-in delay. Each query has a rising number. The service drops older queries, also halfway, and the window ignores answers to them. The answer holds the total and the first 200 rows. The rest is fetched when nothing was typed for a quarter of a second, and after that the results are a list like any other (section 11).

- **Results are live.** The search is done again every second, or less often when that would take more than a fiftieth of the time. New files come in, deleted ones go, and all others stay where they are.
- **Nobody who is typing waits for that.** The app has two connections to the service: one for what is typed, and one for the lists on the screen.
- **Sorting.** Results have the same columns as a folder. The third click on a column puts the best match first again, and so does typing. System folders stay below the rest.
- **With more than 100,000 results** the window gets the best 10,000 and says so. They can't be sorted, because the largest of those isn't the largest of all. The count is always the real one. 100,000 rows take 0.3 to 1.4 seconds, and 13 of 19 searches found fewer. The service can't sort all of them instead: it only reads the new size of a file when its row is shown.
- **The typed part of a name is marked,** by the same rules as the search, so `kokken` marks `Køkken`. Only the first place of each part.

---

## 7. Keeping the name index complete

This section is what makes promise 2 true.

### Start-up, for each NTFS drive

1. Open the change log (USN journal) and note its position **before the scan**.
2. Scan the file table with `MftScan`. Until it is done it keeps the folder names and 1 KB for every overflow record, which files with many names have. That was 223 MB for the 2.2 million names on Bekir's laptop. `Mft::new` needs about 1 KB per file, so about 2 GB there.
3. Read the change log **from its oldest change** and apply everything. The scan reads the disk, and the guide of `ntfs-reader` warns that the file table there can be some seconds behind. A file made just before the scan could then be in neither. A test in CI didn't show this (20 scans, each right after 300 changes, missed nothing), but Windows promises nothing about it. Reading old changes again does no harm, because the last one decides. If the log no longer reaches back to the noted position, more has changed during the scan than it has room for, so scan again.
4. Keep following it. Save the index and the position after the scan, when the service stops, and every time the log has grown 8 MB. One save is about 170 MB, so saving every 10 minutes would write 1 GB an hour. After a crash the log has everything since the last save.

If an internal drive has no change log (`JournalNotActive`), create one with `fsutil usn createjournal m=67108864 a=8388608 D:` and then run `fsutil volume flush D:`, because a new log knows nothing from before. Without a log the index can't stay complete. Windows gives a small drive less than it was asked for: 1 MB on a drive of 1 GB. The log then often doesn't reach back to the saved index, but such a drive is scanned again in a second.

After a restart, load the saved index and go on from the saved position (`NextUsn::Custom`). On `JournalIdMismatch` or `JournalEntryDeleted` the log no longer reaches back far enough. Throw the saved index away and scan again.

### What to do with each record

| Record says | Do this |
|---|---|
| `FILE_DELETE` with `CLOSE` | Remove by file id. Test for this first, because one record can say both created and deleted |
| `FILE_CREATE` or `RENAME_NEW_NAME` | Add or update by file id. Don't wait for `CLOSE`, or a download in progress can't be found |
| `RENAME_OLD_NAME` | Nothing, the new name follows |
| `HARD_LINK_CHANGE`, or a rename of a file with several names | Read all names of that file again: `OpenFileById`, then `NtQueryInformationFile` with `FileHardLinkInformation`, which gives every name with the id of its folder. `FindFirstFileNameW` needs a path first |
| Anything about a file that isn't in the index | Add it, and read all its names. The scan missed it |
| `DATA_*` or `BASIC_INFO_CHANGE` | Mark size and date as old. Read them again when the row is shown, at most every 30 seconds. For `DATA_*`, take the date from the record, or a file that was just edited is sorted by its old date |

Leave out the reserved records and everything under `$Extend`. Windows moves some deleted files there under random names.

### Tell the truth about the state

The service always knows which of these it is in, and the window always shows it (words in section 16): **building** with percent, **catching up** with the number of changes, **up to date**, or **not running**.

### The trust test

`klarsyn-service audit C:` lists the whole drive the ordinary way, folder by folder, and compares it with the index. Files that changed during the run are checked again. It passes when nothing is missing, nothing is extra, and every folder could be opened. Every difference is printed with its path. Some folders are closed even to administrators, so it uses their right to make backups (`SeBackupPrivilege`), which only gives access for reading.

Run it at the end of phase 1, after a restart, and before every release. CI runs the same test on a small virtual drive after 10,000 random creates, renames, moves and deletes. It also damages the index on purpose, to see that the test notices.

---

## 8. The search service

`klarsyn-service.exe` has these commands: `install`, `uninstall`, `start`, `stop`, `run` (called by Windows), `console` (for development, in an admin terminal) and `audit <drive>`.

### Security rules

1. **It is installed in Program Files.** A system service in a folder that normal programs can write to would let any program take over the PC. Tauri's default install mode puts the app in such a folder, so `perMachine` is required. The installer lets people choose another folder, so `install` refuses to run anywhere else.
2. **It only reads.** The messages are status, search, more rows, and refresh (section 10). No message writes, deletes, opens or starts anything.
3. **The pipe is closed to others.** `\\.\pipe\klarsyn-v1`, made with `first_pipe_instance(true)`, no remote clients, and the security descriptor `D:P(A;;FA;;;SY)(A;;0x12019b;;;IU)`. Signed-in users can talk to it but can't create a fake copy of it. Only the installed service can make more than one pipe with that descriptor, so `console` adds `(A;;FA;;;OW)` for whoever started it.
4. **The app checks who it is talking to.** The process id from `GetNamedPipeServerProcessId` must be the one `QueryServiceStatusEx` reports for the service. Only a build that loads its page from the development server (`cfg(dev)`) skips this, because `console` isn't known to Windows.
5. **File names are private too.** Names inside another person's profile folder, or their part of the Recycle Bin, are never returned or counted. Files in a deleted folder keep their names there. Find out who is asking from the pipe itself (impersonate, read the user's SID, revert) and look up the profile folders by SID. Never trust a user name in a message.
6. **Limits.** 64 KB per message to the service, 512 characters per query, 500 rows per answer and 8 connections. A new connection must ask something within 5 seconds, and a message that has begun must be whole within 5 seconds. After that a connection may be quiet, because a window is quiet most of the time.
7. **The saved index is locked.** `C:\ProgramData\Klarsyn` gets `D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`, so only the system and administrators can read it.
8. No network code in this crate.

### Messages

A 4-byte length (little endian), then JSON. Easy to read while debugging, and fast enough because an answer never holds more than 500 rows.

```
app      {"v":1,"id":7,"type":"search","query":"budget","limit":200}
service  {"v":1,"id":7,"type":"results","total":1512,"in_system_folders":1474,"state":"up_to_date","rows":[...]}
```

Every question gets one answer, in the same order. The app and the service send `v` in every message. If the versions differ, the app asks the user to restart the service and says why. `start` also restarts a service that is running.

### Installer steps (`src-tauri/windows/hooks.nsh`)

```nsh
; What the installer does for the search service. Tauri's own script calls these, as administrator.
; nsExec runs a program without showing a console window.

!macro NSIS_HOOK_PREINSTALL
  ; An update can't replace the service while it is running. It is stopped by its name, because a
  ; program that is already in the chosen folder could be anybody's
  nsExec::Exec '"$SYSDIR\net.exe" stop KlarsynSearch'
  Pop $0
  Sleep 1000 ; the program itself ends a moment later, and until then it can't be replaced
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::Exec '"$INSTDIR\klarsyn-service.exe" install'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONEXCLAMATION "The search service couldn't be installed, so Klarsyn can't search yet.$\n$\nIt only works in $PROGRAMFILES64, where other programs can't change it. Install Klarsyn again and keep the folder that is suggested." /SD IDOK
    SetErrorLevel 1
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\klarsyn-service.exe" uninstall'
  Pop $0
  Sleep 1000
!macroend
```

`install` registers the service (automatic start, restart on failure) and starts it. `uninstall` stops it, removes it and deletes `C:\ProgramData\Klarsyn`. `scripts/test-installer.ps1` tries all of this on GitHub's machine, because it needs admin rights.

### When the service isn't running

The window says so, and a button starts the service (Windows asks for admin). It connects again by itself. Meanwhile search goes through the open folder and everything under it, with the same matching code (`src-tauri/src/walk.rs`). The window says how many names it has seen, and how many folders Windows didn't open. After 60 seconds a new search goes through the folder again. All of `C:` took 27 seconds.

**Search in this folder** (Ctrl+Shift+F) puts `in:"C:\the folder"` in front of the query, with the real path when the folder is behind a link. When nothing is found, the app asks if the service knows that drive at all. If it doesn't, as with a USB stick, or if the query gets longer than 512 characters, it goes through the folder itself.

---

## 9. Search inside files

### Which files

- Documents, Desktop and Downloads, plus any folder added in settings. Get the first three from `SHGetKnownFolderPath`, never from a fixed path.
- Skip the contents of `node_modules`, `.git`, `target`, `dist`, `build`, `.venv`, `__pycache__`, and hidden and system folders. Their names are still found by name search.
- **Never open a file that is only stored online.** Check for `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` and `FILE_ATTRIBUTE_RECALL_ON_OPEN` first. Reading such a file downloads it, and an indexer that ignores this downloads a whole OneDrive.

| Type | How | Limit |
|---|---|---|
| Plain text and code | UTF-8, then UTF-16 with a byte order mark, then Windows-1252. Skip it if the first 8 KB hold a zero byte and there is no such mark | 10 MB |
| `.pdf` | `pdf-extract` | 100 MB |
| `.docx`, `.pptx` | `zip` and `quick-xml`. Join the text pieces (`<w:t>`, `<a:t>`) inside one paragraph with nothing between them, because Word cuts words into pieces | 100 MB |
| `.xlsx` | `calamine`, one line per row | 100 MB |

`pdf-extract` was picked by testing. On nine real PDFs it found at least 99.6% of the words that Chrome's PDF engine found, and it read Danish letters correctly in files made by Chrome, LibreOffice and LaTeX. `pdf_oxide` needs twice as many packages and read `ø` as `ł` in the LaTeX file.

### The worker

- The app starts itself again with `--text-worker`, at low priority, inside a job object that limits memory to 1 GB and ends the worker with the app.
- One file at a time over stdin and stdout. After 20 seconds the worker is killed, the file is marked failed, and a new worker goes on with the next file.
- This has to be its own process. PDF readers can crash or hang on odd files, and `catch_unwind` does nothing in release builds because Tauri's template sets `panic = "abort"`.
- Newest files first. Pause on battery saver and while files are being copied.

### Storage

SQLite in `%LOCALAPPDATA%\Klarsyn\text.db`, in WAL mode.

```sql
create table doc (
  id        integer primary key,
  path      text not null unique,
  path_key  text not null,             -- folded, for searching in one folder
  size      integer not null,
  mtime     integer not null,
  kind      text not null,             -- text, pdf, docx, xlsx, pptx
  status    text not null,             -- ok, partial, no_text, busy, protected, failed, online_only, too_big
  note      text,
  extractor integer not null,          -- raise it when the reading code changes, then those files are read again
  original  blob                       -- zstd, used for the line shown under a result
);

create virtual table doc_text using fts5(body, tokenize = 'trigram', detail = none);
-- rowid is doc.id, body is fold_text(original)
```

**Keep the trigram index.** Danish glues words together, and a word index can't look inside them. Measured on 7,670 files with 120 MB of text, with Danish words planted in them:

| Index | Files found for `budget` | `vurdering` | `brødsopskrift` | Size compared with the text |
|---|---|---|---|---|
| Whole words and word starts | 18 of 53 | 0 of 40 | 0 of 54 | 1.6 times |
| Trigram, `detail = full` | 53 of 53 | 40 of 40 | 54 of 54 | 2.9 times |
| **Trigram, `detail = none`** | **53 of 53** | **40 of 40** | **54 of 54** | **1.2 times** |

The slowest query with `detail = none` took 37 ms. The packed originals add about 0.3 times the size of the text.

```rust
/// Text inside files: splits joined letters such as "ﬁ", turns line breaks into spaces, and adds
/// words that a line break cut in two ("årsreg-" + "nskabet") as whole words at the end.
pub fn fold_text(s: &str) -> String {
    let clean: String = s.nfkc().filter(|c| *c != '\u{ad}').flat_map(char::to_lowercase).nfc().collect();
    let mut out = String::with_capacity(clean.len());
    for word in clean.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    let lines: Vec<&str> = clean.lines().map(str::trim).collect();
    for pair in lines.windows(2) {
        let (Some(head), Some(tail)) = (pair[0].split_whitespace().last(), pair[1].split_whitespace().next()) else { continue };
        let Some(head) = head.strip_suffix(['-', '\u{2010}']) else { continue };
        if head.ends_with(char::is_alphabetic) && tail.starts_with(char::is_alphabetic) {
            out.push(' ');
            out.push_str(head);
            out.push_str(tail);
        }
    }
    out
}

/// SQLite GLOB pattern for "contains this", with GLOB's own special characters made ordinary.
pub fn glob_contains(term: &str) -> String {
    let mut out = String::from("*");
    for c in fold_text(term).chars() {
        match c {
            '*' | '?' | '[' => { out.push('['); out.push(c); out.push(']'); }
            _ => out.push(c),
        }
    }
    out.push('*');
    out
}
```

```sql
-- one "glob" per part of the query, each value made by glob_contains
select doc.id, doc.path
from doc_text join doc on doc.id = doc_text.rowid
where doc_text.body glob ?1 and doc_text.body glob ?2
order by doc.mtime desc
limit 200;
```

Use the two Rust functions as they are too. They passed 30,000 random searches against a plain check.

Use `GLOB`, not `LIKE`. SQLite's `LIKE` ignores capitals only for A to Z, so it misses `RÅDIGHED` when someone types `rådighed`.

### In the window

- The `Aa` button turns text search on and off. It starts at three letters, because the index is built from groups of three. Name search works from one.
- Results come in two groups, Names and Inside files. Under each file is the first place it was found, about 60 characters on each side, with the found part marked.
- The status shows how many files are ready and how many are waiting. A click lists the ones that couldn't be read and why: password, scanned without text, too big, only online.
- When the app starts, compare path, size and date with the database and queue what changed. While it runs, watch the folders with `notify` and wait two seconds after the last change.

---

## 10. USB and external drives

- The service checks `GetLogicalDrives` every two seconds to see drives come and go.
- `GetDriveTypeW` calls most external hard drives "fixed". Ask for the connection type (`IOCTL_STORAGE_QUERY_PROPERTY`, `BusTypeUsb`) and treat USB as removable.
- **NTFS drives** are read like the internal one, but never keep the drive open. Every three seconds: open, read the change log, close. An open handle makes Windows refuse to eject the drive. If the drive has no change log, don't create one on someone's stick. Treat it like the next kind.
- **exFAT, FAT32 and anything else that isn't NTFS** has no file table to read. Walk all folders when it is plugged in, and again in the background when a search includes a drive last walked more than 60 seconds ago. After a file action on such a drive, the app sends `refresh` with the folder, and the service reads that folder again. It accepts `refresh` only for drives without a change log.
- A folder that is open on a removable drive is re-read every two seconds instead of watched, for the same reason.
- When a drive is pulled out, its results disappear at once and tabs on it say so.

---

## 11. Folders, tabs and panes

### The list lives in Rust

React only ever gets the rows on screen. As JSON, 100,000 rows are 10 MB and 60 rows are 5 KB.

| Command | Gives back |
|---|---|
| `open_folder(folder, arrangement, name)` | list id, how many rows there are, and the row of `name` |
| `open_search(id, query, folder, everywhere, sorting, path)` | the same for the results of a search, with the first 200 rows. Nothing after a newer search |
| `list_rows(list, start, count)` | the rows for that part of the list |
| `check_list(list, ids)` | nothing, or what is different since the last time and where these ids are now |
| `arrange_list(list, arrangement, ids)` | the same, after sorting or after hidden files were shown or hidden |
| `ids_between(list, from, to)` | ids for a Shift+click |
| `row_starting_with(list, letters, start)` | the next row whose name starts with these letters |
| `find_rows(list, names)` | the id and the row of every file with one of these names, to select new files |
| `chosen_rows(rows, most)` | the selected rows, also those that were scrolled away |
| `close_list(list)` | nothing |

- A list only changes while the window asks for it, so there are no events that can come at the wrong time.
- Read folders on a worker thread. The window waits at most 0.1 seconds for all of it. In a folder that takes longer, it shows the first 200 rows until the rest is there. Nearly every folder is complete before that, so the rows don't jump.
- On Windows, `DirEntry::metadata()` already has size and dates from the listing. Never ask for each file again.
- **Order.** Make one sort key per name with `LCMapStringEx` (`LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS`, the user's language) and compare the bytes. This is exactly the order that Explorer has, so `Uge 2` comes before `Uge 10`. Where Æ, Ø and Å go depends on the region in Windows: after Z with a Danish one, and beside A and O with English (Denmark), which is what Bekir's laptop has. Folders first, with a setting to turn that off. Every folder remembers how it is sorted.
- **Selection** is kept in React as "these ids" or, after Ctrl+A, "everything up to this id except these". Ids go up and don't change when the list is sorted, so a file that comes later is never selected without anybody seeing it. A file that was hidden gets a new id when it is shown. Rust turns ids into paths when an action starts.
- **Changes from outside.** Never keep a folder open to watch it, because then nobody can rename the folder above it. Explorer has that problem itself. The window asks four times a second, and Rust looks at the date of the folder, which takes 0.02 ms. With another date the folder is read again. Saving a file doesn't change that date, so the folder is also read every 2 seconds, or less often when reading it takes long. The rows on the screen stay where they are, except at the very top, where a new file should be seen.
- **Hidden files.** At first this is as in Explorer. Files that Windows protects, such as `desktop.ini`, are never shown. The status line says how many are left out.
- **Names.** Show Windows' display name for its own folders (`SHGFI_DISPLAYNAME`), so a Danish Windows says Dokumenter. The address and "Copy path" show the real path.
- **Icons.** Our own folder icon, and Phosphor icons for common file types. Programs, shortcuts and unknown types use the Windows icon, loaded after scrolling stops, kept in memory, and served from `icon://` as BMP. One thread must ask Windows for a first icon before others do, or they are told that there is none.
- **History.** A search is a step too, so going back leads to the results again. Every step remembers the cursor, how far the list was scrolled and how results were sorted. There is no button for going up, because the path in the header does the same.
- **Pinned folders.** The pin in the pane header adds the open folder to the sidebar or takes it out. Desktop, Documents and Downloads are there from the start.
- **Opening.** Files open with `ShellExecuteExW` on a worker thread. A shortcut to a folder opens that folder in Klarsyn. Places Klarsyn can't show, such as Control Panel, Network and the Recycle Bin, open in Explorer.
- **Long and odd names.** Paths over 260 characters and names such as `nul` or ones ending in a dot must be listed, renamed and deleted. `winfs` uses `\\?\` paths for this. Opening goes through Windows' shell, which can't do all of them: with a long path it depends on the program that opens the file, and nothing opens from a folder whose name ends in a dot. The window then says why.

### Tabs and panes

- Tabs belong to the window. Each tab remembers one or two panes, their folders and their order, and is called after its active pane.
- **A new tab** shows the folder that is open, with the cursor in the search field. The tab to the right takes the place of a closed one. Closing the last one closes the window, and it is there the next time.
- **Tabs come back after a restart.** One with a search comes back as its folder, so no file holds what somebody searched for. Only the tab on the screen is opened, the others when somebody goes to them. A folder that is gone by then says so.
- **Two panes** are equally wide. The second one is the same folder at first. With Ctrl+1 it is only hidden, and Ctrl+2 brings it back as it was.
- The active pane has a coloured edge. Everything typed or pressed goes to it, and only that one says how complete the index is.
- Search results open in the active pane as an ordinary list, so they can be sorted, selected and dragged into the other pane. Files that are held over a tab open it after 600 ms.
- Below 900 px width only the active pane shows, with a button to switch. In a pane under 400 px the size of files is left out, and under 330 px the date too. The header of a narrow pane has only the last two folders of the path, and a long path under a result loses its beginning.

### Keys

None of these use Ctrl+Alt, because that is AltGr on a Danish keyboard and Ctrl+Alt+E types €.

| Keys | Does |
|---|---|
| Win+Shift+E | Open Klarsyn from anywhere. If the keys are taken, say so in settings and let the user choose others |
| Ctrl+F, Ctrl+Shift+F | Search everywhere, search this folder |
| Ctrl+T, Ctrl+W, Ctrl+Shift+T | New tab, close tab, bring back the closed tab |
| Ctrl+Tab, Ctrl+Shift+Tab | Next tab, previous tab |
| Ctrl+1, Ctrl+2, F6 | One pane, two panes, switch pane |
| F7, F8 | Copy or move the selection to the other pane |
| Enter, Ctrl+Enter, Shift+Enter | Open, open in a new tab, open in the other pane. For a file in the search results Ctrl+Enter shows it in its folder. Shift+Enter shows a file in its folder in the other pane, and the keys stay where they are |
| Down in the search field | Go to the list. Ctrl+F goes back |
| Alt+Left or Backspace, Alt+Right, Alt+Up | Back, forward, up. The side buttons of a mouse go back and forward too |
| Ctrl+L | Type an address |
| F2, Delete, Shift+Delete, Ctrl+Z | Rename, Recycle Bin, delete permanently, undo |
| Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A | As everywhere else |
| Ctrl+Shift+C, Ctrl+Shift+N, Alt+Enter | Copy path, new folder, properties |
| The menu key, Shift+F10 | The right-click menu |
| Letters | Jump to the first name that starts with them. The same letter again goes on to the next one |

- In a text field, Delete, Shift+Delete and Ctrl+Z, C, X and V only work on the text, so none of them can do anything to a file. Files on the clipboard are the exception: pasting them in the search field puts them in the folder, because that field has the cursor when the window opens.
- A key that is held down does a file action only once.

---

## 12. File actions

### Safety rules

1. **Development builds can't touch real files.** Every file action first calls one check in `winfs`, which refuses anything outside `%TEMP%\klarsyn-sandbox`, also when a link in the sandbox leads out of it. The only build without that limit is the one from `npm run release`, which turns on the cargo feature `real-files`. Klarsyn's own settings and databases (section 15) are not file actions, but development builds keep them in the sandbox too, so they don't change those of the installed app.
2. Delete means the Recycle Bin. If Windows can't put the files there, because they are too big, have a path over 260 characters or are on a USB stick, ask before going on. Also ask when a folder in them can't be read, because then nobody knows how large it is. Klarsyn finds that out before it calls Windows, because Windows doesn't always say it.
3. Shift+Delete asks first, with the number of files, their size and the first names. Cancel is the default button. Here and in rule 2, a yes only counts for what was there when the question was asked. A chosen file that was changed since then stays. So does a new file in a chosen folder, and the folder with it.
4. Never overwrite without asking. Offer Replace, Keep both and Skip, show size and date of both files, and offer the same answer for the rest. Folders with the same name are put together, as in Explorer, and only the files that are in both are asked about. A replaced file goes to the Recycle Bin first.
5. Never follow links when copying or deleting folders. Deleting a junction removes the link and leaves the target alone. The copy of a link is a link to the same place.
6. A move to another drive deletes the original only after the whole copy has succeeded and every file in it was compared with its copy. Each file is compared once more right before it goes, and nobody can begin to write in it meanwhile. When something in a folder can't be copied or deleted, the original stays whole, and the window says that it was only copied. Folders that are put together go file by file, so there only the files that can't go stay behind.
7. Everything except permanent delete can be undone with Ctrl+Z.
8. Deleting search results asks first when some of them are in the system and app folders of section 6, also when they are at the top of the list because their name is exactly what was typed. Ctrl+A reaches the folders of programs all over the drive.
9. Two jobs never work on the same files. What another job is still busy with is left alone, and the window says so. That goes for a folder with one such file in it too. A job that is nearly done is waited for, up to a second.

### Who does what

| Job | Who | Why |
|---|---|---|
| The Recycle Bin and back, moving on the same drive | `IFileOperation` on its own STA thread, the engine that Explorer uses | Files get the permissions of the folder they come to. A plain rename keeps the old ones, and Klarsyn does that with names and paths that this engine can't work with |
| Copying, moving to another drive, deleting for good, renaming, new folders and files | Our own code, with `\\?\` paths | Every name and every length works, links stay links, and nothing can be overwritten: `CopyFileExW` and `MoveFileExW` are told to fail when the name exists |
| What needs admin rights | Our own code is refused first. Then `IFileOperation` tries it without those rights and finds the real reason, such as an open file. What is still refused goes to an `IFileOperation` in another process, which has admin rights from the start (the COM elevation moniker, `admin.rs`) | Windows asks once for a whole action, and after a no not again. Klarsyn itself never gets those rights, and lets go of the other process when the action is done. A protected original on its way to another drive is only copied |

`IFileOperation` has traps that its documentation doesn't mention. All of these were tried on Windows 11, build 26300:

| Case | What it does | So |
|---|---|---|
| Files that are too big for the Recycle Bin, alone or together | `PreDeleteItem` says "to the Recycle Bin", and then the first one is **deleted for good** | Add up the sizes and compare them with `MaxCapacity` under `HKCU\...\Explorer\BitBucket\Volume` first. Always set `FOF_WANTNUKEWARNING` too, so Windows asks if our check ever misses something |
| A path over 260 characters, also of a file deep in a folder | It can't go to the Recycle Bin | Look for it first, and ask |
| The name exists already | It overwrites it, because `FOF_NOCONFIRMATION` says yes to everything | Always set `FOF_RENAMEONCOLLISION` |
| A folder gets a name that is taken, while a file in it is open for a moment | `MoveFileExW` says "access denied" and not "exists". The engine then waits, and makes up another name | Look for the name before the engine is asked. Always use the place that it gives back, or Ctrl+Z takes somebody else's file |
| It asks for admin rights itself, with `FOFX_SHOWELEVATIONPROMPT` | It reports every file as refused, and once more as done after a yes. Of nine files it did two after the yes, reported one of them in the name of the other, left out seven, and said that all went well | Never set that flag. Ask before the work begins, and give everything to an engine that has the rights already |
| Copying a junction | It copies what the junction leads to. For a junction in a folder it makes an empty folder | Copy links with `CreateDirectoryExW` and `COPY_FILE_COPY_SYMLINK` |
| `nul`, and names that end in a dot or a space | It doesn't find them | Our own code. They can't go to the Recycle Bin, so ask |
| `page.htm` has a folder `page_files` beside it | The folder goes along without a word | `FOF_NO_CONNECTED_ELEMENTS` |
| A file comes back from the Recycle Bin | A small `$I` file stays behind in the bin's folder, also after Windows' own Restore | Nothing. Tests remove the ones they have made |

And three in the clipboard and in dragging:

| Case | What happens | So |
|---|---|---|
| Explorer gives files with a path over 259 characters | They have short names, such as `KONOMI~1.TXT`, and a copy would be called that | Ask Windows for the long names of everything that is pasted or dropped |
| A program gives a list of files that is broken | `DragQueryFileW` reads outside of it, and that ends the whole program | Check the list before Windows reads it |
| Files are dropped in Explorer, and it has a question | Our window stands still until somebody has answered | Our data object says with `IDataObjectAsyncCapability` that others may take their time |

### How an action runs

Every action is a job on its own worker thread, so a long copy is never in the way of the next action.

| Command | Gives back |
|---|---|
| `start_action(action)` | the job. It waits at most 0.1 seconds, so a small one is done by then |
| `jobs()` | all jobs and how far they are. The window asks ten times a second while there are any |
| `answer_job(job, answer, for_all)` | nothing |
| `stop_job(job)` | nothing |
| `put_on_clipboard(items, is_cut)`, `copy_paths(items)` | nothing |
| `can_paste()` | whether there are files on the clipboard |
| `start_drag(items)` | nothing, when the files were dropped somewhere or the drag was stopped |
| `aim(folder)` | nothing, when it is known what a drop on this folder does |

1. **Look.** Rust turns rows into paths. It finds names that exist already, and files that can't go to the Recycle Bin.
2. **Ask.** All questions come before the first file is touched.
3. **Work.** A file that can't be copied, moved or deleted is left out. The others go on, and the window says at the end what was left out and why. It shows the first one, and a click shows all of them.
4. **Remember** what was done, for Ctrl+Z.

- **Rows** disappear or appear at once. New ones are dimmed until they are there, and so are files that were cut. If something fails, the rows come back with the reason.
- **Progress.** A small pill at the bottom right shows it when a job takes longer than half a second. A click opens the details, with a button to stop. The pill floats over rows, so it is solid and has no blur.
- **Stopping** lets go of the file that is being copied. What was copied before stays, and Ctrl+Z takes it away.
- **A second copy** in the same folder is called `Budget (2).xlsx`, and so is the new one after "Keep both".
- **Closing the window** while something is being copied hides it. The program ends when the job is done. If there is a question or something has failed, the window comes back.
- **The same key twice** is no mistake, so a second job for the same files and the same place does nothing and says nothing.
- **Undo** goes back through what was done, the last thing first. That goes by when each action began to change something. While a newer action is still going on, Ctrl+Z only says so, or it would take back something else than somebody means. When an old name is taken by then, the file comes back as `Budget (2).xlsx`. What was done is forgotten when Klarsyn closes.

| What was done | What undo does |
|---|---|
| Copied, or made | Puts it in the Recycle Bin |
| Moved or renamed | Moves it back |
| Put in the Recycle Bin | Takes it out |
| Removed a folder that was empty after everything in it was moved | Makes it again, with the same marks, such as hidden |

### Copy and paste, drag and drop

- Copy and cut put `CF_HDROP` and "Preferred DropEffect" on the clipboard, so files can be copied in Klarsyn and pasted in Explorer, and the other way round.
- **Dragging is our own code** in `winfs`, with `SHDoDragDrop` to start and our own `IDropTarget` to receive. `tauri-plugin-drag` allows either a copy or a move, never both, and Tauri's own drop events always answer "copy" and don't say if Ctrl or Shift is held. `dragDropEnabled` must stay on, or the browser takes the drops itself. Our target takes the place of Tauri's.
- Every drag of files, between our own panes too, is a real Windows drag.
- Same drive moves, another drive copies. Ctrl always copies, Shift always moves. A label beside the pointer says which one it will be and where the files go. They only go where it has said they would.
- After a drop, never tell the other program that the files were moved, or it may delete them. We move them ourselves.
- Files can be dropped on a pane, on a folder in the list, on a tab, and on the folders and drives in the sidebar. A tab opens when the files are held over it for 600 ms.
- Development builds only let other programs copy files from outside the sandbox, never move them.

### Right-click menu

It is drawn by React from what is already in memory, and no code from other programs is loaded. That is what makes it fast.

- **On files and folders:** Open, Open with (`SHOpenWithDialog`), Open in new tab, Open in other pane, Show in folder (search results), Cut, Copy, Copy path, Rename, Delete, Properties (`SHObjectProperties`)
- **On empty space:** New folder, New text file, Paste, Sort by, Open in Terminal, Open in VS Code if it is installed, Properties
- Open and Enter open all selected files, at most 15.
- Terminal and VS Code start in the folder. The path is never part of what they are told to run, because Terminal reads a `;` in it as the next command.

### The fast engine (phase 8)

- **First find out what is slow.** Time `IFileOperation` on 20,000 small files with a profiler. Arke reports about a quarter of a second for that many files to the Recycle Bin, against about 40 seconds in Explorer, because Windows skips its check of every file first. Find our own way to do the same with Windows' functions. Never write into `$Recycle.Bin` by hand, because its format isn't documented.
- **Permanent delete:** our own, on several threads, with `FILE_DISPOSITION_FLAG_POSIX_SEMANTICS`.
- **Copying many small files:** `CopyFile2` on several threads for files under 1 MB, one at a time for larger ones, and one thread only on hard disks and USB. Copy to a temporary name and rename when done.
- It ships only if it passes every safety test and is at least twice as fast as the version 1 engine on Bekir's laptop.

---

## 13. The look

Glass like on an iPhone: rounded, floating controls you can see the wallpaper through, and calm, readable lists underneath. Everything is black, white and grey, with red for folders, for what is selected and for the edge of the active pane. `docs/look.png` shows both modes and is the reference for colours, spacing and proportions.

### Three layers

| Layer | What | How |
|---|---|---|
| Window | The wallpaper, blurred | Windows' acrylic effect plus `--body-tint`. CSS can't blur the desktop, only Windows can |
| Panes | File lists | `--sheet`, nearly solid so text is always readable |
| Controls | Tabs, search field, sidebar, pane header, menus | `--glass`, a 1 px `--edge` and a 1 px `--shine` line inside the top |

### Colours

```css
:root {
  color-scheme: light;
  --ink: #1a1517;
  --ink-2: #54494c;
  --accent: #b3141c;
  --on-accent: #ffffff;
  --danger: #a11e17;
  --folder: #c8232b;
  --body-tint: rgb(255 255 255 / 0.32);
  --sheet: rgb(255 255 255 / 0.84);
  --glass: rgb(255 255 255 / 0.64);
  --edge: rgb(80 20 28 / 0.16);
  --shine: rgb(255 255 255 / 0.85);
  --row-hover: rgb(60 30 34 / 0.06);
  --row-on: rgb(179 20 28 / 0.11);
  --mark: #ffe27a;
  --mark-ink: #2b2200;
}

:root[data-theme="dark"] {
  color-scheme: dark;
  --ink: #f6f3f4;
  --ink-2: #b8b0b2;
  --accent: #f63c41;
  --on-accent: #1d0405;
  --danger: #ffa094;
  --folder: #e8343a;
  --body-tint: rgb(0 0 0 / 0.76);
  --sheet: rgb(3 3 4 / 0.87);
  --glass: rgb(17 17 20 / 0.8);
  --edge: rgb(255 180 190 / 0.18);
  --shine: rgb(255 255 255 / 0.12);
  --row-hover: rgb(255 255 255 / 0.07);
  --row-on: rgb(246 60 65 / 0.25);
  --mark: #f2c94c;
  --mark-ink: #2b2200;
}

/* Windows' "Transparency effects" is off. Use the same values when our own glass setting is off */
@media (prefers-reduced-transparency: reduce) {
  :root {
    --body-tint: #f0ecec;
    --sheet: #ffffff;
    --glass: #ffffff;
  }
  :root[data-theme="dark"] {
    --body-tint: #171516;
    --sheet: #060506;
    --glass: #1b191b;
  }
}
```

The see-through values were worked out for the worst wallpaper: pure black in light mode, pure white in dark mode, without the window's own tint. Text needs 4.5 to 1, icons and edges 3 to 1.

| What | Light | Dark |
|---|---|---|
| `--ink` on a pane | 12.4 | 14.1 |
| `--ink-2` on a pane | 5.9 | 7.3 |
| `--danger` on a pane | 5.3 | 7.9 |
| `--ink` on a selected row | 10.4 | 10.7 |
| `--ink` on glass | 7.2 | 9.3 |
| `--accent` on a pane (edges only) | 4.8 | 4.2 |
| `--folder` on a pane (icons only) | 3.9 | 3.7 |

- Text is never `--accent` or `--folder`. Red letters on black are hard to read, and red text would look like an error.
- Text on glass uses `--ink` only. `--ink-2` is too weak there in light mode (3.4).
- On a selected row, `--ink-2` becomes `--ink`.
- `--danger` is red as well, so a dangerous button always says in words what it does.
- File names have the weight 450 and other text 400. In dark mode that is 410 and 370, because light letters on black look heavier.

### Glass that floats over our own content

Rows slide under the pane header, so the header and the menus need a real blur. A plain `backdrop-filter: blur()` leaves a sharp ghost of the text, because the panes are slightly see-through. The filter below makes the blurred copy solid, which removes the ghost. Tested in Chrome 159, the same engine as WebView2.

```html
<svg width="0" height="0" aria-hidden="true" style="position: absolute">
  <filter id="frost" x="0" y="0" width="1" height="1" color-interpolation-filters="sRGB">
    <feGaussianBlur stdDeviation="14" edgeMode="duplicate" />
    <feComponentTransfer><feFuncA type="linear" slope="12" /></feComponentTransfer>
  </filter>
</svg>
```

```css
.glass-over-content {
  background: color-mix(in srgb, var(--glass) 75%, transparent);
  backdrop-filter: url(#frost) saturate(1.6);
}

/* on the box that scrolls, so rows fade before they reach the gap above the header. Behind the names
   of the columns there are none, so those can be read */
.pane-scroll {
  mask-image: linear-gradient(
    to bottom,
    transparent 0 6px,
    rgb(0 0 0 / 0.7) 16px 40px,
    transparent 50px 72px,
    #000 80px
  );
}
```

### Rules that keep glass fast

- A box that scrolls has `will-change: scroll-position`. The lists are see-through, and the browser scrolls such a box the slow way unless it is told. With a mouse wheel every third frame was late.
- `backdrop-filter` only on pane headers, menus and dialogs, never on rows or anything repeated. The tabs, search field and sidebar don't need it, because the window is already blurred behind them.
- No animation on list rows. Menus and dialogs may fade and move for up to 160 ms. Nothing moves with `prefers-reduced-motion`.
- Windows may swap acrylic for a flat colour when the window isn't active or the battery is low. Check that the window looks right on top of a flat colour too.

### Sizes and type

- Inter, bundled with the app, with even-width digits for sizes and dates (`font-variant-numeric: tabular-nums`). Apple's SF font and SF Symbols may only be used on Apple's platforms.
- Text 14 px, secondary 13 px, paths under results 12 px. Rows are 34 px, results with a path 48 px, with a compact setting of 28 px.
- Corners: panes and sidebar 16, tab bar and search 14, pane header 12, rows 9 px. The window itself keeps the corners Windows 11 gives it, because Windows cuts the acrylic there.
- Custom title bar with our own minimise, maximise and close buttons. Dragging to an edge and Win+Z must still work.
- When the theme changes, call Tauri's `setTheme` as well, so Windows makes the acrylic light or dark to match.

---

## 14. Speed targets

Measured on Bekir's laptop, in a release build, plugged in, with Defender on. Use the middle value of five runs and write it in `docs/benchmarks.md` with the date and the Explorer number beside it.

| What | Target |
|---|---|
| Open a window while Klarsyn runs in the tray | 150 ms until it can be used |
| Open the first window after signing in | 1 second |
| Name search, two letters or more | 50 ms from key press to rows on screen, for 95 of 100 key presses |
| Folder with 100,000 files | First rows in 300 ms, all of it in 1 second |
| Scrolling | No dropped frames at 60 Hz |
| Right-click menu | 50 ms |
| 20,000 small files to the Recycle Bin | Rows gone at once, done at least 5 times faster than Explorer |
| Copying 10,000 small files | At least twice as fast as Explorer |
| Memory | App 250 MB while hidden, including WebView2. Service 150 MB for 1.5 million names |

**How windows open fast.** Klarsyn starts hidden when the user signs in (a setting) and always keeps one ready, hidden window. Opening shows that window and prepares the next. Closing hides. Starting `klarsyn.exe` again passes the folder to the running app through `single-instance` and exits.

Development builds have a small meter in the status line that shows the time from key press to painted rows, for searches with two letters or more. `npm run tauri dev -- --release` has the meter too, with the speed of a finished build.

---

## 15. Settings, data and privacy

| What | Where |
|---|---|
| Settings, tabs, pinned folders | `%APPDATA%\Klarsyn\settings.json`, with a version number |
| Text index | `%LOCALAPPDATA%\Klarsyn\text.db` |
| Logs, kept for 7 days | `%LOCALAPPDATA%\Klarsyn\logs` |
| Name index and service log | `C:\ProgramData\Klarsyn` |

- **Settings in version 1:** light, dark or follow Windows, glass on or off, language, row height, folders first, show hidden files, show file extensions (on), folders for text search, start with Windows, keys for opening Klarsyn.
- Logs hold numbers and error codes. File names and search words are written only when the user turns on detailed logging.
- Klarsyn never contacts the internet. The content security policy in section 5 blocks it in the window as well.
- A broken settings file is renamed and replaced with the defaults, and the user is told.

---

## 16. Words in the app

All text lives in `locales/en.ts` and `locales/da.ts`. The Danish file has the type of the English one, so a missing line fails the build. Errors say what happened and what to do next.

| When | English | Danish |
|---|---|---|
| Index ready | {n} names, up to date | {n} navne, opdateret |
| First scan | Reading the drive, {p}% done. Some files may be missing from the results until then. | Læser drevet, {p} % færdig. Der kan mangle filer i resultaterne indtil da. |
| Behind | Catching up on {n} changes | Mangler at indlæse {n} ændringer |
| Service stopped | The search service isn't running, so only this folder is searched. | Søgetjenesten kører ikke, så der søges kun i denne mappe. |
| Button | Start it (asks for admin) | Start den (kræver administrator) |
| It didn't start | The search service couldn't be started. Installing Klarsyn again usually helps. | Søgetjenesten kunne ikke startes. Det hjælper som regel at installere Klarsyn igen. |
| Another version | The search service is from another version of Klarsyn, so it must start again. | Søgetjenesten er fra en anden version af Klarsyn, så den skal startes igen. |
| A drive can't be read | {drive} can't be read, so its files are missing from the results. | {drive} kan ikke læses, så filerne på drevet mangler i resultaterne. |
| Going through a folder | Reading this folder, {n} names so far. Some files may still be missing from the results. | Læser mappen, {n} navne indtil nu. Der kan stadig mangle filer i resultaterne. |
| Folders that can't be opened | {n} folders can't be opened, so their files are missing from the results. | {n} mapper kan ikke åbnes, så filerne i dem mangler i resultaterne. |
| Headings | Names, System and app folders | Navne, System- og programmapper |
| End of a long list | Only the first {n} are shown. Type more to find the rest. | Kun de første {n} vises. Skriv mere for at finde resten. |
| Too many results, below the list | The best {n} of {m} are shown. Type more to sort them. | De bedste {n} af {m} vises. Skriv mere for at sortere dem. |
| The same on a column | There are too many results to sort. Type more. | Der er for mange resultater til at sortere dem. Skriv mere. |
| Opening what is gone | "{name}" isn't there any more. It was moved, renamed or deleted. | "{name}" findes ikke længere. Den er flyttet, omdøbt eller slettet. |
| Long path | The path of "{name}" is too long for the program that opens it. Show it in its folder, and move it to a shorter path. | Stien til "{name}" er for lang til det program, der skal åbne den. Vis den i mappen, og flyt den til en kortere sti. |
| Windows says no | Windows couldn't open "{name}": {reason} | Windows kunne ikke åbne "{name}": {reason} |
| Broken settings | Your settings couldn't be read, so Klarsyn started with the standard ones. The old file is kept as settings.broken.json. | Dine indstillinger kunne ikke læses, så Klarsyn startede med standardindstillingerne. Den gamle fil er gemt som settings.broken.json. |
| No results, only when the index is complete | No file or folder has "{q}" in its name. | Ingen filer eller mapper har "{q}" i navnet. |
| No results in one folder | No file or folder in {folder} has "{q}" in its name. | Ingen filer eller mapper i {folder} har "{q}" i navnet. |
| Empty folder | This folder is empty. | Mappen er tom. |
| Only hidden files | There are only hidden files in this folder. | Der er kun skjulte filer i mappen. |
| Folder that is gone | This folder isn't there any more. It was moved, renamed or deleted. | Mappen findes ikke længere. Den er flyttet, omdøbt eller slettet. |
| Wrong address | There is no file or folder called "{typed}". | Der er ingen fil eller mappe, der hedder "{typed}". |
| No access | Windows won't let you open this folder. | Du har ikke adgang til denne mappe. |
| Drive pulled out | {name} was removed. | {name} er fjernet. |
| Same name exists | "{name}" is already in this folder. | "{name}" findes allerede i mappen. |
| Buttons | Replace, Keep both, Skip | Erstat, Behold begge, Spring over |
| Permanent delete | Delete {n} items permanently? They take up {size} and can't be brought back. | Slet {n} elementer permanent? De fylder {size} og kan ikke gendannes. |
| Why not to the Recycle Bin | There isn't room for that much in the Recycle Bin. | Der er ikke plads til så meget i papirkurven. |
| | The Recycle Bin can't keep such a name, or such a long path. | Papirkurven kan ikke gemme sådan et navn eller så lang en sti. |
| | This drive has no Recycle Bin. | Drevet har ingen papirkurv. |
| | Windows won't show everything in it, so nobody knows if it fits in the Recycle Bin. | Windows viser ikke alt, hvad der er i den, så ingen ved, om den kan være i papirkurven. |
| System folders in the results | {n} items are in system and app folders. Windows or some programs may stop working without them. | {n} elementer ligger i system- og programmapper. Windows eller nogle programmer kan holde op med at virke uden dem. |
| Something was left out | "{name}" wasn't copied. Another program has it open. Close it there and try again. | "{name}" blev ikke kopieret. Et andet program har den åben. Luk den der, og prøv igen. |
| Another job is busy with it | Klarsyn isn't done with it yet. Wait until the last action is done, and try again. | Klarsyn er ikke færdig med den endnu. Vent, til den sidste handling er færdig, og prøv igen. |
| It was changed after the question | It was changed in the meantime, so it was left alone. Look at it and try again. | Den er blevet ændret i mellemtiden, så Klarsyn lod den være. Se på den, og prøv igen. |
| A move ended half way | It was copied, but the original is still there too. | Den er kopieret, men originalen ligger der også stadig. |
| Pasting what is no file | What was copied isn't a file on a drive. If it is in a zip file, unpack that first. | Det kopierede er ikke en fil på et drev. Ligger det i en zip-fil, så pak den ud først. |
| Stopped | Stopped. What was copied is still there, and Ctrl+Z takes it away. | Stoppet. Det, der blev kopieret, ligger der stadig. Ctrl+Z fjerner det igen. |
| While dragging | Move to {folder}, Copy to {folder} | Flyt til {folder}, Kopiér til {folder} |

Bekir reads the Danish lines before release.

---

## 17. Tests and CI

- **`core`:** the table in section 6, plus `proptest`: for random names and random queries, the index must give the same answer as checking every name one by one. Same for text search with `fold_text` and `glob_contains`.
- **`winfs`:** real files in a temporary folder inside the sandbox. Cover paths of 300 characters, names such as `nul`, read-only files, files another program holds open, junctions that point upwards, a full disk, and cancelling halfway. A full disk and a move to another drive need a virtual drive and admin rights, so only GitHub's machine tests those. Tests that use the Recycle Bin take their own files out again, and tests of the clipboard have one of their own, so nobody loses what they have copied. In the app, random actions on real files are all undone again, and nothing may be lost on the way.
- **`service`:** the trust test from section 7 on a small virtual NTFS drive made with `diskpart`. Pipe tests as a normal user: a second pipe with the same name must fail, too long messages must be refused, and names from another profile must not come back.
- **Text files for tests:** a `.docx` with a word cut into pieces, a PDF with words split over lines, a scanned PDF without text, one with a password, a broken one, and a very large text file.
- **React:** Vitest for selection, keys and the search box, including answers that arrive in the wrong order.
- **GitHub Actions** on `windows-latest` for every pull request, with two jobs side by side. One runs `npm ci`, `npm run check` and the jobs of the app between two drives. The other one runs the trust test and the tests of files on another drive and on a full one (`cargo test -p klarsyn-service -p klarsyn-winfs -- --ignored`). That machine runs as administrator, so virtual drives work there. On a normal computer those tests are skipped. The question for admin rights needs somebody who answers it, so that test is run by hand: `cargo test -p klarsyn-winfs -- --ignored --nocapture admin_rights`. A second workflow builds the installer and tries it, but only when the service or the installer can have changed, because it takes long.

---

## 18. Build phases

One phase at a time, each on its own branch with a pull request. Search comes first because it is the biggest problem and the biggest risk. A phase is finished when every "Done when" line is true and `docs/progress.md` says so with the measured numbers.

### Phase 0: Project and two risk checks
**Read:** 3, 4, 5, 13, 17
**Build:** the project, workspace, scripts, CI and an empty glass window. Then two checks: (a) the window with acrylic, own title bar, light and dark, and (b) `klarsyn-service console` that scans `C:` and prints the number of names, the time and the memory used.
**Done when:**
- CI is green on GitHub.
- The window looks right in light and dark, with Windows' transparency effects on and off, and dragging and resizing feel smooth.
- The scan of Bekir's `C:` finishes and its numbers are in `docs/progress.md`.
- If either check fails, stop and talk to Bekir before phase 1.

### Phase 1: A name index you can trust
**Read:** 6, 7, 17
**Build:** folding, matching, ranking and filters in `core`. Scan, change log, saving and `audit` in `service`. In console mode, typed queries give results.
**Done when:**
- Every row in the section 6 table passes, and so do the random tests.
- `audit C:` finds nothing missing and nothing extra on Bekir's laptop, both right after a scan and after a restart.
- The virtual drive test is green in CI.
- Queries of two letters or more take under 30 ms on the real index.

### Phase 2: The search window
**Read:** 8, 11 (the list), 13, 16
**Build:** the pipe with all security rules, the search field, the results, opening a file, "Show in folder" (in Explorer for now), the status line, English and Danish. Then a first installer with the service steps from section 8.
**Done when:**
- The typing target in section 14 is met.
- Stopping the service gives the right message and the app keeps working.
- The pipe tests in section 17 pass.
- `npm run release` makes an installer, and after installing it search works without an admin terminal.

**From here Bekir can use Klarsyn every day for finding files.**

### Phase 3: Browsing
**Read:** 11
**Build:** sidebar with pinned folders and drives, folder lists, back, forward and up, the address field, sorting, icons, live updates, keys.
**Done when:**
- The folder and scrolling targets are met.
- The order matches Explorer's in a test folder with numbers, æ, ø, å and mixed capitals.
- A file made in Explorer shows up within half a second without moving the list.

### Phase 4: Tabs and two panes
**Read:** 11 (tabs, panes, keys), 13
**Done when:**
- Tabs and panes come back after a restart.
- Every key in the table that doesn't need file actions works on a Danish keyboard. Win+Shift+E comes in phase 8.
- Search results can be selected, sorted and looked at beside the other pane.

### Phase 5: File actions and right-click
**Read:** 12
**Done when:**
- A test proves that the sandbox check stops writes outside the sandbox.
- Copy, move, rename, delete, new folder and undo pass every `winfs` test in section 17.
- Copy and paste, and drag and drop, work both ways with Explorer. Files can be dragged into the other pane, and over a tab to open it.
- The keys for file actions work on a Danish keyboard.
- Deleting a folder that holds a junction leaves the junction's target untouched.
- The right-click menu opens within its target.

**From here Klarsyn can replace Explorer for daily work.** Try it on copies of real files for a week before trusting it with the originals.

### Phase 6: Search inside files
**Read:** 9
**Done when:**
- Every test file in section 17 ends with the right status.
- The random test for text search passes.
- Killing the worker in the middle of a file doesn't stop the rest.
- The app stays smooth while Documents, Desktop and Downloads are read for the first time.

### Phase 7: USB and external drives
**Read:** 10
**Done when:**
- Names on an NTFS drive and on an exFAT stick are found within a minute of plugging in.
- Windows can eject the drive while Klarsyn is running with a tab open on it.
- Pulling the drive out gives the message and no errors.

### Phase 8: Speed
**Read:** 12 (the fast engine), 14
**Build:** the hidden ready window, tray icon, Win+Shift+E, start with Windows, the fast engine, and a benchmark command that runs our engine and Explorer's on the same files.
**Done when:**
- Every target in section 14 is met, or `docs/benchmarks.md` explains why not.
- The fast engine passes the same safety tests as the normal one.

### Phase 9: Installer and portfolio
**Read:** 8 (installer), 15, 20
**Build:** the finished installer, "Open folders and Win+E in Klarsyn" as a setting, the README, a GitHub release.
**Done when:**
- Installing, updating over an older version and uninstalling work in a clean virtual machine. Uninstalling leaves no service, no registry keys and no files except the user's own.
- Turning the Win+E setting on and off again leaves the registry exactly as it was.
- The README opens with a short recording, then the problem, how it works, the benchmark table and how to build it.

**The Win+E setting.** All of it is under `HKEY_CURRENT_USER\Software\Classes`. Folders: `Folder\shell\open\command` and `Folder\shell\explore\command`. Win+E: `CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command`. All three need an empty `DelegateExecute` value next to the command, or Windows ignores it. Save what was there before, put it back when the setting is turned off or Klarsyn is uninstalled, and add `klarsyn.exe --restore-explorer` as an emergency exit. Hand anything that isn't an ordinary folder on to `explorer.exe`.

---

## 19. After version 1

In this order, unless Bekir says otherwise:

1. Preview pane and thumbnails
2. "Show Windows menu" in the right-click menu, with other programs' entries. Load them in a separate process with a time limit, so a slow or broken one can't hold Klarsyn up
3. Folder sizes, which the name index can add up without reading the drive again
4. Eject button, zip and unzip
5. Network drives, and online status for OneDrive files
6. Signed installer, automatic updates, winget

---

## 20. Traps

- **Not yet run on Windows.** The matching code, the text index, the colours, the blur and the configuration in this file were tested while writing it. The acrylic window, the service, the pipe and the file engine were not, because that needs a Windows PC. Phases 0 to 2 are there to prove them early. If the acrylic doesn't show, first try without `noRedirectionBitmap`.
- **Release profile.** Tauri's template puts `[profile.release]` in `src-tauri/Cargo.toml`. In a workspace Cargo ignores it there, so move it to the top `Cargo.toml`.
- **Panics close the app** in release builds. Return errors instead of using `unwrap` or `expect` outside tests.
- **Volume paths.** `ntfs-reader` wants exactly `\\.\C:`. With a slash at the end, or as plain `C:`, it says "Access is denied" even for an administrator. Its paths start with `\\.\C:` too, so change them to `C:\` before showing them.
- **Services are slow by default.** Windows saves power on them. Threads that somebody waits for must say so with `SetThreadInformation` and `ThreadPowerThrottling`.
- **Named pipes.** Windows counts a pipe until both sides have closed it. With a limit in `max_instances`, a program that never closes its side would stop the service from making new ones. Count the connections ourselves.
- **Shell calls need COM.** `IFileOperation`, the "Open with" window and icons need an STA thread with COM started. Never call them on Tauri's main thread.
- **Defender** checks every file that is opened, so it affects builds, copies and the text index. Measure with it on, because that is how people use their PC.
- **An "Application Control policy has blocked this file" error from cargo** means Smart App Control is on. It is a security setting, so ask Bekir. Don't change it.
- **SmartScreen** warns about the installer because it isn't signed. Say so in the README.
- **The NSIS installer** doesn't need VBSCRIPT. The MSI one does, which is why `targets` is only `nsis`.

---

## Sources

- [Arke's README](https://github.com/Koimsurai/Arke) for how a similar app splits its work, and its delete and folder timings
- [Everything's FAQ](https://www.voidtools.com/faq/) on reading NTFS, admin rights and following the change log
- [`ntfs-reader` guides](https://docs.rs/ntfs-reader) for the change log rules in section 7
- [Tauri configuration](https://v2.tauri.app/reference/config/) and [prerequisites](https://v2.tauri.app/start/prerequisites/)
- The numbers in sections 6, 9, 11 and 13 come from tests made while writing this file, on a two-core Linux machine. They show that the design works. Measure again on Windows.
