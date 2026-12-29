#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use common::{Acme, Api, BASE, acme, names, query};
use scimitar_server::{InMemoryProvider, ServerConfig, UnknownAttributes, router};
use scimitar_types::{AttributeDefinition, Mutability, Returned, Schema, urn};
use serde_json::{Value, json};

#[tokio::test]
async fn create_assigns_identity_metadata_and_location() {
    let api = acme();
    let reply = api
        .post(
            "/Users",
            json!({
                "schemas": [urn::USER],
                "id": "chosen-by-client",
                "meta": {"resourceType": "Forged"},
                "groups": [{"value": "forged"}],
                "externalId": "bjensen",
                "USERNAME": "bjensen",
                "password": "t1meMa$heen",
            }),
        )
        .await
        .expect(201);

    let id = reply.id();
    let location = format!("{BASE}/Users/{id}");
    assert_ne!(id, "chosen-by-client");
    assert_eq!(reply.header("location"), location);
    assert_eq!(reply.header("content-type"), "application/scim+json");
    assert_eq!(reply.body["userName"], "bjensen");
    assert_eq!(reply.body["meta"]["location"], location);
    assert_eq!(reply.body["meta"]["resourceType"], "User");
    assert_eq!(reply.body["meta"]["version"], reply.header("etag"));
    assert_eq!(
        reply.body["meta"]["created"],
        reply.body["meta"]["lastModified"]
    );
    assert_eq!(reply.body.get("password"), None);
    assert_eq!(reply.body.get("groups"), None);
    assert_eq!(
        api.get(&format!("/Users/{id}")).await.expect(200).body,
        reply.body
    );
}

#[tokio::test]
async fn invalid_resources_are_refused() {
    let api = acme();
    let user = |extra: Value| {
        let mut body = json!({"schemas": [urn::USER], "userName": "bjensen"});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    };
    let password_path = format!("{}:password.x", urn::USER);
    for (body, scim_type) in [
        (
            user(json!({urn::ENTERPRISE_USER: {"departement": "Tours"}})),
            "invalidSyntax",
        ),
        (user(json!({password_path: "secret"})), "invalidSyntax"),
        (json!([]), "invalidSyntax"),
        (json!({"userName": "bjensen"}), "invalidSyntax"),
        (
            json!({"schemas": [urn::GROUP], "userName": "bjensen"}),
            "invalidSyntax",
        ),
        (
            json!({"schemas": urn::USER, "userName": "bjensen"}),
            "invalidSyntax",
        ),
        (json!({"schemas": [urn::USER]}), "invalidValue"),
        (
            json!({"schemas": [urn::USER], "userName": " "}),
            "invalidValue",
        ),
        (user(json!({"favouriteColour": "blue"})), "invalidSyntax"),
        (user(json!({"name": {"nick": "b"}})), "invalidSyntax"),
        (user(json!({"USERNAME": "twice"})), "invalidSyntax"),
        (user(json!({"active": "maybe"})), "invalidValue"),
        (user(json!({"title": 5})), "invalidValue"),
        (user(json!({"emails": {"value": "a@b.c"}})), "invalidValue"),
        (
            user(
                json!({"emails": [{"value": "a", "primary": true}, {"value": "b", "primary": true}]}),
            ),
            "invalidValue",
        ),
    ] {
        api.post("/Users", body)
            .await
            .expect_error(400, Some(scim_type));
    }
    let malformed = Request::post("/Users").body(Body::from("{")).unwrap();
    api.send(malformed)
        .await
        .expect_error(400, Some("invalidSyntax"));
    let xml = Request::post("/Users")
        .header("content-type", "application/xml")
        .body(Body::from("<user/>"))
        .unwrap();
    api.send(xml).await.expect_error(415, None);
    assert_eq!(api.get("/Users").await.body["totalResults"], 0);
}

#[tokio::test]
async fn unknown_attributes_can_be_ignored_by_configuration() {
    let config = ServerConfig::new(BASE).unknown_attributes(UnknownAttributes::Ignore);
    let api = Api::with_config(config).tenant("acme");
    let id = api
        .user("bjensen", json!({"favouriteColour": "blue"}))
        .await;
    let user = api.get(&format!("/Users/{id}")).await.expect(200);
    assert_eq!(user.body.get("favouriteColour"), None);
}

