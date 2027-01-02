# Performance

## RMLX and WZML-X

| | WZML-X | RMLX |
|---|---|---|
| Idle memory | 134 MB | 28 MB |
| Start time | 1.1 s | 0.13 s |
| Size on disk | 460 MB | 96 MB |

Both ran on the same Linux server in December 2026, with no bot token set. RMLX is the whole pre-release bot, idle,
with web, plugins and MEGA built in. WZML-X is only Python and the libraries it uses, before any of the bot's own code.
External tools such as FFmpeg aren't counted for either. Download and upload speeds haven't been compared.

## Targets

Measured values against the targets in architecture §12. `nightly.yml` measures them and fails when one is over its
target; this page records what it measured, so a change can be compared with earlier runs.

| Measure | Target (§12) | How | Value |
|---|---|---|---|
| Idle RSS of the empty binary (no plugins, no daemons) | < 40 MB | `nightly.yml`, job `idle-rss`: the musl release build with `mongo`, `VmRSS` 10 s after `rmlx health` first passes | 13.4 MB (13,316–13,396 KiB, five runs), 2026-12-07 at e54de15 (Phases 2–5 partly built, no `BOT_TOKEN`), binary 39.8 MB; measured by hand with the job's steps in `rust:1.100.1-slim-trixie`. 2026-12-06: 8.2 MB, binary 26.2 MB. End of Phase 1: 6.2 MB, binary 11.8 MB |

## Allocator (Phase 1H, W1)

musl's allocator against `mimalloc` 0.1.52 (`#[global_allocator]`, default features), 2026-12-07 at e54de15.

- **Builds:** the musl release build in `rust:1.100.1-slim-trixie` with `musl-tools`. Idle RSS used the `mongo`
  build; throughput used `mongo,test-mode`, because `rmlx test-task` needs `test-mode`.
- **Where:** one container capped at `--cpus 4 --memory 6g`, on a 16-thread Windows host. About six other agents
  were building on the same host.
- **Idle RSS:** `nightly.yml`'s `idle-rss` steps.
- **Throughput:** eight `rmlx test-task http://127.0.0.1:8080/file.bin` processes at once, each in its own scratch
  folder, through the http provider. nginx served the same 1 GiB random file over loopback with `sendfile`. Each
  download is split into eight ranged segments, so the eight processes held 64 connections.
  - The test uploader's copy went to `/dev/null`, so only the download is measured.
  - Wall time is the whole run. CPU time is user plus system for all eight processes. Peak RSS is the largest
    process's `VmHWM`, from GNU `time`.
- **Order:** rounds 1–3 ran system first; rounds 4–5 ran `mimalloc` first.

| Round | System: wall | System: CPU | System: peak RSS | `mimalloc`: wall | `mimalloc`: CPU | `mimalloc`: peak RSS |
|---|---|---|---|---|---|---|
| 1 | 128.0 s | 454.0 s | 27.6 MB | 71.9 s | 254.5 s | 115.4 MB |
| 2 | 55.1 s | 193.9 s | 28.5 MB | 42.5 s | 140.7 s | 122.7 MB |
| 3 | 58.2 s | 206.8 s | 28.5 MB | 90.6 s | 322.5 s | 126.0 MB |
| 4 | 79.8 s | 276.9 s | 28.3 MB | 84.1 s | 287.5 s | 128.2 MB |
| 5 | 78.8 s | 273.8 s | 28.7 MB | 61.0 s | 209.4 s | 116.1 MB |
| **Median** | **78.8 s** | **273.8 s** | **28.5 MB** | **71.9 s** | **254.5 s** | **122.7 MB** |

| | System | `mimalloc` |
|---|---|---|
| Idle RSS | 13.3–13.4 MB (five runs) | 29.2–29.6 MB (six runs) |
| Eight downloads of 64 MiB: wall, CPU, peak RSS | 3.5 s, 10.7 s, 20.8 MB | 2.9 s, 8.9 s, 101.4 MB |
| Eight downloads of 256 MiB: wall, CPU, peak RSS | 11.7 s, 42.6 s, 26.5 MB | 14.2 s, 43.5 s, 122.3 MB |
| Binary (`mongo`) | 39.8 MB | 40.2 MB |

**Reading.**

- The same system build used between 194 and 454 CPU-seconds for the same work. On a shared host, other load moves
  the numbers more than the allocator does.
- `mimalloc` was faster in three of five paired rounds, by about 9 % on the medians. It was slower at 256 MiB.
- Its memory costs are clear and repeatable:
  - idle RSS is 2.2× higher;
  - peak RSS per process is about 4.3× higher;
  - its peak is near 100 MB from the smallest file up, so it doesn't grow with file size.
- Picked: **the system allocator** (architecture §12).
- A sixth round was cut short: the host's disk filled, and Docker stopped answering.
