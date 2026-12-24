# matcha-daemon-ipc

A Linux session daemon and a CLI, built with Rust's standard library plus the in-repo surface models (surfaces-core, settings-ui). The daemon owns exclusive panel visibility, dock, control-center tiles, notifications, wallpaper picker, counters and clipboard history. Every mutation bumps a revision counter; `subscribe` streams status events on revision change so shell-ui never polls. A future shell will render the UI. The CLI sends a request over a local Unix stream socket and prints the decoded reply.

## Run offline

From the crate root, start the daemon in one terminal.

```sh
~/.cargo/bin/cargo build --offline
target/debug/matcha-daemon --check --socket target/demo/daemon.sock
target/debug/matcha-daemon --socket target/demo/daemon.sock
```

In a second terminal at the same directory, run the client.

```sh
export MATCHA_SOCKET="$PWD/target/demo/daemon.sock"
target/debug/matcha-shell msg ping
target/debug/matcha-shell msg calculator query 2 x 2
target/debug/matcha-shell msg clipboard add hello world
target/debug/matcha-shell msg clipboard list
target/debug/matcha-shell msg translate en-es good morning
target/debug/matcha-shell msg commands list
```

Both programs accept `--help` and `--version`. The daemon's `--check` validates the resolved socket address and prints it with the protocol version without binding. Normal startup prints the listening path. The client syntax is `matcha-shell msg [--socket PATH] VERB [ARGS...]`. It joins words following `calculator query`, `clipboard add`, `notifications post` or the translation direction with spaces. Quote other multiword arguments and shell metacharacters such as `*`. Exit codes are 0 for success, 1 for transport or daemon errors and 2 for CLI usage errors. The daemon validates command arguments.

## Umbriel command swaps

Keep existing key assignments and replace the executed commands. With the binaries on PATH and both processes using the same socket, these are the intended bindings.

| Binding | Command |
| --- | --- |
| Mod+Space | `matcha-shell msg launcher toggle` |
| Super/Mod+V | `matcha-shell msg clipboard toggle` |
| Mod+K | `matcha-shell msg commands list` |
| Mod+E | `matcha-shell msg files open` |

These are registry hints. The daemon installs no bindings. Mod+K currently returns action data for a future picker. Files returns a delegation record. The launcher, action picker, menus and Settings search can all consume the same registry.

## Socket and ownership

Both binaries select the first applicable path in this order.

1. `--socket PATH`
2. Nonempty `MATCHA_SOCKET`
3. `$XDG_RUNTIME_DIR/matcha/daemon.sock` when the runtime directory is absolute
4. `/tmp/matcha-<uid>/daemon.sock` using the first UID in `/proc/self/status`

New parent directories request mode 0700 subject to umask. Existing directory permissions are preserved. The daemon sets socket mode 0600. A non-socket, including a symlink, is refused. A successful probe means a daemon is already running. Only connection refusal permits removing a stale socket and rebinding. Other errors propagate.

Use a private, trusted directory. Authentication relies entirely on filesystem permissions. There is no peer credential check, directory ownership validation or protection against concurrent path replacement. There is no signal cleanup, so stopping the process can leave a stale socket.

## Wire protocol v1

Each frame starts with a four-byte unsigned big-endian byte count followed by up to 65,536 bytes of UTF-8. The count excludes the prefix. Separate fields with literal tabs. Escape each field once before joining. Percent becomes `%25`, tab `%09`, LF `%0A` and CR `%0D`. Split before decoding. Empty fields survive. The following layouts use spaces to represent field separators.

```text
1 ID VERB [ARG ...]
1 ID ok [FIELD ...]
1 ID err CODE MESSAGE
```

IDs are unsigned decimal u64 values. The server echoes the numeric ID, using zero when it cannot recover one. It processes frames in order until EOF, with a five-second read timeout. Unsupported versions receive a v1 E_VERSION reply. Oversized requests, invalid UTF-8, invalid escapes and truncated frames get E_FRAME when possible, then the connection closes. An oversized reply, including a large history listing, yields E_FRAME without pagination. CLI output joins fields with spaces except for help, commands list and clipboard list, which print one field per line. Embedded newlines remain literal.

