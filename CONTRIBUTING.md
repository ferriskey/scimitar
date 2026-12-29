# Contributing

Open an issue before a large change. Small fixes can go straight to a pull request.

## Developer Certificate of Origin

Every commit must be signed off, which certifies that you have the right to submit it under the [Developer Certificate of Origin](https://developercertificate.org):

```sh
git commit -s
```

Commit messages follow `<type>(<scope>): <summary>`, for example `fix(filter): accept uppercase operators`. The types are `feat`, `fix`, `refactor`, `perf`, `docs`, `test`, `ci` and `chore`. The changelogs are generated from them.

## Checks

CI runs these commands:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --workspace --all-features --locked
cargo test --workspace --all-features --locked --doc
cargo deny --all-features check
```

The parsers have fuzz targets, which need a nightly toolchain and `cargo-fuzz`:

```sh
mkdir -p fuzz/corpus/filter
cargo +nightly fuzz run filter fuzz/corpus/filter fuzz/seeds/filter -- -max_total_time=60
```

## Code

- `unsafe` is forbidden. `unwrap`, `expect`, `panic!` and slice indexing are refused outside tests.
- Traits use native `async` and generics, not `async-trait` or `dyn`.
- Code has no comments. Explain a decision in the commit message, and a behaviour in the README of the crate.
- When you accept a request that departs from the RFC, add a test with the request and a row in [docs/compat.md](docs/compat.md).
- Do not copy code from other SCIM implementations. See [docs/prior-art.md](docs/prior-art.md).

## Releases

Run `release-plz release-pr` to open a pull request with the version bump and the changelogs. Its branch starts with `release-plz-`.

Merging that pull request publishes the crates to crates.io, then creates the `v<version>` tag and the GitHub release. Merging any other branch publishes nothing. A version published on crates.io cannot be replaced.
