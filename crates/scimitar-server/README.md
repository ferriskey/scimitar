# scimitar-server

A SCIM 2.0 service provider (RFC 7644) for axum, generic over the storage and the tenant.

```rust
use axum::extract::Request;
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use scimitar_server::{InMemoryProvider, RequestContext, ScimError, ServerConfig, Tenant, router};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Organization(u64);

#[derive(Clone)]
struct Connector(&'static str);

impl Tenant for Organization {
    type Principal = Connector;
}

fn authenticate(request: &Request) -> Option<RequestContext<Organization>> {
    let token = request.headers().get("authorization")?;
    (token == "Bearer secret").then(|| RequestContext::new(Organization(42), Connector("okta")))
}

async fn require_connector(mut request: Request, next: Next) -> Response {
    match authenticate(&request) {
        Some(context) => {
            request.extensions_mut().insert(context);
            next.run(request).await
        }
        None => ScimError::unauthorized("Unknown token").into_response(),
    }
}

let scim: axum::Router = router(
    InMemoryProvider::<Organization>::default(),
    ServerConfig::new("https://example.com/scim/v2"),
)
.layer(from_fn(require_connector));

let app: axum::Router = axum::Router::new().nest("/scim/v2", scim);
```

## Authentication

This crate does not authenticate. A layer in front of the router inserts a `RequestContext`, which carries the tenant and the principal, in the request extensions. A resource request without a context gets a 500, so a forgotten layer does not expose data. The discovery endpoints do not read the context: whether they are public depends on where the layer is applied.

When the public URL depends on the tenant, `RequestContext::with_base_url` overrides the one of `ServerConfig`. The router can be nested under a path with parameters, such as `/organizations/{id}/scim/v2`.

## Endpoints

`/Users`, `/Groups`, their `/.search`, the root `/.search`, `/Bulk`, `/ServiceProviderConfig`, `/ResourceTypes` and `/Schemas`. `/Me` answers 501, and so does `/Bulk` after `ServerConfig::bulk(false)`.

The router validates resources against the schema, applies PATCH, compiles filters, handles `ETag`, `If-Match` and `If-None-Match`, paginates, projects and formats errors. [`docs/compat.md`](https://github.com/ferriskey/scimitar/blob/main/docs/compat.md) lists what it tolerates from Entra ID and Okta.

## Writing a provider

Implement `ResourceProvider<T, User>` and `ResourceProvider<T, Group>`. A type that has both is a `ScimProvider<T>`. The contract:

- `create` assigns the `id` and the whole `meta`, except `location`, which the router fills.
- `replace` checks the `Precondition` and writes atomically, typically with `UPDATE … WHERE id = $1 AND version = $2`. It changes `meta.version` and returns `ProviderError::PreconditionFailed` when the version does not match. PATCH relies on it to avoid lost updates.
- `password` is only present when the client sent one. In `replace`, `None` means "keep the current password". The router never returns it.
- `list` receives a filter already checked against the schema: canonical attribute names, values of the right type, no attribute that is never returned. Translate it with a visitor from `scimitar-filter`. `ListQuery::evaluate` does the filtering, sorting and pagination in memory instead.
- `projection.includes("members")` is false when the client does not want the members, so a group can be read without loading them.
- `meta.version` changes whenever the representation does. That includes `groups` on a user, if you return it.
- Listing needs a stable order, or pages overlap.

`patch` has a default implementation: read, apply, `replace`, and retry if someone else wrote in between. A backend that stores group members in a table can override it and translate `patch.actions()` to `INSERT` and `DELETE`.

An override checks the `Precondition`, changes `meta.version` only when a row changed, and returns the group with its `id` and `meta`. It only has to load the members when `projection.includes("members")` is true, which is not the case for a response without a body, such as the default 204. For actions it does not translate, it can fall back to `modify` with `patch.apply`. [`tests/member_table.rs`](https://github.com/ferriskey/scimitar/blob/main/crates/scimitar-server/tests/member_table.rs) shows such a provider.

`InMemoryProvider` is for tests and demonstrations. It never stores passwords.

## Limits

`ServerConfig` bounds the body size, the number of bulk and PATCH operations, the page size, and the length, depth and number of comparisons of a filter.

`max_work` bounds what these limits do not catch, such as a filter applied to each of many values, or one large value copied to all of them. One unit is one value visited, one comparison made on a value, or one byte copied to an additional value. The default is 5 million units per request, and one `/Bulk` request has a single budget. Beyond it the operation answers 413. The default `patch` reads the whole resource, so a PATCH costs at least one unit per member of the group. A backend with groups of several million members should override it.

The budget covers the work done by this crate, not the queries of your backend.

## Extensions

`ServerConfig::extend_users` and `extend_groups` register a schema extension. Its attributes are then validated, filterable, and listed in `/Schemas`, and an attribute it does not declare is refused like any unknown attribute. The enterprise extension of RFC 7643 is registered for users. Extensions that are not registered are stored and returned as they are.

## Known gaps

- `sortBy` on the root `/.search` answers 501, since it would need a merge of two resource types.
- `userName` is compared without the PRECIS preparation of RFC 7643 section 4.1.1.
- An attribute declared `returned: request` is only returned when named in `attributes`, not after the write that sets it.
- Resource types other than `User` and `Group` are not supported.