#[tokio::test]
async fn duplicate_user_names_conflict_until_the_user_is_deleted() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let duplicate = json!({"schemas": [urn::USER], "userName": "BJensen"});
    api.post("/Users", duplicate.clone())
        .await
        .expect_error(409, Some("uniqueness"));

    let other = api.user("jsmith", json!({})).await;
    api.put(&format!("/Users/{other}"), duplicate.clone())
        .await
        .expect_error(409, Some("uniqueness"));
    api.patch(
        &format!("/Users/{other}"),
        json!([{"op": "replace", "path": "userName", "value": "bjensen"}]),
    )
    .await
    .expect_error(409, Some("uniqueness"));

    let deleted = api.delete(&format!("/Users/{id}")).await.expect(204);
    assert_eq!(deleted.body, Value::Null);
    api.post("/Users", duplicate).await.expect(201);
}

#[tokio::test]
async fn deleted_resources_are_gone_everywhere() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let group = api.group("Tour Guides", &[&id]).await;
    let uri = format!("/Users/{id}");
    api.delete(&uri).await.expect(204);

    let missing = api.get(&uri).await.expect_error(404, None);
    assert_eq!(missing.body["detail"], format!("Resource {id} not found"));
    api.delete(&uri).await.expect_error(404, None);
    api.put(&uri, json!({"schemas": [urn::USER], "userName": "x"}))
        .await
        .expect_error(404, None);
    api.patch(&uri, json!([{"op": "remove", "path": "title"}]))
        .await
        .expect_error(404, None);
    let group = api.get(&format!("/Groups/{group}")).await.expect(200);
    assert_eq!(group.body.get("members"), None);
}

#[tokio::test]
async fn replace_clears_omitted_attributes_and_ignores_read_only_ones() {
    let api = acme();
    let id = api
        .user("bjensen", json!({"title": "Guide", "nickName": "Babs"}))
        .await;
    let uri = format!("/Users/{id}");
    let created = api.get(&uri).await.body["meta"]["created"].clone();

    let replaced = api
        .put(
            &uri,
            json!({"schemas": [urn::USER], "id": "other", "userName": "babs", "title": "Boss",
                   "nickName": null, "emails": []}),
        )
        .await
        .expect(200);

    assert_eq!(replaced.id(), id);
    assert_eq!(replaced.body["title"], "Boss");
    assert_eq!(replaced.body.get("nickName"), None);
    assert_eq!(replaced.body["meta"]["created"], created);
}

#[tokio::test]
async fn if_match_guards_every_write() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let uri = format!("/Users/{id}");
    let stale = api.get(&uri).await.header("etag").to_owned();
    let body = json!({"schemas": [urn::USER], "userName": "bjensen", "title": "Guide"});
    let patch = json!({"schemas": [urn::PATCH_OP],
                       "Operations": [{"op": "add", "path": "title", "value": "Boss"}]});

    let fresh = api
        .call(
            Method::PUT,
            &uri,
            &[("if-match", &stale)],
            Some(body.clone()),
        )
        .await
        .expect(200)
        .header("etag")
        .to_owned();
    assert_ne!(fresh, stale);

    let if_stale = [("if-match", stale.as_str())];
    api.call(Method::PUT, &uri, &if_stale, Some(body))
        .await
        .expect_error(412, None);
    api.call(Method::PATCH, &uri, &if_stale, Some(patch.clone()))
        .await
        .expect_error(412, None);
    api.call(Method::DELETE, &uri, &if_stale, None)
        .await
        .expect_error(412, None);
    api.call(Method::DELETE, &uri, &[("if-match", "nonsense")], None)
        .await
        .expect_error(400, Some("invalidValue"));

    let either = format!("{stale}, {fresh}");
    api.call(Method::PATCH, &uri, &[("if-match", &either)], Some(patch))
        .await
        .expect(200);
    api.call(Method::DELETE, &uri, &[("if-match", "*")], None)
        .await
        .expect(204);
}