| Verb and arguments | Successful fields | Command errors |
| --- | --- | --- |
| `ping` | `pong` | — |
| `status` | Named fields: `protocol=1 revision=N panel=NAME panels=N launcher=N clipboard_panel=N control_center=N notifications_panel=N wallpaper_panel=N app_grid=N settings_panel=N overview=N lock_panel=N dock=N clipboard=N notifications=N dnd=N wallpaper=N wallpaper_current=ID accent=#hex workspace=N tile_*=N` | — |
| `subscribe [SINCE]` | `ok` snapshot (status fields), then `1 0 event <status fields>` per revision change, heartbeat every 30s | E_BAD_ARGS |
| `help`, `commands list` | One field per registry row containing verb, usage, description and hint separated by decoded tabs | — |
| `launcher|clipboard|control-center|notifications|wallpaper|app-grid|settings|overview|lock|dock ACTION` (ACTION toggle/show/hide/status) | `shown` or `hidden` (lock status: `locked`/`unlocked`) | E_BAD_ARGS |
| `control-center tile TILE on|off|toggle` | `tile=TILE state=on|off` | E_BAD_ARGS, E_NOT_FOUND |
| `notifications list [LIMIT]`, `dismiss ID`, `dnd on|off|toggle` | `ID APP TITLE` rows / ID / `dnd=on|off` | E_BAD_ARGS, E_NOT_FOUND |
| `wallpaper set ID_OR_PATH`, `list`, `tint` | `wallpaper=... accent=#hex` / catalog rows / `accent=#hex wallpaper=...` | E_BAD_ARGS, E_NOT_FOUND |
| `settings open [PAGE]`, `settings search QUERY` | `delegated=matcha-settings executed=false page=PAGE` (panel shown) | E_BAD_ARGS, E_NOT_FOUND |
| `overview workspace N` (1-9) | `workspace=N delegated=umbriel executed=false` | E_BAD_ARGS |
| `panel-toggle PANEL`, `panel-show PANEL`, `panel-hide PANEL` | Same as panel ACTION | E_BAD_ARGS |
| `dock-toggle`, `dock-show`, `dock-hide` | Same as dock ACTION | — |
| `wallpaper next`, `wallpaper-next` | Incremented counter | E_INTERNAL |
| `notifications post TEXT` | Count; text stored (512 byte cap) | E_BAD_ARGS |
| `notifications clear` | `0` | — |
| `lock` | `delegated=matcha-lock executed=false` | — |
| `files open` | `delegated=matcha-files executed=false` | — |
| `calculator query EXPR` | Numeric result | E_CALC |
| `translate DIRECTION TEXT` | Translated text and `stub=true` | E_BAD_ARGS |
| `clipboard list [OFFSET] [LIMIT]` | Newest first, one field per entry `ID pinned TEXT` / `ID unpinned TEXT`; default OFFSET 0 LIMIT 20, LIMIT max 100 | E_BAD_ARGS, E_FRAME (page too large) |
| `clipboard add TEXT` | New or reused ID | E_BAD_ARGS, E_INTERNAL |
| `clipboard pin ID`, `clipboard unpin ID`, `clipboard remove ID` | Affected ID | E_BAD_ARGS, E_NOT_FOUND |
| `clipboard clear` | Number of remaining entries | — |

ACTION is toggle, show, hide or status. PANEL is any of launcher, clipboard, control-center, notifications, wallpaper, app-grid, settings, overview, lock (excluding dock). Panels are mutually exclusive: showing one hides the rest, structurally (one `panel` slot). Panels start hidden, the dock starts shown, revision starts at 0 and bumps only on mutation. Focus tile and notification DND are one switch. There is no lock unlock verb, ever.

Unknown verbs return E_UNKNOWN_VERB. All known verbs can return E_BAD_ARGS for incorrect arguments. E_FRAME also covers missing verbs and malformed IDs. E_INTERNAL covers unavailable shared state or exhausted counters.

The calculator supports decimal numbers, parentheses, unary minus, `+`, `-`, `*`, `x`, `/`, and the words plus, minus and times. It accepts a leading “what is” and trailing question mark. It uses floating-point arithmetic with bounded parser depth. Parse failures, division by zero and nonfinite results return E_CALC.

Translation is an offline dictionary stub for `en-es` and `es-en`. It recognizes phrases such as “good morning” and “buenos dias”, normalizes whitespace and brackets unknown words. Clipboard IDs increase from 1. Exact duplicates move to the front with the same ID and pin status. Clear preserves pins. Entries are capped at 8192 bytes (larger adds get E_BAD_ARGS) so a paged `clipboard list` can always make progress. At 100 entries the oldest unpinned item is evicted. If all are pinned, a new distinct item returns E_BAD_ARGS.

## Verification

```sh
~/.cargo/bin/cargo test --offline
./smoke.sh
```

Verified on the VM outside any sandbox (2026-12-23): 10 unit tests + 5 integration tests, 15/15 passing, no warnings, and `./smoke.sh` prints PASS. Integration tests use real Unix sockets: round-trip (ping/calculator/clipboard/lock), pipelined frames, malformed/oversized/invalid-UTF8 frames, stale-socket rebind, already-running refusal, non-socket refusal, and 0600 socket / 0700 parent permissions. The smoke script uses a fresh runtime directory under target, checks CLI output end to end, stops the daemon and prints PASS only on success. Note Codex's own sandbox could not bind sockets (EPERM), so its log shows 1/5 integration; the fleet-logs/cargo-test.log and smoke.log here are the authoritative runs.

## Integration files and limits

- `Cargo.toml` depends only on in-repo `surfaces-core` and `matcha-settings-ui` models. Cargo discovers both binaries automatically.
- `src/lib.rs` exposes path selection, bind, serve, client and framing helpers, plus unit tests.
- `src/state.rs` holds the command registry, dispatcher, clipboard and dictionary. `src/calc.rs` parses expressions.
- `src/bin/matcha-daemon.rs` and `src/bin/matcha-shell.rs` are the process entry points.
- `tests/socket.rs` and `smoke.sh` cover real sockets and CLI behavior.

Each connection gets a thread (unbounded; no connection cap, no per-frame deadline beyond a 5s read/write timeout, so a trickling client can hold a thread). A shared `Arc<Mutex<State>>` serializes command handling. There is no D-Bus interface; event push is the `subscribe` verb (snapshot + revision events + 30s heartbeat). Auth is socket permissions only: no SO_PEERCRED peer check, no parent-directory ownership/mode validation for pre-existing dirs (matters for the /tmp fallback), and a brief bind-to-chmod window where umask applies. Stale-socket removal has no lockfile, so two simultaneous starts can race. No signal cleanup, so the socket file can outlive the daemon (next start rebinds it). Clipboard data is process memory only, plaintext, with no Wayland clipboard sync or persistence. Lock and Files are delegated without executing processes: something else must spawn matcha-lock / matcha-files. Calculator is f64 (no hex, no scientific notation, `x` always means multiply). Translate is a tiny offline dictionary stub, unknown words bracketed. Plugins are local-only by design and remain unimplemented: no plugin verb, no loading. Shell visual tokens (opacity/blur/dock magnification) are deliberately not in the daemon.
