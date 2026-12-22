#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use axum::http::Method;
use common::{Api, BASE, acme, query};
use scimitar_server::{PatchResponse, ServerConfig};
use scimitar_types::urn;
use serde_json::{Value, json};

const GROUP_ID: &str = "http://schemas.microsoft.com/2006/11/ResourceManagement/ADSCIM/2.0/Group";

async fn provisioned(api: &Api) -> String {
    let body = json!({
        "schemas": [urn::USER, urn::ENTERPRISE_USER],
        "externalId": "0a21f0f2-8d2a-4f8e-bf98-7363c4aed4ef",
        "userName": "Test_User_00aa00aa",
        "active": true,
        "emails": [{"primary": true, "type": "work", "value": "Test_User_11bb11bb@testuser.com"}],
        "meta": {"resourceType": "User"},
        "name": {"formatted": "givenName familyName", "familyName": "familyName", "givenName": "givenName"},
        "roles": []
    });
    api.post("/Users", body).await.expect(201).id()
}

async fn patched(api: &Api, id: &str, operations: Value) -> Value {
    api.patch(&format!("/Users/{id}"), operations)
        .await
        .expect(200)
        .body
}

async fn members(api: &Api, id: &str) -> Value {
    api.get(&format!("/Groups/{id}")).await.expect(200).body["members"].clone()
}

