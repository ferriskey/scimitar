# scimitar

A SCIM 2.0 toolkit for Rust, covering [RFC 7643](https://www.rfc-editor.org/rfc/rfc7643) (schema) and [RFC 7644](https://www.rfc-editor.org/rfc/rfc7644) (protocol). It gives a multi-tenant application the provisioning endpoints that Microsoft Entra ID, Okta and other identity providers call, without imposing a database or an authentication scheme. It also has the client that pushes users and groups to such endpoints.

The project is at an early stage. Any 0.0.x release can break the API.

## Crates

| Crate | Content |
| --- | --- |
| [`scimitar-types`](https://github.com/ferriskey/scimitar/tree/main/crates/scimitar-types) | Users, groups, extensions, protocol messages, schema definitions |
| [`scimitar-filter`](https://github.com/ferriskey/scimitar/tree/main/crates/scimitar-filter) | Filter and path parser, evaluator, visitor for SQL translation |
| [`scimitar-server`](https://github.com/ferriskey/scimitar/tree/main/crates/scimitar-server) | `ScimProvider` trait, axum router, in-memory provider |
| [`scimitar-client`](https://github.com/ferriskey/scimitar/tree/main/crates/scimitar-client) | HTTP client with retries and pluggable bearer tokens |
| `scimitar` | The crates above behind features |

`scimitar::types` is always available. The `filter` feature adds `scimitar::filter`. The `server` feature adds `scimitar::server` and implies `filter`. The `client` feature adds `scimitar::client`.

## Usage

```toml
[dependencies]
scimitar = { version = "0.0.1", features = ["server"] }
```

```rust
use scimitar::types::User;

let user: User = serde_json::from_str(
    r#"{"schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"], "userName": "bjensen"}"#,
)?;
assert_eq!(user.user_name, "bjensen");
# Ok::<(), serde_json::Error>(())
```

The example serves the full router with two demo tenants:

```sh
cargo run --example inmemory_server --features server
curl -H 'Authorization: Bearer acme-demo-token' http://127.0.0.1:8080/Users
```

Pass another address as first argument if the port is taken. The [`scimitar-server` README](https://github.com/ferriskey/scimitar/tree/main/crates/scimitar-server) explains how to plug in a real backend.

With that server running, the client example creates a user and a group, deactivates the user, and deletes both:

```sh
cargo run --example provision --features client
```

## Documentation

- [Compatibility with Entra ID and Okta](https://github.com/ferriskey/scimitar/blob/main/docs/compat.md)
- [Prior art](https://github.com/ferriskey/scimitar/blob/main/docs/prior-art.md)

## Minimum supported Rust version

Rust 1.89. CI builds every crate with it. Raising it is a minor version change, never a patch.

## Versioning

The crates follow [Semantic Versioning](https://semver.org) as Cargo applies it, and all share one version number.

Every 0.0.x release bumps the last number and can contain breaking changes. Cargo treats each one as incompatible with the others, so `cargo update` does not move from one to the next. The rules below, and the one on the minimum Rust version, apply from 0.1.0:

- Before 1.0, a breaking change bumps the minor version, and everything else bumps the patch version.
- Breaking changes include the Rust API, and any change to the SCIM responses that a conforming client could observe.
- Accepting a request shape that used to be refused is not a breaking change.
- `scimitar-server` exposes `axum` types and `scimitar-client` exposes `reqwest` types. A new major version of either is a breaking change here too.

Each crate has its own `CHANGELOG.md`.

## Contributing

Read [CONTRIBUTING.md](https://github.com/ferriskey/scimitar/blob/main/CONTRIBUTING.md). Report vulnerabilities as described in [SECURITY.md](https://github.com/ferriskey/scimitar/blob/main/SECURITY.md).

## License

Apache-2.0.
