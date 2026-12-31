# Plan: Rust rewrite + JSON protocol

Branch: `feature/rust-json` (from `develop`). Merges back into `develop` once it
runs on the real machine, same flow as `feature/ppdev`.

Status: steps 1-9 done and tested (see "Testing done" at the end). Left:
step 10, the test on the real machine.

Note: the old remote branch `version-rust` (2023, UDP server + CLI, unrelated
history) is not reused. It predates timings-by-index, enabled pins, ppdev, etc.

## Goals

1. Replace the C server (`server/`, CMake, wsServer submodule) with a Rust
   server that does exactly what pportd does today.
2. Replace the homemade binary WebSocket API with JSON messages.
3. Store the config as JSON, but still read the legacy binary config files
   (format v1 and v2), so an existing install upgrades without losing labels or
   timings.
4. Port the web UI to the JSON protocol.

Non-goals (for now): new features beyond the small fixes listed below, Windows
support for the real hardware (the code will still build and run on Windows
with a fake port, for development and tests).

## What the C version does today (behaviour to keep)

- 8 data pins, numbered 2-9 (DB-25 pins D0-D7). Each pin has: state (on/off),
  label (max 64), list of timings. The port also has an `enabled_pins`
  bitmask (bit i = pin i+2) that hides pins in the UI.
- Timing = date range (first day/month -> last day/month), hour, minute,
  target state. Timings are kept sorted by time of day.
- Every minute, at second 0, any timing matching the current time and whose
  date range contains today sets the pin, saves the config, broadcasts the new
  state to every client.
- Hardware: `/dev/parport0` via ppdev (`PPCLAIM` on open, `PPWDATA` to write
  the 8-bit value, `PPRELEASE` on exit). Debug builds don't touch hardware.
- WebSocket on `0.0.0.0:5663`. Every command that changes something is
  answered by broadcasting the full port state to all clients and saving the
  config. `NextTrigger` answers only the asking client, with a small JSON text.
  Errors are plain text frames.
- Config: compile-time path (`CFG_FILE`, default `pport.cfg`), written in the
  same binary format as the broadcast message.

## Problems in the C version the rewrite fixes for free (or nearly)

1. No locking: the timings thread and the wsServer client threads (one thread
   per client) all modify the port at the same time. Rust: one
   `Mutex<Port>`, enforced by the compiler.
2. The timer checks "is the second exactly 0?" after `sleep(1)`; if a sleep
   drifts from :59.9 to :01.0 that minute is skipped. Rust: sleep until the
   next minute boundary and remember the last minute processed.
3. Labels are sent byte-per-char (`charCodeAt`), so accented labels
   ("Éteint", "Lampe salon é") break or get mangled. JSON is UTF-8. Truncation
   to 64 will cut on a character boundary, not mid-byte.
4. `Set` stores the raw payload byte as the state; a value of 2 would light the
   wrong bit in `apply_value`. Rust: state is a `bool`.
5. `DeleteTiming` copies raw bytes into the little-endian struct, while
   `Timings` reads big-endian: the two disagree (UI never uses it, so nobody
   noticed). JSON removes the problem.
6. The settings page "Save" sends DeleteAllTimings + one Timings per row, so
   N+1 broadcasts and N+1 config writes, and a half-saved state if the
   connection drops in the middle. JSON: one `setTimings` message with the full
   list.
7. Config writes are not atomic (a crash mid-write corrupts the file) and the
   loader has no bounds checks (a truncated file reads past the buffer). Rust:
   write temp file + rename, and a checked parser that refuses a broken file
   instead of crashing.
8. `enabled_pins` cannot be changed through the API, only by editing the binary
   file by hand. Add a `setEnabled` command.
9. `API.md` is out of date (NextTrigger shifted the action numbers, the
   version/enabled header is not documented). It will be rewritten for JSON.

## Rust layout

One Cargo package at `pportd/` (lib + bin). The C code (`server/`), CMake
files and the vendored wsServer are removed.

    pportd/
      Cargo.toml
      src/
        main.rs        CLI args, logging, start everything, signal handling
        lib.rs
        model.rs       Port, Pin, Timing, DayOfYear; sorting, matching, next trigger
        protocol.rs    JSON request/response types (serde) + validation
        legacy.rs      legacy binary config reader (v1, v2)
        config.rs      load (sniff JSON vs legacy), atomic save
        hardware.rs    trait Output { fn write(&mut self, value: u8) }
                       Ppdev (Linux only) and Fake (logs / records writes)
        app.rs         shared state: one lock around port + hardware + config,
                       broadcast of state updates
        scheduler.rs   minute-aligned timing loop
        server.rs      WebSocket handling, serving the web UI
      tests/
        fixtures/      real-v2.cfg (copy of the real config; v1 = it minus
                       the 2-byte header)
        ws.rs          start the server on a random port with fake hardware,
                       talk to it like the web UI does
      tools/
        fake-parport.c CUSE /dev/parport0 answering the ppdev ioctls, to test
                       the real hardware path in WSL / a VM
      pportd.service   systemd unit
      .cargo/config.toml  musl target links with rust-lld (builds from Windows)

