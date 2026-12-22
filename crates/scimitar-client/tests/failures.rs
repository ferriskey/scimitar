#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use std::error::Error as StdError;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{Answer, Service, quick};
use scimitar_client::{BearerToken, Error, InvalidConfig, RetryPolicy, ScimClient, TokenProvider};
use scimitar_types::{
    BulkRequest, BulkRequestSchema, Group, PatchOperation, PatchRequest, SearchRequest, User, urn,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;

fn stored(id: &str) -> Value {
    json!({"schemas": [urn::USER], "id": id, "userName": "ada"})
}

fn list(start: usize, total: usize, ids: &[&str]) -> Value {
    json!({
        "schemas": [urn::LIST_RESPONSE],
        "totalResults": total,
        "startIndex": start,
        "itemsPerPage": ids.len(),
        "Resources": ids.iter().map(|id| stored(id)).collect::<Vec<_>>(),
    })
}

fn deactivate() -> PatchRequest {
    PatchRequest::new(vec![PatchOperation::replace("active", json!(false))])
}

fn status(error: &Error) -> u16 {
    error.status().unwrap().as_u16()
}

#[tokio::test]
async fn requests_carry_the_scim_headers() {
    let service = Service::answering([Answer::new(200).json(&stored("1"))]).await;
    let version = "W/\"7\"".parse().unwrap();
    service
        .client()
        .replace("1", &User::new("ada"), Some(&version))
        .await
        .unwrap();
    let request = &service.requests()[0];
    assert_eq!(request.method, "PUT");
    assert_eq!(request.uri, "/Users/1");
    assert_eq!(request.header("authorization"), Some("Bearer static"));
    assert_eq!(
        request.header("content-type"),
        Some("application/scim+json")
    );
    assert_eq!(request.header("if-match"), Some("W/\"7\""));
    assert!(
        request
            .header("accept")
            .unwrap()
            .starts_with("application/scim+json")
    );
    assert_eq!(request.body["userName"], "ada");
}

#[tokio::test]
async fn a_refused_request_is_sent_again() {
    let refusals = [
        Answer::new(429),
        Answer::new(429).header("retry-after", "0"),
    ];
    for refusal in refusals {
        let created = Answer::new(201).json(&stored("1"));
        let service = Service::answering([refusal.clone(), refusal, created]).await;
        let saved = service.client().create(&User::new("ada")).await.unwrap();
        assert_eq!(saved.id, "1");
        assert_eq!(service.count(), 3);
    }
}

#[tokio::test]
async fn a_write_with_an_unknown_outcome_is_not_repeated() {
    for code in [502, 503, 504] {
        let failure = || Answer::new(code).header("retry-after", "0");
        let service = Service::answering([failure(), Answer::new(200)]).await;
        let error = service
            .client()
            .create(&User::new("ada"))
            .await
            .unwrap_err();
        assert_eq!(status(&error), code);
        assert_eq!(service.count(), 1);

        let service = Service::answering([failure(), Answer::new(200)]).await;
        let error = service
            .client()
            .patch::<User>("1", &deactivate(), None)
            .await
            .unwrap_err();
        assert_eq!(status(&error), code);
        assert_eq!(service.count(), 1);

        let service = Service::answering([failure(), Answer::new(200)]).await;
        let request = BulkRequest {
            schemas: BulkRequestSchema,
            fail_on_errors: None,
            operations: Vec::new(),
        };
        let error = service.client().bulk(&request).await.unwrap_err();
        assert_eq!(status(&error), code);
        assert_eq!(service.count(), 1);
    }
}

#[tokio::test]
async fn an_idempotent_request_survives_an_unknown_outcome() {
    let ok = || Answer::new(200).json(&stored("1"));
    let service = Service::answering([
        Answer::new(502),
        ok(),
        Answer::new(503),
        ok(),
        Answer::new(504),
        Answer::new(200).json(&list(1, 0, &[])),
    ])
    .await;
    let client = service.client();
    client.get::<User>("1").await.unwrap();
    client.replace("1", &User::new("ada"), None).await.unwrap();
    client
        .search::<User>(&SearchRequest::default())
        .await
        .unwrap();
    assert_eq!(service.count(), 6);
}

#[tokio::test]
async fn a_deletion_that_went_through_unseen_is_a_success() {
    let service = Service::answering([Answer::new(504), Answer::new(404)]).await;
    service.client().delete::<User>("1", None).await.unwrap();
    assert_eq!(service.count(), 2);

    let service = Service::answering([Answer::new(429), Answer::new(404)]).await;
    let error = service
        .client()
        .delete::<User>("1", None)
        .await
        .unwrap_err();
    assert_eq!(status(&error), 404);
}

#[tokio::test]
async fn retries_stop() {
    let service = Service::answering(vec![Answer::new(429); 9]).await;
    let error = service.client().get::<User>("1").await.unwrap_err();
    assert_eq!(status(&error), 429);
    assert_eq!(service.count(), 3);

    let service = Service::answering(vec![Answer::new(429); 9]).await;
    let client = service
        .builder()
        .retry(RetryPolicy::none())
        .build()
        .unwrap();
    client.get::<User>("1").await.unwrap_err();
    assert_eq!(service.count(), 1);

    let service = Service::answering([Answer::new(429).header("retry-after", "3600")]).await;
    let error = service.client().get::<User>("1").await.unwrap_err();
    assert_eq!(
        error.service().unwrap().retry_after,
        Some(Duration::from_secs(3600))
    );
    assert_eq!(service.count(), 1);

    let service = Service::answering(vec![Answer::new(500); 9]).await;
    service.client().get::<User>("1").await.unwrap_err();
    assert_eq!(service.count(), 1);
}

#[tokio::test]
async fn a_timeout_is_an_unknown_outcome() {
    let slow = || Answer::new(200).after(Duration::from_secs(20));
    let service = Service::answering([slow(), slow(), Answer::new(200).json(&stored("1"))]).await;
    let client = service
        .builder()
        .timeout(Duration::from_millis(200))
        .build()
        .unwrap();
    let error = client.create(&User::new("ada")).await.unwrap_err();
    assert!(matches!(&error, Error::Transport(cause) if cause.is_timeout()));
    assert_eq!(service.count(), 1);
    client.get::<User>("1").await.unwrap();
    assert_eq!(service.count(), 3);
}

#[tokio::test]
async fn a_transport_error_does_not_show_the_filter() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = quick(&url, BearerToken::new("s3cret").unwrap())
        .build()
        .unwrap();
    let error = client
        .find_by::<User>("userName", "bjensen")
        .await
        .unwrap_err();
    assert!(matches!(&error, Error::Transport(cause) if cause.is_connect()));
    let mut shown = format!("{error:?} {error}");
    let mut source = error.source();
    while let Some(cause) = source {
        shown.push_str(&cause.to_string());
        source = cause.source();
    }
    assert!(!shown.contains("bjensen"), "{shown}");
    assert!(!format!("{client:?}").contains("s3cret"));
}