#[tokio::test]
async fn if_none_match_avoids_an_unchanged_body() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let uri = format!("/Users/{id}?attributes=displayName");
    let version = api.get(&uri).await.expect(200).header("etag").to_owned();

    let unchanged = api
        .call(Method::GET, &uri, &[("if-none-match", &version)], None)
        .await
        .expect(304);
    assert_eq!(unchanged.body, Value::Null);
    assert_eq!(unchanged.header("etag"), version);
    api.call(Method::GET, &uri, &[("if-none-match", "W/\"other\"")], None)
        .await
        .expect(200);
}

#[tokio::test]
async fn projections_keep_the_minimum_set() {
    let api = acme();
    let id = api
        .user(
            "bjensen",
            json!({"title": "Guide", "name": {"givenName": "Barbara", "familyName": "Jensen"},
                   "emails": [{"value": "a@b.c", "type": "work"}],
                   urn::ENTERPRISE_USER: {"department": "Tours", "division": "Parks"}}),
        )
        .await;
    let project = async |parameters: &str| {
        let mut body = api
            .get(&format!("/Users/{id}?{parameters}"))
            .await
            .expect(200)
            .body;
        assert_eq!(body["id"], id);
        assert!(body["schemas"].is_array());
        let members = body.as_object_mut().unwrap();
        members.remove("id");
        members.remove("schemas");
        body
    };

    assert_eq!(
        project("attributes=USERNAME").await,
        json!({"userName": "bjensen"})
    );
    assert_eq!(
        project("attributes=name.givenName,%20emails.value").await,
        json!({"name": {"givenName": "Barbara"}, "emails": [{"value": "a@b.c"}]})
    );
    assert_eq!(
        project(&format!("attributes={}:department", urn::ENTERPRISE_USER)).await,
        json!({urn::ENTERPRISE_USER: {"department": "Tours"}})
    );
    assert_eq!(
        project(&format!("attributes={}", urn::ENTERPRISE_USER)).await,
        json!({urn::ENTERPRISE_USER: {"department": "Tours", "division": "Parks"}})
    );
    assert_eq!(project("attributes=password,unknown").await, json!({}));

    let excluded = project(&format!(
        "excludedAttributes=id,meta,emails,name.familyName,{}:division",
        urn::ENTERPRISE_USER
    ))
    .await;
    assert_eq!(
        excluded,
        json!({"userName": "bjensen", "title": "Guide", "name": {"givenName": "Barbara"},
               urn::ENTERPRISE_USER: {"department": "Tours"}})
    );
    api.get("/Users?attributes=a&excludedAttributes=b")
        .await
        .expect_error(400, Some("invalidValue"));
}

