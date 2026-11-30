# Contributing to gladius

This file owns repo process. The npm package surface is [npm/README.md](npm/README.md); the published tarball shows that file, not the repository README.

## Local setup

Use Windows with PowerShell 7, the pinned Rust 1.88.0 toolchain from `rust-toolchain.toml`, Node >= 22.14.0 and npm >= 11.5.1. Start from a clean checkout.

```sh
cargo build --locked
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked --no-run
node scripts/mcp-conformance.mjs --bin target/debug/gladius.exe
node scripts/docs-check.mjs --strict
```

The merge gate in [`.github/workflows/ci.yml`](.github/workflows/ci.yml) runs formatting, clippy, a debug build, conformance and a browser-free test-target compile. Docs-only changes skip the build; everything else runs the full gate. Browser-dependent suites run in the advisory `env-suites` job and never veto a publish.

## Tests and tool contract

Tool schemas, names and typed errors are a frozen contract. Read [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) and [`docs/GUIDE.md`](docs/GUIDE.md) before changing one; a new failing test comes before the fix. Never strengthen a check by weakening it.

## Releases

The version is derived from conventional commits since the last reachable `vX.Y.Z` tag by `node scripts/derive-release.mjs`; land the version bump in the same range as the change it releases and keep `Cargo.toml`, `Cargo.lock`, `npm/package.json`, `npm/engine-manifest.json` and `CHANGELOG.md` in step. The full handoff, local preparation gate, staging rehearsal and publish dispatch are in [`docs/PUBLISHING.md`](docs/PUBLISHING.md). A `fix:` or `perf:` commit derives a patch, `feat:` a minor, and a breaking change a major; docs and chore commits alone derive no release.
