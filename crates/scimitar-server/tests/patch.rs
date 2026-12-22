#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use common::{Api, BASE, acme};
use scimitar_server::ServerConfig;
use scimitar_types::urn;
use serde_json::{Value, json};

async fn patched(api: &Api, uri: &str, operations: Value) -> Value {
    api.patch(&format!("{uri}?excludedAttributes=meta"), operations)
        .await
        .expect(200)
        .body
}

async fn member_values(api: &Api, group: &str) -> Vec<String> {
    let body = api.get(&format!("/Groups/{group}")).await.expect(200).body;
    let mut values: Vec<String> = body["members"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|member| member["value"].as_str().unwrap().to_owned())
        .collect();
    values.sort();
    values
}

#[tokio::test]
async fn the_group_examples_of_rfc_7644_apply() {
    let api = acme();
    let group = api.group("Tour Guides", &["babs"]).await;
    let uri = format!("/Groups/{group}");

    let add = json!([{"op": "add", "path": "members", "value": [{"display": "James Smith", "value": "james"}]}]);
    api.patch(&uri, add.clone()).await.expect(204);
    assert_eq!(member_values(&api, &group).await, ["babs", "james"]);

    let before = api.get(&uri).await;
    api.patch(&uri, add).await.expect(204);
    let after = api.get(&uri).await;
    assert_eq!(after.header("etag"), before.header("etag"));
    assert_eq!(after.body, before.body);

    api.patch(
        &uri,
        json!([
            {"op": "remove", "path": "members[value eq\"babs\"]"},
            {"op": "add", "path": "members", "value": [{"value": "mandy"}]},
        ]),
    )
    .await
    .expect(204);
    assert_eq!(member_values(&api, &group).await, ["james", "mandy"]);

    api.patch(
        &uri,
        json!([{"op": "remove", "path": "members[value eq \"nobody\"]"}]),
    )
    .await
    .expect(204);
    api.patch(
        &uri,
        json!([{"op": "replace", "path": "members", "value": [{"value": "a"}, {"value": "b"}]}]),
    )
    .await
    .expect(204);
    assert_eq!(member_values(&api, &group).await, ["a", "b"]);

    api.patch(&uri, json!([{"op": "remove", "path": "members"}]))
        .await
        .expect(204);
    assert_eq!(member_values(&api, &group).await, Vec::<String>::new());
}

#[tokio::test]
async fn the_user_examples_of_rfc_7644_apply() {
    let api = acme();
    let id = api.user("bjensen", json!({
        "emails": [{"value": "bjensen@example.com", "type": "work", "primary": true}],
        "addresses": [
            {"type": "work", "streetAddress": "100 Universal City Plaza", "locality": "Hollywood"},
            {"type": "home", "streetAddress": "456 Hollywood Blvd", "primary": true},
        ],
    })).await;
    let uri = format!("/Users/{id}");

    let user = patched(
        &api,
        &uri,
        json!([{"op": "add", "value": {
            "emails": [{"value": "babs@jensen.org", "type": "home"}], "nickname": "Babs"
        }}]),
    )
    .await;
    assert_eq!(user["nickName"], "Babs");
    assert_eq!(user["emails"].as_array().unwrap().len(), 2);

    let user = patched(
        &api,
        &uri,
        json!([{"op": "replace", "path": "addresses[type eq \"work\"]",
        "value": {"type": "work", "streetAddress": "911 Universal City Plaza", "primary": true}}]),
    )
    .await;
    assert_eq!(
        user["addresses"],
        json!([
            {"type": "work", "streetAddress": "911 Universal City Plaza", "primary": true},
            {"type": "home", "streetAddress": "456 Hollywood Blvd", "primary": false},
        ])
    );

    let user = patched(
        &api,
        &uri,
        json!([{"op": "replace",
        "path": "addresses[type eq \"work\"].streetAddress", "value": "1010 Broadway Ave"}]),
    )
    .await;
    assert_eq!(user["addresses"][0]["streetAddress"], "1010 Broadway Ave");
    assert_eq!(user["addresses"][0]["primary"], true);

    let user = patched(
        &api,
        &uri,
        json!([{"op": "remove",
        "path": "emails[type eq \"work\" and value ew \"example.com\"]"}]),
    )
    .await;
    assert_eq!(
        user["emails"],
        json!([{"value": "babs@jensen.org", "type": "home"}])
    );

    let user = patched(&api, &uri, json!([{"op": "replace", "value": {
        "emails": [{"value": "new@example.com", "type": "work", "primary": true}], "nickName": "B"}}])).await;
    assert_eq!(
        user["emails"],
        json!([{"value": "new@example.com", "type": "work", "primary": true}])
    );
    assert_eq!(user["nickName"], "B");
}

