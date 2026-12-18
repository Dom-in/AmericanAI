# aai-proptests

Property-based tests for the code that handles untrusted input. Test-only:
`publish = false`, the library is empty, and every crate under test is a
dev-dependency, so nothing here can reach a product build.

## Running

```sh
# CI setting: 2,000 cases per property (the TCP property runs a quarter of that)
cargo test -p aai-proptests

# More cases, e.g. a nightly or pre-release soak
PROPTEST_CASES=100000 cargo test -p aai-proptests --release

# The minimised failures (expected to FAIL until the owning crate is fixed)
cargo test -p aai-proptests -- --ignored
```

`PROPTEST_CASES` sets the case count of every property. No
`proptest-regressions/` files are written; a failure that matters is kept as
an explicit test in `tests/findings.rs` instead.

## What is checked

| File | Code under test | Properties |
|------|-----------------|------------|
| `tests/fence.rs` | `aai-tools::fence` (`defuse_tags`, `fence_untrusted`) | Fenced output has exactly one working opening and closing tag; the body cannot form or reach one (mixed case, separators, entity and escape openers, fullwidth/small `<`, zero-width characters, nested fakes); defusing is idempotent (also for arbitrary name lists); text that does not spell the name is unchanged; only openers ever change; arbitrary Unicode never panics or grows the text. |
| `tests/mcp_result.rs` | `aai-mcp::result` (`to_model_text`, private `defuse_result_tags`) | A single text, resource, resource-link or unknown item, plus structured content, cannot add a working tag; nor can truncation; arbitrary fields never panic. The full multi-item property is included. |
| `tests/planner.rs` | `aai-planner::context` (`sanitize`, `untrusted`) | Sanitised text holds no working `UNTRUSTED_DATA` marker and no `<<<`; a data block has exactly one opening and one closing marker; sanitising is idempotent; text without `<` forms changes only by dropping invisible characters, one character at a time. |
| `tests/sse.rs` | `aai-gateway` SSE parser; `aai-mcp::transport::sse` | Gateway: never panics on arbitrary bytes and chunking; splitting at any byte gives the same events. MCP: any split, arbitrary bytes included, gives the same events and the same error; event data stays within the cap, invalid UTF-8 included. |
| `tests/bridge.rs` | `aai-bridge` Noise frame decoder (`NoiseSource::recv`), `protocol::Message::decode` | Over a real loopback TCP listener, sealed records, bad flags, short records, garbage ciphertext, over-cap frames and early EOF decode to the specified result, identically for two different wire splits. `Message::decode` never panics on arbitrary bytes or JSON with every tag, round-trips what it accepts, refuses frames over `MAX_FRAME_BYTES` and deeply nested JSON. |
| `tests/webhook.rs` | `aai-git::watch::webhook`, `aai-git::untrusted` | The right signature verifies (any case, surrounding whitespace); random, one-bit-flipped, other-secret, other-body, truncated, extended and prefix-less signatures are rejected; an empty secret never verifies; arbitrary headers are accepted only when they carry the true MAC; the comparison is delegated to `Mac::verify_slice` (constant-time, checked in the source); `render_delimited` cannot be closed by its content and its label cannot inject. |
| `tests/findings.rs` | | Minimised failing inputs. Fixed ones run as regression tests; open ones are `#[ignore = "BUG: ..."]`. |

The oracles follow each function's own documentation without its length
limits (gap and name length), so generators stay within those limits. Each
oracle is in `tests/common/mod.rs` or at the top of its test file.

## Two things done unusually

- **`aai-gateway`'s SSE parser is private** (`mod sse`). `build.rs` copies
  the `SseEvent` struct and the `SseParser` struct and impl, verbatim, out of
  `crates/aai-gateway/src/sse.rs` into `OUT_DIR`, and `tests/sse.rs` and
  `tests/findings.rs` `include!` that copy. The build fails with a clear
  message if the file's layout changes. If the gateway ever exports the
  parser, use the export instead.
- **The Bridge property speaks Noise itself**, with `snow` (the version
  `aai-bridge` uses), so it can send records the real sink never would. It
  repeats two private constants of `aai-bridge/src/transport/noise.rs`
  (pattern and prologue); if they change, the handshake fails loudly.

## Dependency

`proptest` (dev-dependency of this crate only, `default-features = false`,
feature `std`) is new to the workspace. It was not in `Cargo.lock`. It is the
standard Rust property-testing crate: shrinking to minimal failing inputs,
composable strategies and regex-based string generation, which these tests
rely on. Fuzzing (`cargo fuzz`) would need a nightly toolchain and a separate
harness per target; proptest runs inside `cargo test` on stable. All other
dependencies of this crate were already in the lockfile.