Crates (all mainstream, nothing exotic):

- `tokio` - async runtime
- `axum` (with `ws`) + `tower-http` - WebSocket server, and serving the built
  web UI (`web-ui/dist`) from the same program
- `serde`, `serde_json` - JSON
- `chrono` - local time incl. daylight saving (what `localtime()` does today)
- `clap` - command line flags
- `tracing`, `tracing-subscriber` - logs (replaces log.c)
- `libc` - the three ppdev ioctls (`PPCLAIM`, `PPRELEASE`, `PPWDATA`)
- dev only: `tokio-tungstenite` (test client), `tempfile`

Runtime options (replace compile-time CMake flags):

    pportd --config /var/lib/pport/pport.json
           --legacy-config /etc/pport.cfg        (imported once if --config is missing)
           --device /dev/parport0
           --listen 0.0.0.0:5663
           --web-root web-ui/dist                (optional: also serve the web UI)
           --fake-port                           (no hardware, for dev/tests)

Build for the server from this PC: `cargo build --release --target
x86_64-unknown-linux-musl` gives one static binary with no dependencies
(that target is already installed here).

## JSON protocol (draft)

Everything is a WebSocket text frame containing one JSON object.
Pins are always the physical numbers 2-9, like today.

A timing:

    { "from": { "day": 15, "month": 1 },
      "to":   { "day": 31, "month": 12 },
      "hour": 7, "minute": 30,
      "state": true }

Client -> server. Every request may carry an optional `"id"` (any string or
number) that is copied into the reply, so a client can match answers.

    { "action": "show" }
    { "action": "set",          "pin": 2, "state": true }
    { "action": "toggle",       "pin": 2 }
    { "action": "label",        "pin": 2, "label": "Lampe salon" }
    { "action": "setEnabled",   "pin": 2, "enabled": false }
    { "action": "addTiming",    "pin": 2, "timing": { ... } }
    { "action": "deleteTiming", "pin": 2, "timing": { ... } }
    { "action": "setTimings",   "pin": 2, "timings": [ { ... }, ... ] }
    { "action": "clearTimings", "pin": 2 }
    { "action": "nextTrigger",  "pin": 2 }

Server -> client:

    // Full state. Sent to the asker for "show", broadcast to everyone after
    // any change (command or timer). "port" has exactly the same shape as the
    // config file, so a client always sees the whole config.
    { "type": "state",
      "port": { "version": 3,
                "pins": [ { "pin": 2, "enabled": true, "state": false,
                            "label": "Pin 2", "timings": [ ... ] },
                          ... 8 pins ... ] } }

    // Only to the asker
    { "type": "nextTrigger", "pin": 2, "id": 7,
      "next": { "hour": 7, "minute": 30, "state": true } }   // or "next": null

    // Only to the asker
    { "type": "error", "id": 7, "message": "pin must be between 2 and 9" }

Validation: pin 2-9, day valid for its month (Feb 29 allowed), hour 0-23,
minute 0-59, label trimmed to 64 characters. Unknown fields are ignored,
unknown actions return an error.

## Config file

New format = the `port` object above, pretty-printed:

    { "version": 3, "pins": [ { "pin": 2, "enabled": true, ... }, ... ] }

Loading (`config.rs`):

1. File missing -> import `--legacy-config` if that file exists, otherwise
   defaults ("Pin 2".."Pin 9", all off, all enabled, no timings). The JSON file
   is created on first save.