#[tokio::test]
async fn complex_attributes_merge_and_empty_ones_disappear() {
    let api = acme();
    let id = api
        .user(
            "bjensen",
            json!({"name": {"givenName": "Barbara", "familyName": "Jensen"}}),
        )
        .await;
    let uri = format!("/Users/{id}");

    let user = patched(
        &api,
        &uri,
        json!([{"op": "replace", "path": "name", "value": {"givenName": "Babs"}}]),
    )
    .await;
    assert_eq!(
        user["name"],
        json!({"givenName": "Babs", "familyName": "Jensen"})
    );

    let user = patched(
        &api,
        &uri,
        json!([
            {"op": "remove", "path": "name.givenName"},
            {"op": "replace", "path": "name.familyName", "value": null},
        ]),
    )
    .await;
    assert_eq!(user.get("name"), None);
    let user = patched(
        &api,
        &uri,
        json!([{"op": "add", "path": "name.givenName", "value": "Barbara"}]),
    )
    .await;
    assert_eq!(user["name"], json!({"givenName": "Barbara"}));
}

#[tokio::test]
async fn extension_attributes_are_patched_and_declared() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let uri = format!("/Users/{id}");
    let enterprise = urn::ENTERPRISE_USER;

    let user = patched(
        &api,
        &uri,
        json!([
            {"op": "add", "path": format!("{enterprise}:employeeNumber"), "value": "701984"},
            {"op": "add", "path": enterprise, "value": {"department": "Tours"}},
            {"op": "add", "path": format!("{enterprise}:manager.value"), "value": "26118915"},
        ]),
    )
    .await;
    assert_eq!(user["schemas"], json!([urn::USER, enterprise]));
    assert_eq!(
        user[enterprise],
        json!({"employeeNumber": "701984", "department": "Tours", "manager": {"value": "26118915"}})
    );

    let user = patched(&api, &uri, json!([{"op": "remove", "path": enterprise}])).await;
    assert_eq!(user["schemas"], json!([urn::USER]));
    assert_eq!(user.get(enterprise), None);

    let foreign = "urn:example:shoes:2.0:User";
    let user = patched(
        &api,
        &uri,
        json!([{"op": "add", "path": foreign, "value": {"size": 42}}]),
    )
    .await;
    assert_eq!(user[foreign], json!({"size": 42}));
}

#[tokio::test]
async fn only_one_value_stays_primary() {
    let api = acme();
    let id = api
        .user(
            "bjensen",
            json!({"emails": [{"value": "a", "primary": true}, {"value": "b"}]}),
        )
        .await;
    let uri = format!("/Users/{id}");

    let user = patched(
        &api,
        &uri,
        json!([{"op": "add", "path": "emails", "value": [{"value": "c", "primary": true}]}]),
    )
    .await;
    assert_eq!(
        user["emails"],
        json!([{"value": "a", "primary": false}, {"value": "b"}, {"value": "c", "primary": true}])
    );
    let user = patched(
        &api,
        &uri,
        json!([{"op": "replace", "path": "emails[value eq \"b\"].primary", "value": true}]),
    )
    .await;
    assert_eq!(
        user["emails"],
        json!([{"value": "a", "primary": false}, {"value": "b", "primary": true}, {"value": "c", "primary": false}])
    );
    api.patch(
        &uri,
        json!([{"op": "replace", "path": "emails[value pr].primary", "value": true}]),
    )
    .await
    .expect_error(400, Some("invalidValue"));
}

