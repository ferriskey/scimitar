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

fn bulk(operations: Value) -> Value {
    json!({"schemas": [urn::BULK_REQUEST], "Operations": operations})
}

fn create(bulk_id: &str, name: &str) -> Value {
    json!({"method": "POST", "path": "/Users", "bulkId": bulk_id,
           "data": {"schemas": [urn::USER], "userName": name}})
}

fn create_group(bulk_id: &str, member: &str) -> Value {
    json!({"method": "POST", "path": "/Groups", "bulkId": bulk_id,
           "data": {"schemas": [urn::GROUP], "displayName": bulk_id, "members": [{"value": member}]}})
}

fn statuses(body: &Value) -> Vec<&str> {
    body["Operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["status"].as_str().unwrap())
        .collect()
}

fn created_id(operation: &Value) -> &str {
    operation["location"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
}

#[tokio::test]
async fn references_resolve_in_any_order() {
    let api = acme();
    for operations in [
        json!([
            create("qwerty", "Alice"),
            create_group("ytrewq", "bulkId:qwerty")
        ]),
        json!([
            create_group("forward", "bulkId:later"),
            create("later", "Bob")
        ]),
    ] {
        let reply = api
            .post("/Bulk", bulk(operations.clone()))
            .await
            .expect(200)
            .body;
        assert_eq!(reply["schemas"], json!([urn::BULK_RESPONSE]));
        assert_eq!(statuses(&reply), ["201", "201"]);
        let results = reply["Operations"].as_array().unwrap();
        let is_group = |o: &&Value| o["location"].as_str().unwrap().contains("/Groups/");
        let group = created_id(results.iter().find(is_group).unwrap());
        let user = created_id(results.iter().find(|o| !is_group(o)).unwrap());
        assert_eq!(results[0]["bulkId"], operations[0]["bulkId"]);
        assert!(results[0]["version"].is_string());
        let group = api.get(&format!("/Groups/{group}")).await.expect(200).body;
        assert_eq!(group["members"], json!([{"value": user}]));
    }
}

#[tokio::test]
async fn every_method_reports_its_own_status() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let other = api.user("jsmith", json!({})).await;
    let path = format!("/Users/{id}");
    let stale = "W/\"0\"";
    let reply = api.post("/Bulk", bulk(json!([
        {"method": "PUT", "path": path, "data": {"schemas": [urn::USER], "userName": "babs"}},
        {"method": "PATCH", "path": path, "data": {"Operations": [{"op": "add", "path": "title", "value": "Guide"}]}},
        {"method": "PUT", "path": path, "version": stale, "data": {"schemas": [urn::USER], "userName": "x"}},
        {"method": "DELETE", "path": format!("/Users/{other}")},
        {"method": "DELETE", "path": "/Users/missing"},
        {"method": "POST", "path": "/Users", "data": {"schemas": [urn::USER], "userName": "nobulkid"}},
        {"method": "POST", "path": "/Devices", "bulkId": "d", "data": {}},
        {"method": "DELETE", "path": "/Users"},
        create("dup", "BABS"),
    ]))).await.expect(200).body;

    assert_eq!(
        statuses(&reply),
        [
            "200", "200", "412", "204", "404", "400", "400", "400", "409"
        ]
    );
    let results = &reply["Operations"];
    assert_eq!(results[0]["location"], format!("{BASE}{path}"));
    assert_eq!(results[2]["location"], format!("{BASE}{path}"));
    assert_eq!(results[2]["response"]["schemas"], json!([urn::ERROR]));
    assert_eq!(results[3]["location"], format!("{BASE}/Users/{other}"));
    assert_eq!(results[8].get("location"), None);
    assert_eq!(results[8]["response"]["scimType"], "uniqueness");
    assert_eq!(api.get(&path).await.body["title"], "Guide");
}

#[tokio::test]
async fn processing_stops_at_fail_on_errors() {
    let api = acme();
    let mut request = bulk(json!([
        create("a", "a"),
        create("b", " "),
        create("c", "c")
    ]));
    let all = api.post("/Bulk", request.clone()).await.expect(200).body;
    assert_eq!(statuses(&all), ["201", "400", "201"]);

    request["Operations"][0]["data"]["userName"] = "d".into();
    request["Operations"][2]["data"]["userName"] = "e".into();
    request["failOnErrors"] = 1.into();
    let stopped = api.post("/Bulk", request).await.expect(200).body;
    assert_eq!(statuses(&stopped), ["201", "400"]);
    assert_eq!(api.get("/Users").await.body["totalResults"], 3);
}

#[tokio::test]
async fn unresolvable_references_are_reported() {
    let api = acme();
    let reply = api
        .post(
            "/Bulk",
            bulk(json!([
                create_group("a", "bulkId:b"),
                create_group("b", "bulkId:a"),
                create("broken", " "),
                create_group("c", "bulkId:broken"),
                {"method": "DELETE", "path": "/Users/bulkId:undeclared"},
            ])),
        )
        .await
        .expect(200)
        .body;
    assert_eq!(statuses(&reply), ["409", "409", "400", "409", "400"]);

    api.post("/Bulk", bulk(json!([create("a", "a"), create("a", "b")])))
        .await
        .expect_error(400, Some("invalidSyntax"));
}

#[tokio::test]
async fn a_created_resource_can_be_patched_by_reference() {
    let api = acme();
    let reply = api.post("/Bulk", bulk(json!([
        create("new", "alice"),
        {"method": "patch".to_uppercase(), "path": "/Users/bulkId:new",
         "data": {"schemas": [urn::PATCH_OP], "Operations": [{"op": "add", "path": "title", "value": "Boss"}]}},
    ]))).await.expect(200).body;
    assert_eq!(statuses(&reply), ["201", "200"]);
}

#[tokio::test]
async fn too_many_operations_are_refused() {
    let api = Api::with_config(ServerConfig::new(BASE).max_bulk_operations(1)).tenant("acme");
    let reply = api
        .post("/Bulk", bulk(json!([create("a", "a"), create("b", "b")])))
        .await
        .expect_error(413, None);
    assert!(
        reply.body["detail"]
            .as_str()
            .unwrap()
            .contains("maxOperations (1)")
    );
    assert_eq!(api.get("/Users").await.body["totalResults"], 0);
}

#[tokio::test]
async fn an_undeclared_reference_is_an_error_wherever_it_appears() {
    let api = acme();
    let reply = api
        .post("/Bulk", bulk(json!([create_group("a", "bulkId:nope")])))
        .await
        .expect(200)
        .body;
    assert_eq!(statuses(&reply), ["400"]);
    assert_eq!(api.get("/Groups").await.body["totalResults"], 0);
}

#[tokio::test]
async fn references_resolve_inside_a_patch_path() {
    let api = acme();
    let group = api.group("Tour Guides", &["keep"]).await;
    let path = format!("/Groups/{group}");
    let patch = |operation: Value| json!({"method": "PATCH", "path": path, "data": {"Operations": [operation]}});
    let reply = api
        .post(
            "/Bulk",
            bulk(json!([
                create("nu", "alice"),
                patch(json!({"op": "add", "path": "members", "value": [{"value": "bulkId:nu"}]})),
                patch(json!({"op": "remove", "path": "members[value eq \"bulkId:nu\"]"})),
            ])),
        )
        .await
        .expect(200)
        .body;
    assert_eq!(statuses(&reply), ["201", "204", "204"]);
    assert_eq!(
        api.get(&path).await.body["members"],
        json!([{"value": "keep"}])
    );
}

#[tokio::test]
async fn the_work_budget_covers_the_whole_request() {
    let api = Api::with_config(ServerConfig::new(BASE).max_work(2_000)).tenant("acme");
    let members: Vec<String> = (0..300).map(|index| format!("u{index}")).collect();
    let members: Vec<&str> = members.iter().map(String::as_str).collect();
    let group = api.group("Tour Guides", &members).await;
    let add = |index: usize| {
        json!({"method": "PATCH", "path": format!("/Groups/{group}"),
        "data": {"Operations": [{"op": "add", "path": "members", "value": [{"value": format!("n{index}")}]}]}})
    };
    let reply = api
        .post("/Bulk", bulk((0..5).map(add).collect()))
        .await
        .expect(200)
        .body;
    assert_eq!(statuses(&reply), ["204", "204", "204", "413", "413"]);
}

#[tokio::test]
async fn bulk_can_be_turned_off() {
    for (enabled, status) in [(true, 200), (false, 501)] {
        let api = Api::with_config(ServerConfig::new(BASE).bulk(enabled)).tenant("acme");
        let config = api.get("/ServiceProviderConfig").await.expect(200).body;
        assert_eq!(config["bulk"]["supported"], enabled);

        api.post("/Bulk", bulk(json!([create("a", "bjensen")])))
            .await
            .expect(status);
        let users = api.get("/Users").await.expect(200).body;
        assert_eq!(users["totalResults"], i32::from(enabled));
    }
}

#[tokio::test]
async fn a_disabled_bulk_endpoint_does_not_read_the_body() {
    let config = ServerConfig::new(BASE).bulk(false).max_payload_size(1);
    Api::with_config(config)
        .tenant("acme")
        .post("/Bulk", bulk(json!([])))
        .await
        .expect_error(501, None);
}
