#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use scimitar_filter::{CommonAttributeTypes, Filter};
use serde_json::{Value, json};

static USER: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "userName": "bjensen",
        "active": true,
        "name": {"familyName": "Jensen"},
        "emails": [{"value": "bjensen@example.com", "type": "work", "primary": true}],
        "meta": {"created": "2010-01-23T04:56:22Z"},
        "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User": {"employeeNumber": "701984"}
    })
});

fuzz_target!(|raw: &str| {
    let Ok(filter) = raw.parse::<Filter>() else {
        return;
    };
    let printed = filter.to_string();
    if let Ok(reparsed) = printed.parse::<Filter>() {
        assert_eq!(reparsed, filter);
    }
    let _ = filter.matches(&USER, &CommonAttributeTypes);
});
