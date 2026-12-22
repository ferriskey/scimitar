# Prior art

A review of the SCIM crates that existed in December 2026, from their source code. Nothing was built or run, so runtime behaviour is not verified. No code was copied into scimitar.

`scimitar`, `scimitar-types`, `scimitar-filter`, `scimitar-server` and `scimitar-client` were free on crates.io on 2026-12-22. `scim-kit` is taken.

## pukeko37/scim-server

MIT, version 0.5.3, last push in September 2025.

Worth reusing:

- Every provider call receives a request context and the expected version.
- Provider traits use native `impl Future + Send`, without `async-trait`.
- Storage is keyed by tenant, then resource type, then id.
- The raw version and its HTTP form are different types.

To avoid:

- PATCH does not refresh the `ETag`, and the version check and the write are two separate steps. Two concurrent writes can both succeed.
- Patch paths are split on `.`, which breaks URN-qualified paths (`2.0` contains a dot), and value filters in brackets are refused.
- Operations without a path skip the read-only check.
- Listing accepts a `filter` and ignores it.
- `caseExact` is implemented as a refusal of mixed-case values.
- SQLite and the full tokio feature set are mandatory dependencies.
- There is no filter parser and no HTTP layer.

## kanidm

MPL-2.0. The code of the `scim_proto` crate (1.12.4) lives in the kanidm repository. The older `kanidm/scim` repository is archived. The license is file-level copyleft, which is one more reason not to copy from it.

Worth reusing:

- The parser has a depth budget.
- The filter inside a value path is its own type, so a value path cannot nest.
- Filter strings are decoded as JSON strings.

To avoid:

- The precedence of `and` over `or` looks wrong for some inputs, a parenthesized left operand does not parse, and the precedence tests are commented out.
- Operators are only accepted in lowercase, although RFC 7644 makes them case insensitive.
- URN-qualified paths are not supported, and the length of the input is not bounded.

## Other crates

| Crate | License | Worth reusing | To avoid |
| --- | --- | --- | --- |
| `scim2-rfc` (crabisoft) 0.1.0 | Apache-2.0 | `caseExact` read from the schema, PATCH applied to a copy, a cap on the body size, lints against panics | Unbounded recursion, no tenant, no `ETag`, undefined attributes silently dropped |
| `scim_v2` (ShiftControl) 1.0.0 | MIT | Budgets on depth and number of terms, refusal of colliding keys | `not(` without a space refused, three spellings of `op` only, a generated parser of 15,000 lines, no PATCH application, no server |
| `cream` 0.2.3 | MIT or Apache-2.0 | The parsed filter is handed to the backend, response names follow the schema case | Unbounded recursion, `async-trait` and `dyn`, an `add` without a path becomes a `replace` |
| `scim-kit` 1.0.0 | MIT or Apache-2.0 | | Unbounded recursion, `caseExact` ignored, URN paths split on the wrong character |
| `scim-filter` 0.2.3 | MIT | | Exponential backtracking, no precedence, no string escapes |
| `laravel-scim` 0.2.0 | MIT | Filter tree translated to SQL from an allow-list of columns, version checked in the transaction | Filter text rewritten before it is parsed |

`auths-scim`, `talaan-scim`, `rustauth-scim`, `openauth-scim`, `rvoip-scim`, `scim-rs` and `scimera` exist and were not reviewed.

## What scimitar takes from this

- One hand-written recursive descent parser, bounded in length and depth, with precedence tests and fuzz targets.
- Paths parsed by the same code in filters, PATCH and projection, so URNs behave the same everywhere.
- The version check belongs to the write itself, in the provider contract. The default PATCH retries on conflict.
- The schema drives case sensitivity, mutability and visibility.
- A filter reaches the backend as a tree already checked against the schema, or the request fails. It is never ignored.
- No storage dependency.
