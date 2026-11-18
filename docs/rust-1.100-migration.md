# Rust 1.100 Migration

Scratchpad moved from Rust 1.95 to 1.100 (released 2026-11-12). This note
records what changed, what was deliberately not adopted, and the operational
details a later toolchain bump needs.

## Toolchain

- `rust-toolchain.toml` is the single pin. CI reads it through
  `actions-rust-lang/setup-rust-toolchain`; the Nix shell and crane build the
  same toolchain from it through `oxalica/rust-overlay`, replacing the
  `nixos-26.05` rustc (1.95). `LLVM_COV`/`LLVM_PROFDATA` come from the
  toolchain's `llvm-tools` so coverage matches rustc's LLVM.
- The toolchain installs the `x86_64-pc-windows-gnu` standard library, and
  `scripts/check-targets.sh` detects targets in the sysroot when rustup is
  absent. A local Windows cross-check also needs MinGW on `PATH`, including an
  unprefixed `windres` for `turso_sdk_kit`'s build script.
- Every manifest declares `rust-version = "1.100"`.

## Adopted

| Feature | Release | Where |
|---|---|---|
| `std::mem::DropGuard` | 1.100 | Session writer health, settings control lane, save artifacts |
| `assert_matches!` | 1.96 | Tests whose matched value implements `Debug` |
| `map_or_default` | 1.98 | Defaults that mean an empty quantity, plus Clippy's `map_unwrap_or` sites |
| `str::trim_prefix` / `trim_suffix` | 1.100 | Optional prefix/suffix removal |
| `Path::is_empty` | 1.98 | Parent-directory checks |
| `isolate_lowest_one` / `isolate_highest_one` | 1.97 | Piece-tree Fenwick metrics, insert batching |
| `as_chunks::<N>()` | API 1.88; new Clippy lint | Fixed-width record decoding |
| `String::from_utf8_lossy_owned` | 1.99 | Command output |
| `Atomic::try_update` | Deprecation rename | Replaces `fetch_update` |
| Dependency cooldown | Cargo 1.100 | `.cargo/config.toml` |
| `raw_borrows_via_references` | 1.99, opt-in | Main crate and the unsafe-bearing crates |

`clippy::assert_is_empty` is allowed with the other pedantic opt-outs: its
suggested `assert_eq!(v, [] as [T; 0])` is less readable than
`assert!(v.is_empty())`.

### Dependency cooldown

`registry.global-min-publish-age = "3 days"` makes `cargo update` and new
resolutions skip versions published within three days. `--locked` builds are
unaffected. For an urgent security fix, override once:

```sh
CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo update -p <crate>
```

Cargo 1.100 accepts only the `global-` key here; `registry.min-publish-age`
is reported as an unused key.

## Not adopted

- **Allocator API (1.100).** Per-subsystem allocation accounting would need a
  counting allocator, and `Allocator` is an `unsafe trait`. `src/lib.rs` and
  `src/main.rs` forbid unsafe code, and the resource probe's `GlobalAlloc` is
  the only sanctioned unsafe allocation hook. Stable 1.100 also offers
  allocator-aware construction only for `Box` and `Vec`; there is no
  `Arc::new_in`, and document storage shares `Arc` buffers. Revisit when
  allocator-generic `Arc`/`String` construction is stable and an isolated
  unsafe crate (like `crates/windows_file_identity`) is acceptable.
- **The never type `!`.** The code has no `Infallible` and every crate already
  used the edition 2024 never-type fallback, so there is nothing to change.
- **`format_into` / `NumBuffer` in the gutter.** egui's `Painter::text` takes
  `impl ToString`, so formatting into a stack buffer still allocates a `String`.
- **`String::from_utf16le` for broker paths.** Windows paths may be ill-formed
  UTF-16; `OsString::from_wide` stays correct.
- **`Atomic<T>` for the observed system theme.** It stores an enum, which
  `Atomic<T>` does not support.

## Follow-ups outside this migration

- The three `.config/rqlens-design-reviews.json` records were already
  `stale-source` before this migration (`file_identity.rs` and
  `windows_file_watch` changed afterwards). They stay pending-human; refresh
  their binding when a reviewer looks at the current sources.
- CI's pinned RustQualityLens revision (`d28f3d9`) builds on 1.100 but predates
  the `design-review` command, so it cannot evaluate those records.
