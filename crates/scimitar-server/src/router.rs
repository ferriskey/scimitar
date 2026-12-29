use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{FromRequestParts, Query, RawPathParams, Request, State};
use axum::http::header::{CONTENT_TYPE, HeaderName, IF_MATCH, IF_NONE_MATCH};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::{any, get, post};
use scimitar_types::{Group, Resource, SearchRequest, SortOrder, User};
use serde_json::Value;

use crate::canonical::rename_keys;
use crate::config::ServerConfig;
use crate::context::{RequestContext, Tenant};
use crate::discovery::refuse_filter;
use crate::error::ScimError;
use crate::provider::{Precondition, ResourceProvider, ScimProvider};
use crate::respond::{Outcome, SCIM_MEDIA_TYPE};
use crate::service::{Selection, Service, typed};

type Shared<T, P> = State<Arc<Service<T, P>>>;
type Reply = Result<Outcome, ScimError>;

const SEARCH_ATTRIBUTES: [&str; 8] = [
    "schemas",
    "attributes",
    "excludedAttributes",
    "filter",
    "sortBy",
    "sortOrder",
    "startIndex",
    "count",
];

pub fn router<T, P>(provider: P, config: ServerConfig) -> Router
where
    T: Tenant,
    P: ScimProvider<T>,
{
    Router::new()
        .merge(resource_routes::<T, P, User>())
        .merge(resource_routes::<T, P, Group>())
        .route("/.search", post(search_all::<T, P>))
        .route("/Bulk", post(bulk::<T, P>))
        .route(
            "/ServiceProviderConfig",
            get(service_provider_config::<T, P>),
        )
        .route("/ResourceTypes", get(resource_types::<T, P>))
        .route("/ResourceTypes/{name}", get(resource_type::<T, P>))
        .route("/Schemas", get(schemas::<T, P>))
        .route("/Schemas/{uri}", get(schema::<T, P>))
        .route("/Me", any(me))
        .fallback(unknown_endpoint)
        .method_not_allowed_fallback(method_not_allowed)
        .with_state(Arc::new(Service::new(provider, config)))
}

fn resource_routes<T, P, R>() -> Router<Arc<Service<T, P>>>
where
    T: Tenant,
    P: ScimProvider<T> + ResourceProvider<T, R>,
    R: Resource,
{
    let endpoint = R::ENDPOINT;
    Router::new()
        .route(endpoint, get(list::<T, P, R>).post(create::<T, P, R>))
        .route(&format!("{endpoint}/.search"), post(search::<T, P, R>))
        .route(
            &format!("{endpoint}/{{id}}"),
            get(read::<T, P, R>)
                .put(replace::<T, P, R>)
                .patch(patch::<T, P, R>)
                .delete(delete::<T, P, R>),
        )
}

struct Context<T: Tenant>(RequestContext<T>);

impl<T: Tenant, S: Send + Sync> FromRequestParts<S> for Context<T> {
    type Rejection = ScimError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, ScimError> {
        parts
            .extensions
            .get::<RequestContext<T>>()
            .cloned()
            .map(Self)
            .ok_or_else(|| {
                tracing::error!("no RequestContext was injected by the authentication layer");
                ScimError::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
            })
    }
}

struct Identifier(String);

impl<S: Send + Sync> FromRequestParts<S> for Identifier {
    type Rejection = ScimError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ScimError> {
        RawPathParams::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|parameters| {
                let (_, id) = parameters.iter().last()?;
                Some(Self(id.to_owned()))
            })
            .ok_or_else(|| ScimError::new(StatusCode::NOT_FOUND, "Resource not found"))
    }
}

fn parameters(uri: &Uri) -> Result<Vec<(String, String)>, ScimError> {
    Query::<Vec<(String, String)>>::try_from_uri(uri)
        .map(|Query(parameters)| parameters)
        .map_err(|_| ScimError::value("The query string is malformed"))
}

fn search_request(uri: &Uri) -> Result<SearchRequest, ScimError> {
    let mut request = SearchRequest::default();
    for (name, value) in parameters(uri)? {
        let known = SEARCH_ATTRIBUTES
            .into_iter()
            .find(|known| known.eq_ignore_ascii_case(&name));
        match known {
            Some("attributes") => request.attributes.extend(names(&value)),
            Some("excludedAttributes") => request.excluded_attributes.extend(names(&value)),
            Some("filter") => request.filter = Some(value),
            Some("sortBy") => request.sort_by = Some(value),
            Some("sortOrder") => request.sort_order = Some(sort_order(&value)?),
            Some("startIndex") => request.start_index = Some(integer("startIndex", &value)?),
            Some("count") => request.count = Some(integer("count", &value)?),
            _ => {}
        }
    }
    Ok(request)
}

