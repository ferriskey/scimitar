# scimitar-types

SCIM 2.0 data model (RFC 7643) and protocol messages (RFC 7644) with serde.

It contains `User`, `EnterpriseUser`, `Group`, `Meta` and `ETag`, the messages `ListResponse`, `SearchRequest`, `PatchRequest`, `BulkRequest`, `BulkResponse` and `ErrorResponse`, the discovery documents, and the schema definitions of RFC 7643 as Rust values.

```rust
use scimitar_types::{User, urn};
use serde_json::json;

let user: User = serde_json::from_value(json!({
    "schemas": [urn::USER, urn::ENTERPRISE_USER],
    "userName": "bjensen",
    "emails": [{"value": "bjensen@example.com", "type": "work", "primary": true}],
    urn::ENTERPRISE_USER: {"employeeNumber": "701984"},
    "urn:example:badge:2.0:User": {"number": "A1"}
}))?;

let employee_number = user.enterprise.and_then(|enterprise| enterprise.employee_number);
assert_eq!(employee_number.as_deref(), Some("701984"));
assert_eq!(user.extensions.get("urn:example:badge:2.0:User"), Some(&json!({"number": "A1"})));
# Ok::<(), serde_json::Error>(())
```

## What is strict and what is not

Resources and requests refuse unknown members, because a misspelled attribute that is silently dropped is hard to notice. Extensions are open: any member whose name is a URI is kept in `extensions`. Responses and `SearchRequest` ignore unknown members, so that a newer peer can add some.

`Password` hides its content from `Debug` and erases it from memory on drop.

Attribute names are matched exactly here. RFC 7643 makes them case insensitive, and `scimitar-server` and `scimitar-client` normalize the case before they deserialize.

## Schema definitions

`user_schema()`, `group_schema()` and `enterprise_user_schema()` follow RFC 7643 section 8.7, apart from these corrections:

- Binary attributes, references, and values that hold the `id` of a resource are `caseExact`, as sections 2.3.6, 2.3.7 and 3.1 require. The JSON of section 8.7.1 says `false`.
- `Group.displayName` is required, as section 4.2 says.
- `addresses.primary` and `members.display` are declared, since the RFC uses both.

Every JSON example of both RFCs is a test fixture. The few that are not valid JSON as printed are repaired, and the repairs are listed next to the fixtures.