#[tokio::test]
async fn invalid_operations_leave_the_resource_untouched() {
    let api = acme();
    let id = api
        .user(
            "bjensen",
            json!({"title": "Guide", "emails": [{"value": "a", "type": "work"}]}),
        )
        .await;
    let uri = format!("/Users/{id}");
    let before = api.get(&uri).await.body;

    for (operation, scim_type) in [
        (json!({"op": "remove"}), "noTarget"),
        (json!({"op": "move", "path": "title"}), "invalidSyntax"),
        (json!({"op": "add", "path": "title"}), "invalidValue"),
        (json!({"op": "add", "value": "Boss"}), "invalidValue"),
        (
            json!({"op": "add", "path": "title[", "value": "a"}),
            "invalidPath",
        ),
        (
            json!({"op": "add", "path": "favouriteColour", "value": "blue"}),
            "invalidPath",
        ),
        (
            json!({"op": "add", "path": "title[value eq \"a\"]", "value": "blue"}),
            "invalidPath",
        ),
        (
            json!({"op": "replace", "path": "emails[colour eq \"a\"].value", "value": "b"}),
            "invalidFilter",
        ),
        (
            json!({"op": "replace", "path": "emails[type eq \"home\"].value", "value": "b"}),
            "noTarget",
        ),
        (
            json!({"op": "replace", "path": "id", "value": "b"}),
            "mutability",
        ),
        (
            json!({"op": "remove", "path": "meta.created"}),
            "mutability",
        ),
        (
            json!({"op": "add", "path": "groups", "value": [{"value": "admins"}]}),
            "mutability",
        ),
        (json!({"op": "remove", "path": "userName"}), "mutability"),
        (
            json!({"op": "replace", "path": "userName", "value": null}),
            "mutability",
        ),
        (
            json!({"op": "replace", "path": "userName", "value": ""}),
            "invalidValue",
        ),
        (
            json!({"op": "replace", "path": "active", "value": "maybe"}),
            "invalidValue",
        ),
        (
            json!({"op": "replace", "path": "title", "value": {"a": 1}}),
            "invalidValue",
        ),
    ] {
        let operations = json!([{"op": "replace", "path": "title", "value": "Changed"}, operation]);
        api.patch(&uri, operations)
            .await
            .expect_error(400, Some(scim_type));
    }
    api.patch(&uri, json!([]))
        .await
        .expect_error(400, Some("invalidSyntax"));
    assert_eq!(api.get(&uri).await.body, before);
}

#[tokio::test]
async fn removing_an_empty_list_of_members_removes_nobody() {
    let api = acme();
    let group = api.group("Tour Guides", &["a", "b"]).await;
    api.patch(
        &format!("/Groups/{group}"),
        json!([{"op": "remove", "path": "members", "value": []}]),
    )
    .await
    .expect(204);
    assert_eq!(member_values(&api, &group).await, ["a", "b"]);
}

