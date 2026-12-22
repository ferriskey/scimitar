#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use common::{Api, acme, names, query};
use scimitar_types::urn;
use serde_json::{Value, json};

async fn provisioned(api: &Api) -> String {
    let created = api
        .post(
            "/Users",
            json!({
                "schemas": [urn::USER],
                "userName": "test.user@okta.local",
                "name": {"givenName": "Test", "familyName": "User"},
                "emails": [{"primary": true, "value": "test.user@okta.local", "type": "work"}],
                "displayName": "Test User",
                "locale": "en-US",
                "externalId": "00ujl29u0le5T6Aj10h7",
                "groups": [],
                "password": "1mz050nq",
                "active": true
            }),
        )
        .await
        .expect(201);
    assert_eq!(created.body["active"], true);
    assert_eq!(created.body.get("password"), None);
    created.id()
}

#[tokio::test]
async fn setup_and_import_page_through_users() {
    let api = acme();
    for index in 0..3 {
        api.user(&format!("user{index}"), json!({})).await;
    }
    let first = api
        .get("/Users?startIndex=1&count=2")
        .await
        .expect(200)
        .body;
    let second = api
        .get("/Users?startIndex=3&count=2")
        .await
        .expect(200)
        .body;
    for (page, expected) in [(&first, 2), (&second, 1)] {
        assert_eq!(page["totalResults"], 3);
        assert_eq!(page["itemsPerPage"], expected);
        assert!(page["startIndex"].is_u64());
    }
    let seen = [names(&first, "userName"), names(&second, "userName")].concat();
    assert_eq!(seen, ["user0", "user1", "user2"]);
}

#[tokio::test]
async fn the_existence_check_precedes_the_creation() {
    let api = acme();
    let uri = format!(
        "/Users?filter={}&startIndex=1&count=100",
        query(r#"userName eq "test.user@okta.local""#)
    );
    let nobody = api.get(&uri).await.expect(200).body;
    assert_eq!(
        nobody,
        json!({"schemas": [urn::LIST_RESPONSE], "totalResults": 0, "startIndex": 1,
                              "itemsPerPage": 0, "Resources": []})
    );
    let id = provisioned(&api).await;
    assert_eq!(
        api.get(&uri).await.expect(200).body["Resources"][0]["id"],
        id
    );

    let duplicate = json!({"schemas": [urn::USER], "userName": "test.user@okta.local"});
    api.post("/Users", duplicate)
        .await
        .expect_error(409, Some("uniqueness"));
}

#[tokio::test]
async fn profile_updates_put_back_what_was_read() {
    let api = acme();
    let id = provisioned(&api).await;
    let uri = format!("/Users/{id}");
    let mut user = api.get(&uri).await.expect(200).body;
    user["name"]["middleName"] = "Excited".into();
    user["groups"] = json!([]);

    let updated = api.put(&uri, user).await.expect(200).body;
    assert_eq!(
        updated["name"],
        json!({"givenName": "Test", "middleName": "Excited", "familyName": "User"})
    );
    assert_eq!(updated["id"], id);
}

#[tokio::test]
async fn deactivation_has_no_path() {
    let api = acme();
    let id = provisioned(&api).await;
    for active in [false, true] {
        let user = api
            .patch(
                &format!("/Users/{id}"),
                json!([{"op": "replace", "value": {"active": active}}]),
            )
            .await
            .expect(200)
            .body;
        assert_eq!(user["active"], active);
        assert_eq!(user["userName"], "test.user@okta.local");
    }
}

#[tokio::test]
async fn a_pushed_group_is_created_empty_then_renamed_with_its_id_in_the_value() {
    let api = acme();
    let created = api
        .post(
            "/Groups",
            json!({
                "schemas": [urn::GROUP], "displayName": "Test SCIMv2", "members": []
            }),
        )
        .await
        .expect(201);
    let uri = format!("/Groups/{}", created.id());

    api.patch(&uri, json!([{"op": "replace", "value": {"id": created.id(), "displayName": "Test SCIMv2 renamed"}}])).await.expect(204);
    let group = api.get(&uri).await.expect(200).body;
    assert_eq!(group["displayName"], "Test SCIMv2 renamed");
    assert_eq!(group["id"], created.id());
}

fn values(group: &Value) -> Vec<&str> {
    group["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["value"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn membership_changes_combine_remove_and_add() {
    let api = acme();
    let group = api.group("Test SCIMv2", &["23a35c27", "keep"]).await;
    let uri = format!("/Groups/{group}");
    api.patch(&uri, json!([
        {"op": "remove", "path": "members[value eq \"23a35c27\"]"},
        {"op": "add", "path": "members", "value": [{"value": "902c246b", "display": "test.user@okta.local"}]}
    ])).await.expect(204);
    assert_eq!(values(&api.get(&uri).await.body), ["keep", "902c246b"]);

    api.patch(
        &uri,
        json!([{"op": "replace", "path": "members", "value": [
            {"value": "a", "display": "a@okta.local"}, {"value": "b", "display": "b@okta.local"}
        ]}]),
    )
    .await
    .expect(204);
    assert_eq!(values(&api.get(&uri).await.body), ["a", "b"]);
}

#[tokio::test]
async fn wizard_integrations_put_the_whole_group() {
    let api = acme();
    let group = api.group("Tour Guides", &["a"]).await;
    let uri = format!("/Groups/{group}");
    let replaced = api.put(&uri, json!({
        "schemas": [urn::GROUP], "id": "e9e30dba-f08f-4109-8486-d5c6a331660a", "displayName": "Tour Guides",
        "members": [{"value": "b", "display": "b@example.com"}, {"value": "c", "display": "c@example.com"}]
    })).await.expect(200).body;
    assert_eq!(replaced["id"], group);
    assert_eq!(values(&replaced), ["b", "c"]);
}
