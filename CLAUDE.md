# Klarsyn

A file explorer for Windows 11 in Rust, Tauri 2 and React. It finds every file by name, searches inside files, has tabs and two panes, and looks like glass. Bekir uses it every day and shows it in his portfolio.

The full specification is `INSTRUCTIONS.md`. It is long, so it isn't imported here. Read the parts you need.

## Start of every session

1. Read `docs/progress.md` to see the current phase. If it doesn't exist, create it and start at phase 0.
2. In `INSTRUCTIONS.md`, read section 1, the current phase in section 18, and the sections that phase lists.
3. Write a short plan and show it to Bekir. Wait for his OK before writing code.
4. One phase is one branch and one pull request. Don't start on the next phase in the same session.

## Ask, don't guess

- If `INSTRUCTIONS.md` doesn't cover something that Bekir would notice, ask him. Give two or three options and say which one you'd pick.
- If two parts of the spec disagree, or Windows behaves differently from what it says, show what you found and suggest a change to `INSTRUCTIONS.md` in the same pull request.
- Look up a library's current documentation before using it. Don't rely on memory for `windows`, `tauri` or `ntfs-reader`.

## Rules that never bend

**Files**
- Outside this repo, never run anything that writes, moves or deletes files, except in `%TEMP%\klarsyn-sandbox`. This is Bekir's own laptop with his real files.
- Every function that changes files goes through the sandbox check in `winfs` first. Never remove it, skip it or turn on `real-files` to make a test pass.
- Delete means the Recycle Bin. Never follow links when copying or deleting folders.

**Search**
- Never show results as complete when the index isn't. The window always says which state it is in.
- A change to matching, the change log or the index must keep the section 6 table, the random tests and the trust test green.

**Admin rights**
- Never run as administrator. When something needs it, give Bekir the command and wait. `npm run service:dev` asks for admin by itself.
- The service only reads and answers. Never add a message that writes, deletes, opens or starts anything.
- Never turn off a Windows security feature. Ask Bekir.

**Speed**
- No disk work on the main thread. Every Tauri command that touches the disk is `async` and works on a worker thread.
- Lists stay in Rust. React gets only the rows on screen.
- `backdrop-filter` only on pane headers, menus and dialogs.

**Other people's code**
- Never copy code from Arke. Its licence is AGPL-3.0 and ours is MIT.

## Commands

| Command | Does |
|---|---|
| `npm run tauri dev` | Starts the app in development |
| `npm run service:dev` | Builds the search service and starts it in an admin window |
| `npm run check` | Formatting, clippy, Biome, types and all tests. Run it before every commit |
| `cargo test -p klarsyn-core` | The quick tests for matching and ranking |
| `npm run release` | Builds the installer. This build works on real files, so only at the end of a phase and when Bekir asks |

## Code

- Rust: clippy without warnings. Return errors with `thiserror`. No `unwrap` or `expect` outside tests, because a panic closes the app in release builds.
- `crates/core` has no Windows calls, no Tauri and no `unsafe`. Unsafe code lives in `winfs` and `service`, and each block has a `// SAFETY:` line.
- TypeScript: strict, no `any`. React calls Rust only through `src/lib/api.ts`. Types come from `ts-rs`, so don't write them by hand.
- No fixed text in components. English goes in `locales/en.ts` and Danish in `locales/da.ts`.
- Colours only from the variables in section 13.
- Keep functions short and names plain. Comments say why, not what.
- A new library needs a reason in the pull request.

## Working with Bekir

- He knows JavaScript, React, Python and C#. Rust isn't on that list, so explain ideas such as ownership and lifetimes in a line or two when they first matter, compared with C# or TypeScript.
- Be short and direct. If something he asks for is a bad idea, say so and say why.
- Answer in the language he writes in. Code, comments and commits are in English.

## End of a phase

1. Go through every "Done when" line and say how you checked it. If one isn't true, the phase isn't done.
2. Give Bekir a short list of things to try by hand, with what he should see.
3. Write the measured numbers in `docs/progress.md`, and in `docs/benchmarks.md` when they are about speed.
4. Give him three things from the phase worth explaining in a job interview, in plain words.
