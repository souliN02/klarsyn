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

Before, the whole search was done again, up to three times, when the date of a found file had changed. Now only the list is sorted again. How much that saves isn't measured yet.

## From a key press to the rows on the screen

28 December 2026, fourteen searches typed letter by letter in the real window, with the meter in the status line. It counts searches with two letters or more. The target is 50 ms for 95 of 100 key presses.

| Typing | Most key presses | 95 of 100 within |
|---|---|---|
| 110 ms between two keys | 10 to 30 ms | 41 ms |
| 60 ms between two keys | 10 to 30 ms | 39 ms |

The app was an optimised build. The page came from the development server, which is slower than the finished one. The names were a copy that a normal user can see, because the service itself needs admin rights.
