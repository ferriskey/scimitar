#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use scimitar_types::{
    ErrorResponse, Group, PatchOp, PatchRequest, SchemaSet, User, enterprise_user_schema, urn,
};
use serde_json::{Value, json};

fn user(extra: Value) -> Result<User, serde_json::Error> {
    let mut body = json!({"schemas": [urn::USER], "userName": "bjensen"});
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(body)
}

#[test]
fn unknown_core_attributes_are_rejected() {
    let error = user(json!({"favouriteColour": "blue"})).unwrap_err();
    assert!(error.to_string().contains("favouriteColour"), "{error}");
    assert!(user(json!({"name": {"first": "Barbara"}})).is_err());
    assert!(user(json!({"emails": [{"value": "a@b.c", "verified": true}]})).is_err());
}

#[test]
fn unknown_extension_attributes_are_preserved() {
    let custom = "urn:example:params:scim:schemas:extension:acme:2.0:User";
    let original = json!({
        "schemas": [urn::USER, urn::ENTERPRISE_USER, custom],
        "userName": "bjensen",
        urn::ENTERPRISE_USER: {"department": "Tour Operations", "badge": {"colour": "blue"}},
        custom: {"shoeSize": 42, "nested": [1, {"a": null}]},
    });
    let parsed: User = serde_json::from_value(original.clone()).unwrap();

    assert_eq!(parsed.extensions.get(custom).unwrap()["shoeSize"], 42);
    assert_eq!(serde_json::to_value(&parsed).unwrap(), original);
}

#[test]
fn null_and_absent_are_equivalent() {
    let explicit = user(json!({"title": null, "emails": null, "addresses": []})).unwrap();
    assert_eq!(explicit, User::new("bjensen"));
}

#[test]
fn the_resource_schema_is_mandatory() {
    for schemas in [
        json!([]),
        json!([urn::GROUP]),
        json!([urn::USER, urn::USER]),
    ] {
        let body = json!({"schemas": schemas, "userName": "bjensen"});
        assert!(
            serde_json::from_value::<User>(body.clone()).is_err(),
            "{body}"
        );
    }
    let missing = json!({"displayName": "Tour Guides"});
    assert!(serde_json::from_value::<Group>(missing).is_err());
}

#[test]
fn messages_require_their_own_schema() {
    let body = json!({"schemas": [urn::ERROR], "Operations": []});
    assert!(serde_json::from_value::<PatchRequest>(body).is_err());
}

#[test]
fn patch_distinguishes_a_null_value_from_a_missing_one() {
    let body = json!({"schemas": [urn::PATCH_OP], "Operations": [
        {"op": "Replace", "path": "title", "value": null},
        {"op": "remove", "path": "title"},
    ]});
    let patch: PatchRequest = serde_json::from_value(body).unwrap();

    assert_eq!(patch.operations[0].op, PatchOp::Replace);
    assert_eq!(patch.operations[0].value, Some(Value::Null));
    assert_eq!(patch.operations[1].value, None);
}

#[test]
fn error_status_is_a_string() {
    let numeric = json!({"schemas": [urn::ERROR], "status": 404});
    assert!(serde_json::from_value::<ErrorResponse>(numeric).is_err());
    let out_of_range = json!({"schemas": [urn::ERROR], "status": "42"});
    assert!(serde_json::from_value::<ErrorResponse>(out_of_range).is_err());
}

#[test]
fn schema_sets_compare_without_order_or_case() {
    let a = SchemaSet::try_from(vec!["urn:a:A".to_owned(), "urn:b:B".to_owned()]).unwrap();
    let b = SchemaSet::try_from(vec!["URN:B:b".to_owned(), "urn:a:A".to_owned()]).unwrap();
    assert_eq!(a, b);
}

#[test]
fn attribute_lookup_ignores_case() {
    let schema = enterprise_user_schema();
    let manager = schema.attribute("MANAGER").unwrap();
    assert_eq!(
        manager.sub_attribute("DISPLAYNAME").unwrap().name,
        "displayName"
    );
}