#[tokio::test]
async fn the_number_of_operations_is_bounded() {
    let api = Api::with_config(ServerConfig::new(BASE).max_patch_operations(1)).tenant("acme");
    let id = api.user("bjensen", json!({})).await;
    let operation = json!({"op": "add", "path": "title", "value": "a"});
    api.patch(&format!("/Users/{id}"), json!([operation, operation]))
        .await
        .expect_error(413, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_patches_do_not_lose_updates() {
    let api = acme();
    let group = api.group("Tour Guides", &[]).await;
    let writers: Vec<_> = (0..12)
        .map(|index| {
            let (api, uri) = (api.clone(), format!("/Groups/{group}"));
            tokio::spawn(async move {
                let member = json!([{"op": "add", "path": "members", "value": [{"value": format!("u{index:02}")}]}]);
                api.patch(&uri, member).await.expect(204);
            })
        })
        .collect();
    for writer in writers {
        writer.await.unwrap();
    }
    assert_eq!(member_values(&api, &group).await.len(), 12);
}

#[tokio::test]
async fn null_sub_attributes_are_cleared_without_touching_the_others() {
    let api = acme();
    let name = json!({"givenName": "Barbara", "familyName": "Jensen"});
    for (operation, expected) in [
        (
            json!({"op": "replace", "path": "name", "value": {"givenName": null}}),
            json!({"familyName": "Jensen"}),
        ),
        (
            json!({"op": "replace", "value": {"name": {"givenName": null, "familyName": "New"}}}),
            json!({"familyName": "New"}),
        ),
        (
            json!({"op": "replace", "path": "name", "value": {}}),
            name.clone(),
        ),
    ] {
        let id = api
            .user(&operation.to_string(), json!({"name": name}))
            .await;
        let user = patched(&api, &format!("/Users/{id}"), json!([operation])).await;
        assert_eq!(user["name"], expected);
    }
}

#[tokio::test]
async fn read_only_sub_attributes_do_not_clear_their_parent() {
    let api = acme();
    let id = api
        .user(
            "bjensen",
            json!({urn::ENTERPRISE_USER: {"manager": {"value": "m1"}}}),
        )
        .await;
    let user = patched(
        &api,
        &format!("/Users/{id}"),
        json!([
            {"op": "replace", "path": "manager", "value": {"displayName": "Boss"}}
        ]),
    )
    .await;
    assert_eq!(
        user[urn::ENTERPRISE_USER]["manager"],
        json!({"value": "m1"})
    );
}

#[tokio::test]
async fn unregistered_extensions_are_patched_by_attribute() {
    let api = acme();
    let uri = "urn:x:params:2.0:User";
    let id = api
        .user(
            "bjensen",
            json!({uri: {"color": "blue", "size": 1, "tags": ["a"]}}),
        )
        .await;
    let user = patched(
        &api,
        &format!("/Users/{id}"),
        json!([
            {"op": "remove", "path": format!("{uri}:color")},
            {"op": "replace", "path": format!("{uri}:SIZE"), "value": 2},
            {"op": "add", "path": format!("{uri}:pet"), "value": {"n": 1}},
            {"op": "add", "path": format!("{uri}:pet.name"), "value": "Rex"},
            {"op": "add", "path": format!("{uri}:tags"), "value": ["a", "b"]},
            {"op": "add", "path": "urn:y:params:2.0:User:first", "value": "one"},
        ]),
    )
    .await;
    assert_eq!(
        user[uri],
        json!({"size": 2, "pet": {"n": 1, "name": "Rex"}, "tags": ["a", "b"]})
    );
    assert_eq!(user["urn:y:params:2.0:User"], json!({"first": "one"}));
    assert_eq!(
        user["schemas"],
        json!([urn::USER, uri, "urn:y:params:2.0:User"])
    );

    let user = patched(
        &api,
        &format!("/Users/{id}"),
        json!([{"op": "remove", "path": uri}]),
    )
    .await;
    assert_eq!(user.get(uri), None);
}

#[tokio::test]
async fn a_resent_primary_value_gives_way_to_the_new_one() {
    let api = acme();
    let id = api
        .user(
            "bjensen",
            json!({"emails": [{"value": "a", "type": "work", "primary": true}]}),
        )
        .await;
    let user = patched(
        &api,
        &format!("/Users/{id}"),
        json!([{"op": "add", "path": "emails", "value": [
            {"value": "a", "type": "work"}, {"value": "b", "type": "home", "primary": true}
        ]}]),
    )
    .await;
    assert_eq!(
        user["emails"],
        json!([
            {"value": "a", "type": "work", "primary": false}, {"value": "b", "type": "home", "primary": true}
        ])
    );
}

#[tokio::test]
async fn a_sub_attribute_can_be_set_on_an_unassigned_list() {
    let api = acme();
    for op in ["add", "replace"] {
        let id = api.user(op, json!({})).await;
        let user = patched(
            &api,
            &format!("/Users/{id}"),
            json!([{"op": op, "path": "phoneNumbers.type", "value": "work"}]),
        )
        .await;
        assert_eq!(user["phoneNumbers"], json!([{"type": "work"}]));
    }
}

#[tokio::test]
async fn an_attribute_cannot_be_repeated_in_one_value() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    for operation in [
        json!({"op": "add", "value": {"title": "a", "TITLE": "b"}}),
        json!({"op": "add", "path": "name", "value": {"givenName": "a", "givenname": "b"}}),
    ] {
        api.patch(&format!("/Users/{id}"), json!([operation]))
            .await
            .expect_error(400, Some("invalidSyntax"));
    }
}

#[tokio::test]
async fn the_work_caused_by_a_patch_is_bounded() {
    let api = Api::with_config(ServerConfig::new(BASE).max_work(20_000)).tenant("acme");
    let emails: Vec<Value> = (0..500)
        .map(|index| json!({"value": format!("u{index}")}))
        .collect();
    let id = api.user("bjensen", json!({"emails": emails})).await;
    let uri = format!("/Users/{id}");
    let filter = vec!["value eq \"z\""; 30].join(" or ");

    patched(
        &api,
        &uri,
        json!([{"op": "replace", "path": "emails[value pr].type", "value": "work"}]),
    )
    .await;
    for operations in [
        json!([{"op": "replace", "path": "emails[value pr].display", "value": "x".repeat(100)}]),
        json!([{"op": "remove", "path": format!("emails[{filter}]")}, {"op": "remove", "path": format!("emails[{filter}]")}]),
        Value::from(vec![
            json!({"op": "add", "path": "emails", "value": [{"value": "u0"}]});
            50
        ]),
    ] {
        api.patch(&uri, operations).await.expect_error(413, None);
    }
    let user = api.get(&uri).await.expect(200).body;
    assert_eq!(user["emails"][0], json!({"value": "u0", "type": "work"}));
}