#[tokio::test]
async fn lists_are_filtered_sorted_and_paginated() {
    let api = acme();
    for (name, title) in [
        ("dan", Some("b")),
        ("Bob", Some("C")),
        ("alice", None),
        ("Carl", Some("A")),
    ] {
        api.user(name, json!({"title": title, "active": title.is_some()}))
            .await;
    }
    let list = async |parameters: &str| {
        api.get(&format!("/Users?{parameters}"))
            .await
            .expect(200)
            .body
    };

    assert_eq!(
        names(&list("sortBy=userName").await, "userName"),
        ["alice", "Bob", "Carl", "dan"]
    );
    assert_eq!(
        names(&list("sortBy=title&sortOrder=ascending").await, "userName"),
        ["Carl", "dan", "Bob", "alice"]
    );
    assert_eq!(
        names(&list("sortBy=title&sortOrder=descending").await, "userName"),
        ["alice", "Bob", "dan", "Carl"]
    );

    let page = list("sortBy=userName&startIndex=2&count=2").await;
    assert_eq!(page["schemas"], json!([urn::LIST_RESPONSE]));
    assert_eq!(names(&page, "userName"), ["Bob", "Carl"]);
    assert_eq!(
        (
            &page["totalResults"],
            &page["startIndex"],
            &page["itemsPerPage"]
        ),
        (&json!(4), &json!(2), &json!(2))
    );

    let clamped = list("startIndex=-3&count=-1").await;
    assert_eq!(
        (
            &clamped["totalResults"],
            &clamped["startIndex"],
            &clamped["Resources"]
        ),
        (&json!(4), &json!(1), &json!([]))
    );
    assert_eq!(list("startIndex=99").await["Resources"], json!([]));

    let filter = query(r#"active eq true and not (userName sw "C")"#);
    assert_eq!(
        names(
            &list(&format!("filter={filter}&sortBy=userName")).await,
            "userName"
        ),
        ["Bob", "dan"]
    );
    assert_eq!(list("unsupported=1").await["totalResults"], 4);
}

#[tokio::test]
async fn unusable_queries_are_refused() {
    let api = acme();
    api.user("bjensen", json!({"password": "secret"})).await;
    for filter in [
        "userName",
        r#"userName regex "a""#,
        r#"favouriteColour eq "blue""#,
        r#"password sw "s""#,
        "password pr",
        "meta.location pr",
        r#"active gt "a""#,
        "userName eq 5",
        r#"meta.created gt "yesterday""#,
        r#"name eq "Barbara""#,
        r#"emails[colour eq "blue"]"#,
        r#"userName[value eq "a"]"#,
        "x509Certificates.value gt \"a\"",
    ] {
        api.get(&format!("/Users?filter={}", query(filter)))
            .await
            .expect_error(400, Some("invalidFilter"));
    }
    for parameters in [
        "count=ten",
        "startIndex=1.5",
        "sortBy=password",
        "sortBy=name",
        "sortBy=a%20b",
        "sortBy=userName&sortOrder=random",
        "attributes=a%5Bb",
    ] {
        api.get(&format!("/Users?{parameters}"))
            .await
            .expect_error(400, Some("invalidValue"));
    }
}

#[tokio::test]
async fn the_page_size_is_capped() {
    let api = Api::with_config(ServerConfig::new(BASE).max_results(2)).tenant("acme");
    for name in ["a", "b", "c"] {
        api.user(name, json!({})).await;
    }
    for parameters in ["", "?count=100"] {
        let page = api
            .get(&format!("/Users{parameters}"))
            .await
            .expect(200)
            .body;
        assert_eq!(
            (&page["totalResults"], &page["itemsPerPage"]),
            (&json!(3), &json!(2))
        );
    }
}

#[tokio::test]
async fn search_by_post_covers_one_type_or_all() {
    let api = acme();
    let smith = api
        .user("jsmith", json!({"displayName": "Smith, James"}))
        .await;
    api.user("bjensen", json!({"displayName": "Jensen, Barbara"}))
        .await;
    api.group("Smith Family", &[&smith]).await;
    api.group("Tour Guides", &[]).await;
    let search = |extra: Value| {
        let mut body = json!({"schemas": [urn::SEARCH_REQUEST]});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    };
    let smiths = search(
        json!({"attributes": ["displayName", "userName"], "filter": "displayName sw \"smith\"", "startIndex": 1, "count": 10}),
    );

    let users = api
        .post("/Users/.search", smiths.clone())
        .await
        .expect(200)
        .body;
    assert_eq!(names(&users, "displayName"), ["Smith, James"]);
    let all = api.post("/.search", smiths).await.expect(200).body;
    assert_eq!(names(&all, "displayName"), ["Smith, James", "Smith Family"]);
    assert_eq!(all["totalResults"], 2);

    let groups = api
        .post(
            "/.search",
            search(json!({"filter": "meta.resourceType eq \"Group\""})),
        )
        .await
        .expect(200)
        .body;
    assert_eq!(
        names(&groups, "displayName"),
        ["Smith Family", "Tour Guides"]
    );
    let with_user_name = api
        .post(
            "/.search",
            search(json!({"filter": "userName pr or members pr"})),
        )
        .await
        .expect(200)
        .body;
    assert_eq!(
        names(&with_user_name, "displayName"),
        ["Smith, James", "Jensen, Barbara", "Smith Family"]
    );
    let nobody = api
        .post("/.search", search(json!({"filter": "colour eq \"blue\""})))
        .await
        .expect(200)
        .body;
    assert_eq!(nobody["totalResults"], 0);

    let mut seen = Vec::new();
    for start in 1..=5 {
        let page = api
            .post("/.search", search(json!({"startIndex": start, "count": 1})))
            .await
            .expect(200)
            .body;
        assert_eq!(page["totalResults"], 4);
        seen.extend(names(&page, "displayName").into_iter().map(str::to_owned));
    }
    assert_eq!(
        seen,
        [
            "Smith, James",
            "Jensen, Barbara",
            "Smith Family",
            "Tour Guides"
        ]
    );

    api.post("/.search", search(json!({"sortBy": "displayName"})))
        .await
        .expect_error(501, None);
    api.post("/Users/.search", json!({"filter": "title pr"}))
        .await
        .expect_error(400, Some("invalidSyntax"));
}

#[tokio::test]
async fn tenants_are_isolated() {
    let shared = Api::new();
    let (acme, globex) = (shared.tenant("acme"), shared.tenant("globex"));
    let id = acme.user("bjensen", json!({})).await;

    globex
        .get(&format!("/Users/{id}"))
        .await
        .expect_error(404, None);
    assert_eq!(
        globex.get("/Users").await.expect(200).body["totalResults"],
        0
    );
    globex
        .delete(&format!("/Users/{id}"))
        .await
        .expect_error(404, None);
    globex.user("bjensen", json!({})).await;
    acme.get(&format!("/Users/{id}")).await.expect(200);
}

#[tokio::test]
async fn a_missing_context_fails_closed() {
    let api = Api::unauthenticated(router(
        InMemoryProvider::<Acme>::default(),
        ServerConfig::new(BASE),
    ));
    api.get("/Users").await.expect_error(500, None);
    api.post("/Users", json!({})).await.expect_error(500, None);
    api.post("/Bulk", json!({})).await.expect_error(500, None);
    api.get("/ServiceProviderConfig").await.expect(200);
}

#[tokio::test]
async fn unknown_endpoints_and_methods_return_scim_errors() {
    let api = acme();
    api.get("/Devices").await.expect_error(404, None);
    api.call(Method::PUT, "/Users", &[], None)
        .await
        .expect_error(405, None);
    api.get("/Me").await.expect_error(501, None);
}

#[tokio::test]
async fn the_router_can_be_nested_under_path_parameters() {
    let schema = format!("/Schemas/{}", urn::USER);
    for (mount, base) in [
        (
            "/realms/{realm}/organizations/{org}/scim",
            "/realms/a/organizations/42/scim",
        ),
        ("/organizations/{id}/scim", "/organizations/42/scim"),
    ] {
        let api = Api::unauthenticated(Router::new().nest(mount, acme().router()));
        for (endpoint, body, attribute) in [
            (
                "/Users",
                json!({"schemas": [urn::USER], "userName": "before"}),
                "userName",
            ),
            (
                "/Groups",
                json!({"schemas": [urn::GROUP], "displayName": "before"}),
                "displayName",
            ),
        ] {
            let id = api
                .post(&format!("{base}{endpoint}"), body.clone())
                .await
                .expect(201)
                .id();
            let uri = format!("{base}{endpoint}/{id}");
            assert_eq!(api.get(&uri).await.expect(200).id(), id);

            let mut replacement = body;
            replacement[attribute] = json!("replaced");
            api.put(&uri, replacement).await.expect(200);
            assert_eq!(api.get(&uri).await.expect(200).body[attribute], "replaced");

            let operations = json!([{"op": "replace", "path": attribute, "value": "patched"}]);
            let status = api.patch(&uri, operations).await.status;
            assert!(status.is_success(), "{status}");
            assert_eq!(api.get(&uri).await.expect(200).body[attribute], "patched");

            api.delete(&uri).await.expect(204);
            api.get(&uri).await.expect_error(404, None);
        }

        let reply = api.get(&format!("{base}{schema}")).await.expect(200);
        assert_eq!(reply.id(), urn::USER);
        let reply = api.get(&format!("{base}/ResourceTypes/Group")).await;
        assert_eq!(reply.expect(200).body["name"], "Group");
    }
}

#[tokio::test]
async fn oversized_bodies_are_refused() {
    let api = Api::with_config(ServerConfig::new(BASE).max_payload_size(64)).tenant("acme");
    let body = json!({"schemas": [urn::USER], "userName": "a".repeat(64)});
    let error = api.post("/Users", body).await.expect_error(413, None);
    assert!(
        error.body["detail"]
            .as_str()
            .unwrap()
            .contains("maxPayloadSize (64)")
    );
}

fn badge_schema() -> Schema {
    Schema::new(
        "urn:example:params:scim:schemas:extension:badge:2.0:User",
        "Badge",
        "Badge",
        vec![
            AttributeDefinition::string("number", "Badge number")
                .required()
                .case_exact()
                .mutability(Mutability::Immutable),
            AttributeDefinition::string("pin", "PIN").returned(Returned::Request),
        ],
    )
}

#[tokio::test]
async fn discovery_describes_the_configured_service() {
    let config = ServerConfig::new(BASE)
        .max_results(50)
        .extend_users(badge_schema(), true)
        .unwrap();
    let api = Api::with_config(config).tenant("acme");

    let service = api.get("/ServiceProviderConfig").await.expect(200).body;
    assert_eq!(service["schemas"], json!([urn::SERVICE_PROVIDER_CONFIG]));
    assert_eq!(
        service["filter"],
        json!({"supported": true, "maxResults": 50})
    );
    assert_eq!(
        service["authenticationSchemes"][0]["type"],
        "oauthbearertoken"
    );

    let types = api.get("/ResourceTypes").await.expect(200).body;
    assert_eq!(names(&types, "endpoint"), ["/Users", "/Groups"]);
    let user = api.get("/ResourceTypes/User").await.expect(200).body;
    assert_eq!(
        user["schemaExtensions"],
        json!([
            {"schema": urn::ENTERPRISE_USER, "required": false},
            {"schema": badge_schema().id, "required": true},
        ])
    );
    assert_eq!(
        user["meta"]["location"],
        format!("{BASE}/ResourceTypes/User")
    );

    let schemas = api.get("/Schemas").await.expect(200).body;
    assert_eq!(
        names(&schemas, "id"),
        [
            urn::USER,
            urn::ENTERPRISE_USER,
            &badge_schema().id,
            urn::GROUP
        ]
    );
    let schema = api
        .get(&format!("/Schemas/{}", urn::USER))
        .await
        .expect(200)
        .body;
    assert_eq!(schema["schemas"], json!([urn::SCHEMA]));
    assert_eq!(schema["attributes"][0]["name"], "userName");

    api.get("/Schemas/urn:unknown")
        .await
        .expect_error(404, None);
    api.get("/ResourceTypes/Device")
        .await
        .expect_error(404, None);
    for endpoint in ["/Schemas", "/ResourceTypes", "/ServiceProviderConfig"] {
        api.get(&format!("{endpoint}?filter=id%20pr"))
            .await
            .expect_error(403, None);
    }
}

#[tokio::test]
async fn custom_extensions_follow_their_schema() {
    let uri = badge_schema().id;
    let config = ServerConfig::new(BASE)
        .extend_users(badge_schema(), true)
        .unwrap();
    let api = Api::with_config(config).tenant("acme");
    let user =
        |badge: Value| json!({"schemas": [urn::USER, uri], "userName": "bjensen", &*uri: badge});

    api.post("/Users", json!({"schemas": [urn::USER], "userName": "x"}))
        .await
        .expect_error(400, Some("invalidValue"));
    api.post("/Users", user(json!({"pin": "1"})))
        .await
        .expect_error(400, Some("invalidValue"));
    let created = api
        .post("/Users", user(json!({"number": "A1", "pin": "1234"})))
        .await
        .expect(201);
    assert_eq!(created.body[&uri], json!({"number": "A1"}));

    let path = format!("/Users/{}", created.id());
    let asked = api
        .get(&format!("{path}?attributes={uri}:pin"))
        .await
        .expect(200)
        .body;
    assert_eq!(asked[&uri], json!({"pin": "1234"}));

    let changed = api.put(&path, user(json!({"number": "B2"}))).await;
    changed.expect_error(400, Some("mutability"));
    api.put(&path, user(json!({"number": "A1"})))
        .await
        .expect(200);
    api.patch(
        &path,
        json!([{"op": "replace", "path": format!("{uri}:number"), "value": "B2"}]),
    )
    .await
    .expect_error(400, Some("mutability"));
    api.patch(&path, json!([{"op": "remove", "path": uri}]))
        .await
        .expect_error(400, Some("mutability"));

    let found = api
        .get(&format!(
            "/Users?filter={}",
            query(&format!("{uri}:number eq \"a1\""))
        ))
        .await
        .expect(200);
    assert_eq!(found.body["totalResults"], 0);
    let found = api
        .get(&format!(
            "/Users?filter={}",
            query(&format!("{uri}:number eq \"A1\""))
        ))
        .await
        .expect(200);
    assert_eq!(found.body["totalResults"], 1);
}

#[tokio::test]
async fn unregistered_extensions_are_preserved() {
    let api = acme();
    let uri = "urn:example:params:scim:schemas:extension:shoes:2.0:User";
    let id = api.user("bjensen", json!({uri: {"size": 42}})).await;
    let user = api.get(&format!("/Users/{id}")).await.expect(200).body;
    assert_eq!(user[uri], json!({"size": 42}));
    assert_eq!(user["schemas"], json!([urn::USER, uri]));
}

#[tokio::test]
async fn users_expose_their_direct_groups() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let group = api.group("Tour Guides", &[&id]).await;
    let user = api.get(&format!("/Users/{id}")).await.expect(200).body;
    assert_eq!(
        user["groups"],
        json!([{"value": group, "display": "Tour Guides", "type": "direct"}])
    );
    let filter = query(&format!("groups.value eq \"{group}\""));
    assert_eq!(
        api.get(&format!("/Users?filter={filter}")).await.body["totalResults"],
        1
    );
}

