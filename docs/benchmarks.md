# Benchmarks

Measured on Bekir's laptop: Intel i7-12700H, 16 GB memory, Windows 11 Home 26H2, one NTFS drive, Defender on. Release build, the middle value of five runs.

## Searching names

27 December 2026, 2.2 million names. This is the time inside the search service. The time until the rows are on the screen comes in phase 2.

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
