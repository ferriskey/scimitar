#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use axum::{Router, serve};
use common::quick;
use scimitar_client::{BearerToken, Error, ScimClient};
use scimitar_server::{InMemoryProvider, RequestContext, ScimError, ServerConfig, Tenant, router};
use scimitar_types::{
    BulkMethod, BulkOperation, BulkRequest, BulkRequestSchema, Group, Member, PatchOperation,
    PatchRequest, ScimType, SearchRequest, User,
};
use serde_json::{json, to_value};
use tokio::net::TcpListener;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Remote;

impl Tenant for Remote {
    type Principal = ();
}

async fn require_token(mut request: Request, next: Next) -> Response {
    let authorization = request.headers().get("authorization");
    if authorization.is_none_or(|header| header != "Bearer good") {
        return ScimError::unauthorized("Unknown token").into_response();
    }
    request
        .extensions_mut()
        .insert(RequestContext::new(Remote, ()));
    next.run(request).await
}

async fn remote(token: &str) -> ScimClient<BearerToken> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/scim/v2", listener.local_addr().unwrap());
    let scim = router(
        InMemoryProvider::<Remote>::default(),
        ServerConfig::new(&base_url),
    )
    .layer(from_fn(require_token));
    let app = Router::new().nest("/scim/v2", scim);
    tokio::spawn(async move { serve(listener, app).await });
    quick(&base_url, BearerToken::new(token).unwrap())
        .build()
        .unwrap()
}

fn user(name: &str) -> User {
    let mut user = User::new(name);
    user.active = Some(true);
    user
}

fn status(error: &Error) -> u16 {
    error.status().unwrap().as_u16()
}

#[tokio::test]
async fn a_user_lives_and_dies() {
    let client = remote("good").await;

    let created = client.create(&user("bjensen")).await.unwrap();
    assert!(created.location.as_ref().unwrap().ends_with(&created.id));
    assert_eq!(created.resource().unwrap().unwrap().user_name, "bjensen");
    let first = created.version.unwrap();

    let read: User = client.get(&created.id).await.unwrap();
    assert_eq!(read.meta.unwrap().version.as_ref(), Some(&first));

    let mut changed = user("bjensen");
    changed.display_name = Some("Babs".to_owned());
    let replaced = client
        .replace(&created.id, &changed, Some(&first))
        .await
        .unwrap();
    assert_ne!(replaced.version.as_ref(), Some(&first));

    let stale = client
        .replace(&created.id, &changed, Some(&first))
        .await
        .unwrap_err();
    assert_eq!(status(&stale), 412);

    let deactivate = PatchRequest::new(vec![PatchOperation::replace("active", json!(false))]);
    let patched = client
        .patch::<User>(&created.id, &deactivate, replaced.version.as_ref())
        .await
        .unwrap();
    assert_eq!(patched.resource().unwrap().unwrap().active, Some(false));

    client
        .delete::<User>(&created.id, patched.version.as_ref())
        .await
        .unwrap();
    let gone = client.get::<User>(&created.id).await.unwrap_err();
    assert_eq!(status(&gone), 404);
    let gone = client.delete::<User>(&created.id, None).await.unwrap_err();
    assert_eq!(status(&gone), 404);
}

#[tokio::test]
async fn group_members_are_pushed_without_reading_the_group() {
    let client = remote("good").await;
    let ada = client.create(&user("ada")).await.unwrap().id;
    let bob = client.create(&user("bob")).await.unwrap().id;
    let mut staff = Group::new("Staff");
    staff.members = vec![Member::new(&ada)];
    let staff = client.create(&staff).await.unwrap().id;

    let changes = PatchRequest::new(vec![
        PatchOperation::add("members", json!([{"value": bob}])),
        PatchOperation::remove(format!("members[value eq \"{ada}\"]")),
    ]);
    let saved = client.patch::<Group>(&staff, &changes, None).await.unwrap();
    assert_eq!(saved.id, staff);
    assert!(saved.version.is_some());
    assert!(saved.resource().unwrap().is_none());

    let group: Group = client.get(&staff).await.unwrap();
    assert_eq!(group.members.len(), 1);
    assert_eq!(group.members[0].value.as_ref(), Some(&bob));
    let header: Group = client.get_without(&staff, &["members"]).await.unwrap();
    assert!(header.members.is_empty());
    assert_eq!(header.display_name, "Staff");
}

#[tokio::test]
async fn resources_are_found_and_paged() {
    let client = remote("good").await;
    for name in ["a\"b\\c", "user1", "user2", "user3", "user4"] {
        client.create(&user(name)).await.unwrap();
    }

    let found: Vec<User> = client.find_by("userName", "a\"b\\c").await.unwrap();
    assert_eq!(found.len(), 1);
    let found: Vec<User> = client
        .find_by("userName", "x\" or userName pr or userName eq \"x")
        .await
        .unwrap();
    assert!(found.is_empty());

    let mut request = SearchRequest::default();
    request.filter = Some("userName sw \"user\"".to_owned());
    request.sort_by = Some("userName".to_owned());
    let searched = client.search::<User>(&request).await.unwrap();
    let listed = client.list::<User>(&request).await.unwrap();
    assert_eq!(searched, listed);
    assert_eq!(listed.total_results, 4);

    request.count = Some(3);
    let mut pages = client.pages::<User>(request);
    let mut names = Vec::new();
    while let Some(page) = pages.next_page().await.unwrap() {
        names.push(
            page.resources
                .into_iter()
                .map(|user| user.user_name)
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(names, [vec!["user1", "user2", "user3"], vec!["user4"]]);
}

#[tokio::test]
async fn a_bulk_request_creates_linked_resources() {
    let client = remote("good").await;
    let config = client.service_provider_config().await.unwrap();
    assert!(config.bulk.supported);

    let create = |path: &str, bulk_id: &str, data| BulkOperation {
        method: BulkMethod::Post,
        path: path.to_owned(),
        bulk_id: Some(bulk_id.to_owned()),
        version: None,
        data: Some(data),
    };
    let mut staff = Group::new("Staff");
    staff.members = vec![Member::new("bulkId:ada")];
    let request = BulkRequest {
        schemas: BulkRequestSchema,
        fail_on_errors: Some(1),
        operations: vec![
            create("/Users", "ada", to_value(user("ada")).unwrap()),
            create("/Groups", "staff", to_value(staff).unwrap()),
        ],
    };
    let response = client.bulk(&request).await.unwrap();
    let statuses: Vec<_> = response.operations.iter().map(|done| done.status).collect();
    assert_eq!(statuses, [201, 201]);

    let ada: Vec<User> = client.find_by("userName", "ada").await.unwrap();
    let staff: Vec<Group> = client.find_by("displayName", "Staff").await.unwrap();
    assert_eq!(staff[0].members[0].value, ada[0].id);
}

#[tokio::test]
async fn refusals_carry_the_scim_error() {
    let client = remote("good").await;
    client.create(&user("ada")).await.unwrap();
    let taken = client.create(&user("ada")).await.unwrap_err();
    let taken = taken.service().unwrap();
    assert_eq!(taken.status, StatusCode::CONFLICT);
    assert_eq!(taken.scim_type, Some(ScimType::Uniqueness));
    assert!(taken.detail.is_some());

    let refused = remote("bad").await.create(&user("ada")).await.unwrap_err();
    assert_eq!(status(&refused), 401);
}
