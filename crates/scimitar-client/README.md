# scimitar-client

Async client that provisions users and groups to a SCIM 2.0 service (RFC 7644), on top of `reqwest`.

```rust,no_run
use scimitar_client::{BearerToken, ScimClient};
use scimitar_types::{Group, PatchOperation, PatchRequest, User};
use serde_json::json;

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let token = BearerToken::new(std::env::var("SCIM_TOKEN")?)?;
let client = ScimClient::new("https://example.com/scim/v2", token)?;

let saved = client.create(&User::new("bjensen")).await?;

let staff: Vec<Group> = client.find_by("displayName", "Staff").await?;
if let Some(id) = staff.first().and_then(|group| group.id.as_deref()) {
    let join = PatchRequest::new(vec![
        PatchOperation::add("members", json!([{"value": saved.id}])),
    ]);
    client.patch::<Group>(id, &join, None).await?;
}

let deactivate = PatchRequest::new(vec![PatchOperation::replace("active", json!(false))]);
client.patch::<User>(&saved.id, &deactivate, None).await?;
# Ok(())
# }
```

## Operations

| Method | Request |
| --- | --- |
| `create` | `POST /Users` |
| `get`, `get_without` | `GET /Users/{id}`, the second with `excludedAttributes` |
| `replace` | `PUT /Users/{id}` |
| `patch` | `PATCH /Users/{id}` |
| `delete` | `DELETE /Users/{id}` |
| `list` | `GET /Users` with the search in the query string |
| `search` | `POST /Users/.search` |
| `find_by` | `list` with `attribute eq "value"`, first page only |
| `pages` | `list`, one page after the other |
| `bulk` | `POST /Bulk` |
| `service_provider_config` | `GET /ServiceProviderConfig` |

The type parameter picks the endpoint: `User`, `Group`, or any type that implements `Resource`.

`list` works with more services than `search`, but puts the filter in the URL, where proxies log it. `find_by` escapes the value, not the name of the attribute: do not build that name from user input.

`create`, `replace` and `patch` return a `Saved` with the `id`, the version and the location. The resource is decoded when you call `Saved::resource`, so a body this crate cannot read does not turn a successful write into an error. It is `None` when the service sent no usable body: many answer 204 to a PATCH on a group.

The `version` argument is sent as `If-Match`. The service then answers 412 if the resource changed since. Adding a user to a group can change the version of the user too. The version of a resource that was read is in its `meta`, taken from the `ETag` header if the body does not have it.

`User` and `Group` need `userName` and `displayName` to be decoded. When you restrict a search with `attributes`, keep these two, or use `excluded_attributes`.

`bulk` sends the request as it is. The limits of the service are in `service_provider_config`. The results are in the body, so a body that cannot be read is an error although the service accepted the batch: after `Error::Transport`, `Error::Decode` or `Error::ResponseTooLarge`, look up which operations were applied.

## Tokens

`BearerToken` is a `TokenProvider` that always gives the same token. Implement the trait to fetch and cache tokens:

```rust
use scimitar_client::{BearerToken, InvalidToken, TokenProvider};

struct Vault;

impl TokenProvider for Vault {
    type Error = InvalidToken;

    async fn token(&self, rejected: Option<&BearerToken>) -> Result<BearerToken, InvalidToken> {
        match rejected {
            Some(_) => BearerToken::new("renewed"),
            None => BearerToken::new("cached"),
        }
    }
}
```

`token` is called before each attempt, so it has to cache. After a 401 it is called again with the rejected token. If it returns a different one the request is sent once more, otherwise the 401 is returned.

All the tokens of a provider must stand for the same tenant and the same principal, because one call can use several of them. Create one client per tenant.

## Retries

`RetryPolicy` makes 3 retries by default. The delay starts at 500 ms and doubles up to 30 s, and a random part of up to one half is removed from it. `Retry-After` is a minimum. When it exceeds the maximum delay the error is returned at once, with the value in `ServiceError::retry_after`.

| Failure | GET, PUT, DELETE, `search` | `create`, `patch`, `bulk` |
| --- | --- | --- |
| No connection, 429 | retried | retried |
| Timeout, broken connection, 502, 503, 504, even with `Retry-After` | retried | returned |
| Anything else, 500 included | returned | returned |

In the second row the service may have applied the request. Sending a creation again could create a group twice, so the caller has to look the resource up first, for example with `find_by` on `externalId`.

Consequences for retried writes:

- A DELETE that gets a 404 after such a failure is a success.
- A `replace` with a version can get a 412 because its own first attempt went through.

The timeout is 30 s per attempt, retries excluded. Wrap the call in `tokio::time::timeout` to bound the whole.

## Reading what services send

Responses are normalized before they are decoded into `User` and `Group`: the case of attribute names is fixed, `schemas` is completed, and `null`, malformed versions and attributes that are in no schema are dropped. Dropped attributes are logged at debug level by name, without their value. [`docs/compat.md`](https://github.com/ferriskey/scimitar/blob/main/docs/compat.md) has the list.

A resource that was read and then sent back with `replace` therefore loses the attributes this crate does not know. Prefer `patch` to change a resource you do not own entirely. Extensions are kept as they are.

A type of your own that implements `Resource` for another schema is decoded without normalization.

## Safety

- The base URL must use `https`, unless `ClientBuilder::allow_http` is called. It cannot contain credentials.
- Redirects are followed for 307 and 308 only, and only on the same origin. A request holds personal data, and sometimes a password, that another host should not receive.
- Resource ids are encoded as one path segment. An empty id, `.`, `..` and control characters are refused, because the request would target the whole collection or another resource.
- Responses are limited to 16 MiB, and the body of an error to 64 KiB.
- `BearerToken` hides its content from `Debug` and erases it on drop. Transport errors do not show the URL, which may contain a filter. A decoding error does not show the value it stopped at: read it with `DecodeError::cause`. The `detail` of a `ServiceError` is the text of the service, and may name a user.

If the base URL comes from your own customers, this crate does not prevent it from pointing to your internal network. Give `ClientBuilder::http_client` a `reqwest::Client` with a DNS resolver that refuses private addresses. With your own client, also set `same_origin_redirects()` as its redirect policy: the default of `reqwest` follows other origins.

## Features

- `rustls`, enabled by default: TLS with `rustls` and the certificate store of the platform.
- `native-tls`: TLS of the platform.

`reqwest` is re-exported as `scimitar_client::reqwest`. A new major version of it is a breaking change here.