struct Rotating {
    issued: AtomicUsize,
    limit: usize,
}

impl TokenProvider for Rotating {
    type Error = io::Error;

    async fn token(&self, rejected: Option<&BearerToken>) -> Result<BearerToken, io::Error> {
        if rejected.is_some() {
            self.issued.fetch_add(1, Ordering::SeqCst);
        }
        let issued = self.issued.load(Ordering::SeqCst);
        if issued > self.limit {
            return Err(io::Error::other("revoked"));
        }
        BearerToken::new(format!("token-{issued}")).map_err(io::Error::other)
    }
}

fn rotating(service: &Service, limit: usize) -> ScimClient<Rotating> {
    let tokens = Rotating {
        issued: AtomicUsize::new(0),
        limit,
    };
    quick(&service.url, tokens).build().unwrap()
}

#[tokio::test]
async fn a_rejected_token_is_renewed_once() {
    let service = Service::answering([Answer::new(401), Answer::new(201).json(&stored("1"))]).await;
    rotating(&service, 9)
        .create(&User::new("ada"))
        .await
        .unwrap();
    let requests = service.requests();
    let used: Vec<_> = requests
        .iter()
        .map(|request| request.header("authorization").unwrap())
        .collect();
    assert_eq!(used, ["Bearer token-0", "Bearer token-1"]);

    let service = Service::answering(vec![Answer::new(401); 9]).await;
    let error = rotating(&service, 9).get::<User>("1").await.unwrap_err();
    assert_eq!(status(&error), 401);
    assert_eq!(service.count(), 2);

    let service = Service::answering(vec![Answer::new(401); 9]).await;
    let error = rotating(&service, 0).get::<User>("1").await.unwrap_err();
    assert!(matches!(error, Error::Token(_)));

    let service = Service::answering(vec![Answer::new(401); 9]).await;
    service.client().get::<User>("1").await.unwrap_err();
    assert_eq!(service.count(), 1);
}