#[tokio::test]
async fn the_version_of_a_user_follows_its_groups() {
    let api = acme();
    let id = api.user("bjensen", json!({})).await;
    let uri = format!("/Users/{id}");
    let group = format!("/Groups/{}", api.group("Tour Guides", &[]).await);
    let member = json!([{"value": id}]);
    for (operation, expected) in [
        (
            json!({"op": "add", "path": "members", "value": member}),
            json!("Tour Guides"),
        ),
        (
            json!({"op": "replace", "path": "displayName", "value": "Guides"}),
            json!("Guides"),
        ),
        (json!({"op": "remove", "path": "members"}), Value::Null),
    ] {
        let known = api.get(&uri).await.header("etag").to_owned();
        api.patch(&group, json!([operation])).await.expect(204);
        let user = api
            .call(Method::GET, &uri, &[("if-none-match", &known)], None)
            .await
            .expect(200);
        assert_eq!(user.body["groups"][0]["display"], expected);
    }
}

#[tokio::test]
async fn the_work_caused_by_a_filter_is_bounded() {
    let api = Api::with_config(ServerConfig::new(BASE).max_work(1_000)).tenant("acme");
    let emails: Vec<Value> = (0..100)
        .map(|index| json!({"value": format!("u{index}")}))
        .collect();
    api.user("bjensen", json!({"emails": emails})).await;
    let terms = |count| {
        query(&format!(
            "emails[{}]",
            vec!["value eq \"z\""; count].join(" or ")
        ))
    };
    api.get(&format!("/Users?filter={}", terms(2)))
        .await
        .expect(200);
    api.get(&format!("/Users?filter={}", terms(20)))
        .await
        .expect_error(413, None);
    api.get(&format!("/Users?filter={}", terms(300)))
        .await
        .expect_error(400, Some("invalidFilter"));
}