fn names(list: &str) -> impl Iterator<Item = String> {
    list.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn sort_order(value: &str) -> Result<SortOrder, ScimError> {
    [
        ("ascending", SortOrder::Ascending),
        ("descending", SortOrder::Descending),
    ]
    .into_iter()
    .find_map(|(name, order)| value.eq_ignore_ascii_case(name).then_some(order))
    .ok_or_else(|| ScimError::value("`sortOrder` must be `ascending` or `descending`"))
}

fn integer(name: &str, value: &str) -> Result<i64, ScimError> {
    value
        .trim()
        .parse()
        .map_err(|_| ScimError::value(format!("`{name}` must be an integer")))
}

fn selection(uri: &Uri) -> Result<Selection, ScimError> {
    search_request(uri).map(|request| Selection {
        omits_body: false,
        attributes: request.attributes,
        excluded: request.excluded_attributes,
    })
}

fn entity_tags(headers: &HeaderMap, name: &HeaderName) -> Result<Option<Precondition>, ScimError> {
    let values: Vec<&str> = headers
        .get_all(name)
        .iter()
        .map(|value| value.to_str())
        .collect::<Result<_, _>>()
        .map_err(|_| ScimError::value(format!("`{name}` is not valid")))?;
    if values.is_empty() {
        return Ok(None);
    }
    Precondition::parse(&values.join(", ")).map(Some)
}

fn if_match(headers: &HeaderMap) -> Result<Precondition, ScimError> {
    entity_tags(headers, &IF_MATCH).map(Option::unwrap_or_default)
}

fn accepts_media_type(headers: &HeaderMap) -> bool {
    let Some(content_type) = headers.get(CONTENT_TYPE) else {
        return true;
    };
    let essence = content_type
        .to_str()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    [SCIM_MEDIA_TYPE, "application/json"]
        .iter()
        .any(|accepted| essence.eq_ignore_ascii_case(accepted))
}

async fn json_body<T, P>(
    service: &Service<T, P>,
    headers: &HeaderMap,
    body: Body,
) -> Result<Value, ScimError> {
    if !accepts_media_type(headers) {
        return Err(ScimError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("The media type must be {SCIM_MEDIA_TYPE} or application/json"),
        ));
    }
    let max = service.config.max_payload_size;
    let bytes = to_bytes(body, max).await.map_err(|_| {
        ScimError::too_large(format!(
            "The size of the request exceeds the maxPayloadSize ({max})."
        ))
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|error| ScimError::syntax(format!("The body is not valid JSON: {error}")))
}

async fn list<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    uri: Uri,
) -> Reply {
    service.list::<R>(&context, &search_request(&uri)?).await
}

async fn search<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    let request = posted_search(json_body(&service, &headers, body).await?)?;
    service.list::<R>(&context, &request).await
}

async fn search_all<T: Tenant, P: ScimProvider<T>>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    let request = posted_search(json_body(&service, &headers, body).await?)?;
    service.search_all(&context, &request).await
}

fn posted_search(body: Value) -> Result<SearchRequest, ScimError> {
    typed(rename_keys(body, &SEARCH_ATTRIBUTES))
}

async fn create<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    let selection = selection(&uri)?;
    let body = json_body(&service, &headers, body).await?;
    service.create::<R>(&context, body, &selection).await
}

async fn read<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    Identifier(id): Identifier,
    uri: Uri,
    headers: HeaderMap,
) -> Reply {
    let known = entity_tags(&headers, &IF_NONE_MATCH)?;
    service
        .get::<R>(&context, &id, &selection(&uri)?, known.as_ref())
        .await
}

async fn replace<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    Identifier(id): Identifier,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    let (selection, precondition) = (selection(&uri)?, if_match(&headers)?);
    let body = json_body(&service, &headers, body).await?;
    service
        .replace::<R>(&context, &id, body, &selection, &precondition)
        .await
}

async fn patch<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    Identifier(id): Identifier,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    let (selection, precondition) = (selection(&uri)?, if_match(&headers)?);
    let body = json_body(&service, &headers, body).await?;
    service
        .patch::<R>(
            &context,
            &id,
            body,
            &selection,
            &precondition,
            &service.config.budget(),
        )
        .await
}

async fn delete<T: Tenant, P: ResourceProvider<T, R>, R: Resource>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    Identifier(id): Identifier,
    headers: HeaderMap,
) -> Reply {
    service
        .delete::<R>(&context, &id, &if_match(&headers)?)
        .await
}

async fn bulk<T: Tenant, P: ScimProvider<T>>(
    State(service): Shared<T, P>,
    Context(context): Context<T>,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    if !service.config.bulk {
        return Err(ScimError::new(
            StatusCode::NOT_IMPLEMENTED,
            "`/Bulk` is not supported",
        ));
    }
    let body = json_body(&service, &headers, body).await?;
    service.bulk(&context, body).await
}

async fn service_provider_config<T: Tenant, P: ScimProvider<T>>(
    State(service): Shared<T, P>,
    uri: Uri,
) -> Reply {
    refuse_filter(&parameters(&uri)?)?;
    Outcome::ok(&service.config.service_provider_config())
}

async fn resource_types<T: Tenant, P: ScimProvider<T>>(
    State(service): Shared<T, P>,
    uri: Uri,
) -> Reply {
    refuse_filter(&parameters(&uri)?)?;
    Outcome::ok(&service.config.resource_types())
}

async fn resource_type<T: Tenant, P: ScimProvider<T>>(
    State(service): Shared<T, P>,
    Identifier(name): Identifier,
) -> Reply {
    Outcome::ok(&service.config.resource_type_named(&name)?)
}

async fn schemas<T: Tenant, P: ScimProvider<T>>(State(service): Shared<T, P>, uri: Uri) -> Reply {
    refuse_filter(&parameters(&uri)?)?;
    Outcome::ok(&service.config.schema_definitions())
}

async fn schema<T: Tenant, P: ScimProvider<T>>(
    State(service): Shared<T, P>,
    Identifier(uri): Identifier,
) -> Reply {
    Outcome::ok(&service.config.schema_definition(&uri)?)
}

async fn me() -> ScimError {
    ScimError::new(StatusCode::NOT_IMPLEMENTED, "`/Me` is not supported")
}

async fn unknown_endpoint(uri: Uri) -> ScimError {
    ScimError::new(
        StatusCode::NOT_FOUND,
        format!("Endpoint {} does not exist", uri.path()),
    )
}

async fn method_not_allowed(request: Request) -> ScimError {
    ScimError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        format!("{} is not allowed on this endpoint", request.method()),
    )
}