#[tokio::test]
async fn a_redirect_never_leaves_the_origin() {
    let elsewhere = Service::answering([Answer::new(201).json(&stored("1"))]).await;
    let away = format!("{}/Users", elsewhere.url);
    let service = Service::answering([
        Answer::new(307).header("location", &away),
        Answer::new(302).header("location", "/v2/Users"),
        Answer::new(307).header("location", "/v2/Users"),
        Answer::new(201).json(&stored("2")),
    ])
    .await;
    let client = service.client();
    for expected in [307, 302] {
        let error = client.create(&User::new("ada")).await.unwrap_err();
        assert_eq!(status(&error), expected);
    }
    assert_eq!(elsewhere.count(), 0);

    assert_eq!(client.create(&User::new("ada")).await.unwrap().id, "2");
    let requests = service.requests();
    let last = requests.last().unwrap();
    assert_eq!(
        (last.method.as_str(), last.uri.as_str()),
        ("POST", "/v2/Users")
    );
    assert_eq!(last.header("authorization"), Some("Bearer static"));
    assert_eq!(last.body["userName"], "ada");
}

#[tokio::test]
async fn a_creation_keeps_its_id_when_the_body_is_unusable() {
    let service = Service::answering([
        Answer::new(201).json(&json!({"id": "1"})),
        Answer::new(201).header("location", "https://example.com/Users/a%20b"),
    ])
    .await;
    let client = service.client();
    let saved = client.create(&User::new("ada")).await.unwrap();
    assert_eq!(saved.id, "1");
    assert!(matches!(saved.resource(), Err(Error::Decode(_))));
    let saved = client.create(&User::new("ada")).await.unwrap();
    assert_eq!(saved.id, "a b");
    assert!(saved.resource().unwrap().is_none());
    for location in [
        "https://example.com/Users",
        "https://example.com",
        "/Groups/1",
    ] {
        let service = Service::answering([Answer::new(201).header("location", location)]).await;
        let error = service
            .client()
            .create(&User::new("ada"))
            .await
            .unwrap_err();
        assert!(matches!(error, Error::MissingId), "{location}");
    }
}

#[tokio::test]
async fn an_oversized_body_does_not_undo_a_write() {
    let large = || Answer::new(200).body(" ".repeat(1001));
    let service = Service::answering([
        large()
            .header("location", "/Users/1")
            .header("etag", "W/\"4\""),
        large(),
        large(),
        large(),
    ])
    .await;
    let client = service.builder().max_response_size(1000).build().unwrap();
    let saved = client.create(&User::new("ada")).await.unwrap();
    assert_eq!(saved.id, "1");
    assert_eq!(saved.version, Some("W/\"4\"".parse().unwrap()));
    client.replace("1", &User::new("ada"), None).await.unwrap();
    client
        .patch::<User>("1", &deactivate(), None)
        .await
        .unwrap();
    client.delete::<User>("1", None).await.unwrap();
    assert_eq!(service.count(), 4);
}

#[tokio::test]
async fn the_version_comes_from_the_header_or_the_body() {
    let mut versioned = stored("1");
    versioned["meta"] = json!({"version": "W/\"7\""});
    let service = Service::answering([
        Answer::new(200)
            .json(&stored("1"))
            .header("etag", "W/\"7\""),
        Answer::new(200).json(&versioned).header("etag", "7"),
        Answer::new(200)
            .json(&stored("1"))
            .header("etag", "W/\"7\""),
        Answer::new(200).json(&versioned).header("etag", "7"),
    ])
    .await;
    let client = service.client();
    let expected = Some("W/\"7\"".parse().unwrap());
    for _ in 0..2 {
        let user: User = client.get("1").await.unwrap();
        assert_eq!(user.meta.unwrap().version, expected);
    }
    for _ in 0..2 {
        let saved = client.replace("1", &User::new("ada"), None).await.unwrap();
        assert_eq!(saved.version, expected);
        let user = saved.resource().unwrap().unwrap();
        assert_eq!(user.meta.unwrap().version, expected);
    }
}

#[tokio::test]
async fn a_decoding_error_hides_the_value() {
    let mut user = stored("1");
    user["emails"] = json!("bjensen@example.com");
    let service = Service::answering([Answer::new(200).json(&user)]).await;
    let error = service.client().get::<User>("1").await.unwrap_err();
    let Error::Decode(decoding) = &error else {
        panic!("{error:?}");
    };
    assert!(decoding.cause().to_string().contains("bjensen"));
    assert!(error.source().is_none());
    assert!(!format!("{error:?} {error}").contains("bjensen"));
}

