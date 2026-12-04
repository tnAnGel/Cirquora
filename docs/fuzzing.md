# Fuzzing and hostile-input testing

Cirquora parses untrusted bytes in five places. Each has an invariant-checking *target* in
`tests/fuzzlike/` (a standalone crate, not a workspace member):

| target | what is fed | what is checked |
|---|---|---|
| `socks5`, `socks5_auth` | raw client byte stream sent to a real `ProxyServer` (loopback TCP, `MockEngine`), randomly fragmented, half-closed or stalled | never panics, closes within the handshake/idle timeouts, releases connection permits, replies are well-formed, **the engine is called iff an independent reference model says the request is valid and public**, with exactly the named host:port, early tunnel data echoes byte-exactly, private/loopback/local targets never reach the engine |
| `http_connect`, `http_connect_auth` | same, for the HTTP CONNECT listener | same, plus no request smuggling (Content-Length/Transfer-Encoding/obs-fold/bare-CR-LF/duplicate auth are rejected), 4xx/5xx replies carry no extra data, head limit independent of TCP segmentation |
| `ipc_frame` | bytes through `cirquora_ipc::read_frame` with random chunk capacity and limit | frames, end state and buffered bytes equal a reference splitter; never buffers more than the limit |
| `ipc_request` | bytes as `Request` / `ServerFrame` JSON | never panics (nesting bombs, huge arrays, invalid UTF-8, version/id/type confusion); anything accepted re-encodes to one line and parses back equal |
| `ipc_server` | byte stream sent to a real `IpcServer` over a unix socket | every output line is a valid frame, inline answers (`bad_request`, `unsupported_version`, `frame_too_large`, pong, subscribed) match a model, the handler never runs for malformed/unsupported frames, server stays healthy, connections are released |
| `profile_json`, `profile_toml` | text through `parse_profile` | never panics/overflows/hangs; accepted input is at the current schema and round-trips through render/parse |
| `profile_import` | text through `Storage::import_str` (SQLite) with random mode/dry-run/overwrite flags | failed/dry-run/conflicted imports leave the DB byte-identical; whatever is stored passes `validate_proxy`/`validate_group` and has no port conflicts |
| `validate` | JSON configs / names | `validate_name`/`validate_proxy`/`check_port_conflicts` agree with their stated rules (no control, invisible or bidi-override characters, no privileged ports, no unauthenticated external bind) |
| `resolve_path` | user-supplied export/import paths | an accepted path never leaves the base directory (`..`, absolute, drive, NUL, symlink escape) |

## Running on stable (what you can run today)

```sh
export CARGO_TARGET_DIR=~/.cache/cirquora-target   # shared target dir
cd tests/fuzzlike

cargo test                      # corpus + regressions + short seeded smoke + proptest + hostile tests
FUZZLIKE_SMOKE_SCALE=20 cargo test --test replay        # 20x longer smoke pass
PROPTEST_CASES=20000 cargo test --test props            # more proptest cases

# Long, structure-aware + mutation-driven runs (release build):
cargo build --release --bin fuzzrun
~/.cache/cirquora-target/release/fuzzrun --list
~/.cache/cirquora-target/release/fuzzrun ipc_request --secs 600 --threads 8
~/.cache/cirquora-target/release/fuzzrun all --secs 60                # 60 s per target
~/.cache/cirquora-target/release/fuzzrun socks5 --replay artifacts/socks5/crash-...   # triage one input
```

`fuzzrun` generates grammar-valid inputs, mutates them (bit flips, interesting bytes/integers,
splices, repeated runs up to 70 000 bytes, dictionary tokens, truncation) and mixes in the
committed corpus. It is coverage-blind (no instrumentation on stable), so throughput matters:
pure targets reach 10^5-10^6 inputs/s; proxy targets are bounded by loopback TCP and TIME_WAIT
(about 1-3 k connections/s on macOS, the client resets on close to avoid port exhaustion).
Set `FUZZLIKE_QUIET=1` to silence the default panic hook output (panics are still recorded and
fail the run). A watchdog kills the run if one input takes more than 30 s (hang finding).

A failure writes the input to `tests/fuzzlike/artifacts/<target>/crash-<hash>` (git-ignored).
Reproduce with `--replay`, fix the bug, then **commit a minimized reproducer to
`tests/fuzzlike/regressions/<target>/<descriptive-name>`** and, when the bug depends on timing or
TCP segmentation (which a raw input cannot express), add a deterministic test to
`tests/fuzzlike/tests/hostile.rs` (see `Frag::Fixed` / `Frag::SplitAt` in `proxy_exchange`).

`corpus/<target>/` holds the committed seed corpus (generated deterministically plus hand-written
boundary cases); regenerate with `fuzzrun --make-corpus`. `regressions/<target>/` is replayed by
every `cargo test` and at the start of every `fuzzrun`.

## cargo-fuzz (nightly, for CI)

`tests/fuzzlike/fuzz/` is a standard `cargo-fuzz` layout whose 12 binaries call exactly the same
target functions, so libFuzzer's coverage guidance mutates the same byte streams. The Homebrew
toolchain used for development has no nightly, so **this layout has not been built or run
locally** (`cargo check` of the layout passes on stable; libFuzzer itself was never run). It is for CI:

```sh
cargo install cargo-fuzz
cd tests/fuzzlike
cargo +nightly fuzz run socks5 corpus/socks5 regressions/socks5 -- -max_total_time=300 -max_len=4096
cargo +nightly fuzz run ipc_request corpus/ipc_request -- -max_total_time=300
```

The first directory is the working corpus (cargo-fuzz writes new inputs there; keep it out of git
or use `fuzz/corpus/`), further directories are read-only extras. Use `-max_len=262144` for the
`ipc_*`/`profile_*` targets if you want to reach the size limits. Crashes land in
`fuzz/artifacts/<target>/`; minimize with `cargo +nightly fuzz tmin <target> <file>` and commit
the result to `regressions/<target>/`. The proxy/IPC server targets start servers on first use
(per thread), so run them with `-jobs=1`/default and expect lower exec/s than parser targets.

## Findings so far (all fixed, each with a regression)

* `cirquora-proxy` HTTP CONNECT: a head of exactly 8192 bytes was accepted or rejected (431)
  depending on TCP segmentation, because the buffer-size check counted a partially received
  `\r\n\r\n` terminator. Fix: allow `MAX_HEAD + 3` buffered bytes before the terminator.
  Test: `hostile.rs::http_head_size_boundary_is_independent_of_segmentation`.
* `cirquora-ipc` server: a client that half-closes right after its last request could lose
  queued responses (the writer task's `select!` picked its cancellation branch with frames still
  queued). Fix: re-check the queue after observing cancellation. Test:
  `hostile.rs::ipc_half_closing_client_still_gets_every_inline_response`.
* `cirquora-core` `validate_name`: the 64-character cap was applied to the *trimmed* name, so a
  name padded with thousands of spaces (up to the 10 MiB IPC frame) was accepted and stored.
  Fix: count the raw name. Test: `validate.rs::name_length_cap_counts_padding`, regression
  `regressions/validate/name-padded-with-spaces-evades-cap`.
* `cirquora-core` `validate_name`: names consisting only of zero-width space (invisible) or
  containing bidi override/isolate characters (UI spoofing) were accepted. Fix: reject U+200B,
  U+202A-202E, U+2060-2064, U+2066-2069, U+FEFF (ZWNJ/ZWJ/LRM/RLM stay allowed: legitimate in
  Persian/Indic text and emoji). Test: `validate.rs` unit test and `hostile.rs`.

## Proxy client semantics (faithful-client policy)

The proxy targets drive a real `ProxyServer` the way a real client behaves, not by half-closing at
once (the proxy cancels an upstream dial when the client closes or pipelines data during it, by design):

* Cases are split by the reference model. **Forward cases** (valid request, public target) expect an
  exact reply (handshake reply + byte-exact echo of early data). The client keeps its write side open
  until that many reply bytes arrived, or EOF, or an absolute cap (5 s), then half-closes. For SOCKS5
  the early tunnel data is sent only after the final reply (RFC 1928), never pipelined.
* **Rejection / non-forward cases** (malformed, blocked, incomplete): never forwarded; the server may
  legitimately wait for more input (handshake timeout 250 ms), so the client waits for EOF or a quiet
  window `T_quiet` (150 ms + 25 ms per ms of measured scheduler lag, max 1 s), then half-closes and the
  server must close within the cap. "Server still waiting for input" is therefore not a hang.
* If a forward case ends with only a partial reply and nothing reached the engine, it is retried once
  with a 1 s quiet window and 12 s cap (`slow-retries=` in the `fuzzrun` summary counts these).
* Auth throttling: the shared listeners run with lockout disabled and each case is independent;
  loopback peers are never locked out by design (non-loopback lockout cannot be exercised from
  127.0.0.1, and extra 127.0.0.x aliases are not assumed). `hostile.rs::auth_throttle_never_locks_out_loopback_and_is_isolated`
  covers it on its own server (3-failure lockout config, 8 bad logins, then a good one is forwarded).

## Measured rates, 60 s per target, 4 threads, release `fuzzrun all` (all 12 targets: no panics, no hangs, 0 slow retries)

socks5 13.0k connections (216/s), socks5_auth 10.3k (171/s), http_connect 6.4k (106/s),
http_connect_auth 6.8k (112/s) - about 10x slower than the earlier hasty-half-close harness because a
faithful client waits for the server or the quiet window; ipc_frame 11.7M, ipc_request 18.2M,
ipc_server 895k, profile_json 4.4M, profile_toml 3.5M, profile_import 732k, validate 19.4M,
resolve_path 20.7M. Cargo tests: 5 consecutive green runs, plus 3 more under 3 `yes` busy loops.

## Earlier full budget (old harness, for reference) (stable `fuzzrun`, 4 threads, loaded dev Mac)

socks5 70k, socks5_auth 43k, http_connect 78k, http_connect_auth 127k connections (about 1-2k/s,
TIME_WAIT bound); ipc_frame 9.0M, ipc_request 11.2M, ipc_server 1.26M sessions, profile_json
2.9M, profile_toml 2.6M, profile_import 636k imports (SQLite), validate 29M (after the fix),
resolve_path 10.5M inputs: no remaining failures. One unexplained `socks5_auth` "connection not
closed within 10 s" was seen twice in early runs (input-independent, about 1 in 100k, never
reproduced in later runs or by replay); the runner now prints per-server accept counters on that
failure, so a recurrence will show whether the server ever accepted the connection.