#[tokio::test]
async fn test_connection_expects_an_empty_list() {
    let filter = query(r#"userName eq "non-existent user""#);
    let list = acme()
        .get(&format!("/Users?filter={filter}"))
        .await
        .expect(200)
        .body;
    assert_eq!(list["totalResults"], 0);
    assert_eq!(list["Resources"], json!([]));
}

#[tokio::test]
async fn users_are_created_then_matched() {
    let api = acme();
    let id = provisioned(&api).await;
    for filter in [
        r#"userName eq "Test_User_00aa00aa""#,
        r#"externalId eq "0a21f0f2-8d2a-4f8e-bf98-7363c4aed4ef""#,
        r#"emails[type eq "work"].value eq "test_user_11bb11bb@testuser.com""#,
    ] {
        let list = api
            .get(&format!("/Users?filter={}", query(filter)))
            .await
            .expect(200)
            .body;
        assert_eq!(list["Resources"][0]["id"], id, "{filter}");
    }
}

#[tokio::test]
async fn null_attributes_are_unassigned_even_when_they_are_not_core_attributes() {
    let created = acme().post("/Users", json!({
        "schemas": [urn::USER, "urn:ietf:params:scim:schemas:extension:enterprise:2.0User"],
        "externalId": "jyoung", "userName": "jyoung@testuser.com", "active": true, "addresses": null,
        "displayName": "Joy Young", "emails": [{"type": "work", "value": "jyoung@Contoso.com", "primary": true}],
        "meta": {"resourceType": "User"}, "name": {"familyName": "Young", "givenName": "Joy"},
        "phoneNumbers": null, "preferredLanguage": null, "title": null, "department": null, "manager": null
    })).await.expect(201);
    assert_eq!(created.body["schemas"], json!([urn::USER]));
}

#[tokio::test]
async fn updates_use_capitalized_operations() {
    let api = acme();
    let id = provisioned(&api).await;
    let user = patched(&api, &id, json!([
        {"op": "Replace", "path": "emails[type eq \"work\"].value", "value": "updatedEmail@microsoft.com"},
        {"op": "Replace", "path": "name.familyName", "value": "updatedFamilyName"},
        {"op": "Replace", "path": "userName", "value": "5b50642d@testuser.com"},
        {"op": "Add", "path": "nickName", "value": "Babs"}
    ])).await;
    assert_eq!(user["emails"][0]["value"], "updatedEmail@microsoft.com");
    assert_eq!(user["name"]["familyName"], "updatedFamilyName");
    assert_eq!(user["userName"], "5b50642d@testuser.com");
    assert_eq!(user["nickName"], "Babs");
}

#[tokio::test]
async fn deactivation_uses_a_string_or_a_boolean() {
    let api = acme();
    let id = provisioned(&api).await;
    for (op, value, expected) in [
        ("Replace", json!("False"), false),
        ("Replace", json!("True"), true),
        ("replace", json!(false), false),
    ] {
        let user = patched(
            &api,
            &id,
            json!([{"op": op, "path": "active", "value": value}]),
        )
        .await;
        assert_eq!(user["active"], expected);
    }
    let still_there = api.get(&format!("/Users/{id}")).await.expect(200);
    assert_eq!(still_there.body["active"], false);
}

#[tokio::test]
async fn envelope_keys_are_matched_in_any_case() {
    let api = acme();
    let id = provisioned(&api).await;
    for key in ["Operations", "operations", "OPERATIONS"] {
        let body = json!({"schemas": [urn::PATCH_OP], key: [{"Op": "Replace", "Path": "active", "Value": false}]});
        api.call(Method::PATCH, &format!("/Users/{id}"), &[], Some(body))
            .await
            .expect(200);
    }
}

#[tokio::test]
async fn a_value_without_a_path_can_hold_dotted_and_qualified_keys() {
    let api = acme();
    let id = provisioned(&api).await;
    let employee_number = format!("{}:employeeNumber", urn::ENTERPRISE_USER);
    let user = patched(&api, &id, json!([
        {"op": "replace", "path": "emails[type eq \"work\"].value", "value": "TestMhvaes@test.microsoft.com"},
        {"op": "replace", "value": {
            "displayName": "Bjfe", "name.givenName": "Kkom", "name.familyName": "Unua", &*employee_number: "Aklq"
        }}
    ])).await;
    assert_eq!(user["displayName"], "Bjfe");
    assert_eq!(
        user["name"],
        json!({"formatted": "givenName familyName", "givenName": "Kkom", "familyName": "Unua"})
    );
    assert_eq!(user[urn::ENTERPRISE_USER]["employeeNumber"], "Aklq");
    assert_eq!(user["schemas"], json!([urn::USER, urn::ENTERPRISE_USER]));
}

#[tokio::test]
async fn adding_through_a_filter_creates_the_missing_element() {
    let api = acme();
    let id = provisioned(&api).await;
    let user = patched(
        &api,
        &id,
        json!([
            {"op": "Add", "path": "phoneNumbers[type eq \"mobile\"].value", "value": "+1 555"},
            {"op": "Add", "path": "addresses[type eq \"work\"].locality", "value": "Redmond"}
        ]),
    )
    .await;
    assert_eq!(
        user["phoneNumbers"],
        json!([{"type": "mobile", "value": "+1 555"}])
    );
    assert_eq!(
        user["addresses"],
        json!([{"type": "work", "locality": "Redmond"}])
    );
}

#[tokio::test]
async fn the_manager_is_set_with_an_unqualified_path_in_three_shapes() {
    let api = acme();
    let id = provisioned(&api).await;
    let qualified = format!("{}:manager", urn::ENTERPRISE_USER);
    for (path, value) in [
        (
            "manager",
            json!([{"$ref": "http://example.com/scim/Users/m1", "value": "m1"}]),
        ),
        (&*qualified, json!({"value": "m1"})),
        (&*qualified, json!("m1")),
    ] {
        let user = patched(
            &api,
            &id,
            json!([{"op": "Add", "path": path, "value": value}]),
        )
        .await;
        assert_eq!(
            user[urn::ENTERPRISE_USER]["manager"]["value"],
            "m1",
            "{path}"
        );
        patched(&api, &id, json!([{"op": "Remove", "path": path}])).await;
    }
}

#[tokio::test]
async fn groups_follow_the_documented_sequence() {
    let api = acme();
    let user = provisioned(&api).await;
    let group = api
        .post(
            "/Groups",
            json!({
                "schemas": [urn::GROUP, GROUP_ID],
                "externalId": "8aa1a0c0-c4c3-4bc0-b4a5-2ef676900159",
                "displayName": "displayName",
                "meta": {"resourceType": "Group"}
            }),
        )
        .await
        .expect(201)
        .id();
    let uri = format!("/Groups/{group}");

    let renamed = api
        .patch(
            &uri,
            json!([{"op": "Replace", "path": "displayName", "value": "updatedDisplayName"}]),
        )
        .await
        .expect(204);
    assert_eq!(renamed.body, Value::Null);
    api.patch(
        &uri,
        json!([{"op": "Add", "path": "members", "value": [{"$ref": null, "value": user}]}]),
    )
    .await
    .expect(204);
    assert_eq!(members(&api, &group).await, json!([{"value": user}]));

    let without_members = api
        .get(&format!("{uri}?excludedAttributes=members"))
        .await
        .expect(200)
        .body;
    assert_eq!(without_members.get("members"), None);
    let filter = query(r#"displayName eq "updatedDisplayName""#);
    let list = api
        .get(&format!(
            "/Groups?excludedAttributes=members&filter={filter}"
        ))
        .await
        .expect(200)
        .body;
    assert_eq!(list["totalResults"], 1);
    assert_eq!(list["Resources"][0].get("members"), None);

    api.delete(&uri).await.expect(204);
}

#[tokio::test]
async fn members_are_removed_by_value_or_by_filter() {
    let api = acme();
    let group = api.group("displayName", &["u1091", "u2", "u3"]).await;
    let uri = format!("/Groups/{group}");

    api.patch(
        &uri,
        json!([{"op": "Remove", "path": "members", "value": [{"$ref": null, "value": "u1091"}]}]),
    )
    .await
    .expect(204);
    assert_eq!(
        members(&api, &group).await,
        json!([{"value": "u2"}, {"value": "u3"}])
    );
    api.patch(
        &uri,
        json!([{"op": "remove", "path": "members[value eq \"u2\"]"}]),
    )
    .await
    .expect(204);
    assert_eq!(members(&api, &group).await, json!([{"value": "u3"}]));
}

#[tokio::test]
async fn the_group_patch_body_is_configurable() {
    let config = ServerConfig::new(BASE).group_patch_response(PatchResponse::Resource);
    let api = Api::with_config(config).tenant("acme");
    let group = api.group("a", &[]).await;
    let reply = api
        .patch(
            &format!("/Groups/{group}"),
            json!([{"op": "Replace", "path": "displayName", "value": "b"}]),
        )
        .await
        .expect(200);
    assert_eq!(reply.body["displayName"], "b");
}