#[tokio::test]
async fn responses_are_bounded() {
    let service = Service::answering([
        Answer::new(200).body(" ".repeat(1001)),
        Answer::new(400).body(format!(r#"{{"detail": "{}"}}"#, "x".repeat(70_000))),
    ])
    .await;
    let client = service.builder().max_response_size(1000).build().unwrap();
    let error = client.get::<User>("1").await.unwrap_err();
    assert!(matches!(error, Error::ResponseTooLarge(1000)));
    let error = client.get::<User>("1").await.unwrap_err();
    assert_eq!(error.service().unwrap().detail, None);
}

#[tokio::test]
async fn pages_follow_what_the_service_returned() {
    let service = Service::answering([
        Answer::new(200).json(&list(1, 5, &["1", "2"])),
        Answer::new(200).json(&list(3, 5, &["3"])),
        Answer::new(200).json(&list(4, 5, &[])),
    ])
    .await;
    let client = service.client();
    let mut pages = client.pages::<User>(SearchRequest::default());
    let mut sizes = Vec::new();
    while let Some(page) = pages.next_page().await.unwrap() {
        sizes.push(page.resources.len());
    }
    assert_eq!(sizes, [2, 1]);
    assert!(pages.next_page().await.unwrap().is_none());
    let asked: Vec<_> = service.requests().into_iter().map(|r| r.uri).collect();
    assert_eq!(
        asked,
        [
            "/Users?startIndex=1",
            "/Users?startIndex=3",
            "/Users?startIndex=4"
        ]
    );

    let service =
        Service::answering(vec![Answer::new(200).json(&list(1, 5, &["1", "2"])); 9]).await;
    let client = service.client();
    let mut pages = client.pages::<User>(SearchRequest::default());
    pages.next_page().await.unwrap();
    let error = pages.next_page().await.unwrap_err();
    assert!(matches!(
        error,
        Error::WrongPage {
            requested: 3,
            received: 1
        }
    ));
}

#[tokio::test]
async fn a_page_served_twice_is_an_error() {
    let mut page = list(1, 5, &["1", "2"]);
    page.as_object_mut().unwrap().remove("startIndex");
    let service = Service::answering(vec![Answer::new(200).json(&page); 9]).await;
    let client = service.client();
    let mut pages = client.pages::<User>(SearchRequest::default());
    pages.next_page().await.unwrap();
    let error = pages.next_page().await.unwrap_err();
    assert!(matches!(error, Error::WrongPage { received: 1, .. }));
}

#[tokio::test]
async fn an_id_never_designates_the_collection() {
    let service = Service::answering([]).await;
    let client = service.client();
    for id in ["", ".", ".."] {
        let error = client.delete::<Group>(id, None).await.unwrap_err();
        assert!(matches!(error, Error::InvalidId(_)), "{id:?}");
    }
    assert_eq!(service.count(), 0);
}

#[test]
fn the_base_url_is_checked() {
    let build = |url: &str| ScimClient::new(url, BearerToken::new("t").unwrap());
    assert!(build("https://example.com/scim/v2").is_ok());
    for url in [
        "http://example.com",
        "ftp://example.com",
        "data:text/plain,a",
    ] {
        assert!(matches!(build(url), Err(InvalidConfig::Scheme)), "{url}");
    }
    for url in ["", "/scim/v2", "example.com"] {
        assert!(matches!(build(url), Err(InvalidConfig::NotAUrl)), "{url}");
    }
    for url in [
        "https://user:s3cret@example.com",
        "https://example.com?tenant=1",
        "https://example.com#v2",
    ] {
        let builder = ScimClient::builder(url, BearerToken::new("t").unwrap());
        assert!(!format!("{builder:?}").contains("s3cret"));
        let error = build(url).unwrap_err();
        assert!(matches!(error, InvalidConfig::UnexpectedPart), "{url}");
        assert!(!format!("{error:?} {error}").contains("s3cret"));
    }
}

#[tokio::test]
async fn deviating_envelopes_are_read() {
    let service = Service::answering([
        Answer::new(200).json(&json!({"totalResults": 1, "resources": [stored("1")]})),
        Answer::new(200).json(&json!({"operations": [{"method": "post", "status": 201}]})),
        Answer::new(200).json(&json!({
            "PATCH": {"supported": true},
            "bulk": {"supported": false, "maxOperations": 0, "maxPayloadSize": 0},
            "filter": {"supported": false, "maxResults": 0},
            "changePassword": {"supported": false},
            "sort": {"supported": false},
            "etag": {"supported": false},
            "authenticationSchemes": [],
        })),
    ])
    .await;
    let client = service.client();
    let found: Vec<User> = client.find_by("userName", "ada").await.unwrap();
    assert_eq!(found.len(), 1);
    let request = BulkRequest {
        schemas: BulkRequestSchema,
        fail_on_errors: None,
        operations: Vec::new(),
    };
    let response = client.bulk(&request).await.unwrap();
    assert_eq!(response.operations[0].status, 201);
    let config = client.service_provider_config().await.unwrap();
    assert!(config.patch.supported);
}