2. First non-blank byte is `{` -> JSON.
3. Otherwise legacy binary:
   - first byte `2` -> v2: `[2][enabled_pins]` then 8 pins
   - first byte `0`/`1` -> v1: 8 pins directly (that byte is pin 2's state),
     all pins enabled
   - pin = `[state][label bytes][0]` then timings of 7 bytes
     `[first_day][first_month][last_day][last_month][hour][minute][state]`,
     ended by `[0][0]`
   - every read is bounds-checked; labels decoded as UTF-8 with Latin-1
     fallback (the old UI wrote Latin-1)
4. A file that fails to parse is never overwritten: log the error, keep the
   bad file as `<name>.broken`, start with defaults.

Migration: the legacy file is only read, never modified, so going back to the
C version stays possible. (If `--config` itself points at a legacy file, it is
copied to `<name>.legacy.bak` before the first JSON save.)

Saving: write `<name>.tmp` then rename over the original. Note: rename needs
write access to the folder. `/etc` is not writable by the `lp`-group user the
README recommends, so either keep an in-place write fallback or move the
config to `/var/lib/pport/` (systemd `StateDirectory=pport` creates it with the
right owner). Plan: move to `/var/lib/pport/` and provide the systemd unit.

## Steps

Each step ends with `cargo test` passing (on Windows, using the fake port).

1. Skeleton: `pportd/` crate, CLI args, logging, `.gitignore` for `target/`.
2. Model + logic: Port/Pin/Timing, sorted insert, delete, date-in-range
   (including ranges that cross New Year),
   "timings due this minute", "next trigger today". Unit tests that copy the C
   behaviour (including edge cases: several timings at the same minute,
   range start = range end, empty list).
3. Config: JSON load/save + legacy v1/v2 reader. Fixtures: a v2 file written
   by the current pportd (ideally a copy of the real one from the machine) and
   a hand-made v1 file. Round-trip test: legacy -> JSON -> same port.
4. Hardware: `Output` trait, `Ppdev` (open, claim, write, release on drop),
   `Fake`. The port value is written after every change and at startup, like
   `apply_value` today.
5. Server: axum WebSocket, `Arc<Mutex<Port>>` + `tokio::sync::broadcast` for
   state updates, JSON protocol, save after each change. Integration tests in
   `tests/ws.rs`.
6. Scheduler: minute-aligned loop, uses the same mutex, broadcasts + saves.
   Tested with an injectable clock (no waiting for real minutes in tests).
7. Web UI serving: `--web-root` serves the built `web-ui/dist` on the same
   port, `/settings?pin=N` maps to `settings.html` like the Vite dev server.
   The UI keeps connecting to `ws://<page host>:5663`, which works both when
   pportd serves it and when another web server does.
8. Web UI: rewrite `Socket.ts` for JSON (types become the protocol types
   directly, the hand-written byte parser goes away), settings "Save" uses
   `setTimings`, timing editor uses from/to objects instead of the packed
   32-bit range. `script.ts`/`settings.ts` otherwise barely change.
9. Packaging + docs: musl release build, `pportd.service` systemd unit, new
   `API.md` (JSON), README install section. Remove `server/`, CMake files,
   `.gitmodules` + wsServer submodule, `.clang-format`.
10. Real machine test: copy binary, start against a copy of the real
    `pport.cfg`, check labels/timings survived, toggle every pin, watch a timer
    fire, then switch over. Merge into `develop`.

## Decisions

1. Only the web UI talks to pportd: the binary protocol is dropped, the server
   speaks JSON only (binary frames get an error reply).
2. The C shared library has no other users: no C API in the Rust version.
3. pportd can serve the web UI itself (`--web-root`), optional.
4. Date ranges crossing New Year (Dec 1 -> Feb 28) will work: if the start is
   after the end, the range wraps around the year. Nothing that works today
   changes, since such ranges never matched before.

## Testing done

- `cargo test`: 34 tests on Linux (WSL Fedora 45), 33 on Windows (the
  ioctl-number test is Linux-only). Model logic, legacy parser against the
  real `pport.cfg` (+ every truncation of it), config load/save/backup,
  JSON protocol, and end-to-end WebSocket tests (two clients, broadcasts,
  errors, timers, web UI serving).
- ppdev ioctl numbers checked against the kernel's `<linux/ppdev.h>`.
- WSL with `tools/fake-parport.c` as `/dev/parport0`: claim/write/release
  sequence, permission error without the `lp` group, EBUSY for a second
  instance, a real timer firing at 17:11:00.045 local time.
- Web UI in a browser against that: real config shown (pins 4-9 hidden),
  switch toggles the port, settings page shows the timings, Save sends one
  `setTimings`, a range across New Year saves and reloads, accented + emoji
  label.
- README install steps run as written in WSL with systemd: DynamicUser +
  `lp` group, `/var/lib/pport` created, `/etc/pport.cfg` imported and left
  unchanged, state survives a restart.
- Static musl binary (3.7 MB) built on Windows, runs on Fedora.

Found and fixed on the way: the legacy reader skipped one byte too many after
the v2 header (caught by the real-file test).
