use std::marker::PhantomData;
use std::sync::Arc;

use axum::http::StatusCode;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use scimitar_types::{ETag, Group, ListResponse, PatchRequest, Resource, SearchRequest, User};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::budget::Budget;
use crate::canonical::{Canonicalizer, rename_keys, rename_operation_keys};
use crate::config::{PatchResponse, ServerConfig};
use crate::context::{RequestContext, Tenant};
use crate::error::{ProviderError, ScimError};
use crate::patch::PatchOutcome;
use crate::projection::Projection;
use crate::provider::{Page, Precondition, ResourceProvider, ScimProvider, modify};
use crate::query::ListQuery;
use crate::respond::Outcome;
use crate::schema::ResourceSchema;

const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) struct Service<T, P> {
    pub(crate) provider: P,
    pub(crate) config: ServerConfig,
    tenant: PhantomData<fn() -> T>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Selection {
    pub(crate) attributes: Vec<String>,
    pub(crate) excluded: Vec<String>,
    pub(crate) omits_body: bool,
}

struct View {
    projection: Projection,
    omits_body: bool,
}

pub(crate) fn typed<M: DeserializeOwned>(message: Value) -> Result<M, ScimError> {
    serde_json::from_value(message).map_err(|error| ScimError::syntax(error.to_string()))
}

pub(crate) fn location(base_url: &str, endpoint: &str, id: &str) -> String {
    format!(
        "{base_url}{endpoint}/{}",
        utf8_percent_encode(id, PATH_SEGMENT)
    )
}

impl<T: Tenant, P> Service<T, P> {
    pub(crate) fn new(provider: P, config: ServerConfig) -> Self {
        Self {
            provider,
            config,
            tenant: PhantomData,
        }
    }

    pub(crate) fn base_url<'a>(&'a self, context: &'a RequestContext<T>) -> &'a str {
        context.base_url().unwrap_or(&self.config.base_url)
    }

    fn view<R: Resource>(&self, selection: &Selection) -> Result<View, ScimError> {
        Ok(View {
            projection: Projection::new(
                self.config.schema_of::<R>()?,
                &selection.attributes,
                &selection.excluded,
            )?,
            omits_body: selection.omits_body,
        })
    }

    fn canonicalizer<'a>(&self, schema: &'a ResourceSchema) -> Canonicalizer<'a> {
        Canonicalizer {
            schema,
            unknown: self.config.unknown_attributes,
        }
    }

    fn parse_resource<R: Resource>(&self, body: Value) -> Result<R, ScimError> {
        let schema = self.config.schema_of::<R>()?;
        let canonical = self.canonicalizer(schema).resource(body)?;
        typed(Value::Object(canonical))
    }

    fn render<R: Resource>(
        &self,
        context: &RequestContext<T>,
        resource: &R,
        projection: &Projection,
    ) -> Result<Value, ScimError> {
        let schema = self.config.schema_of::<R>()?;
        let json = serde_json::to_value(resource).map_err(|e| ScimError::internal(&e))?;
        let Value::Object(mut members) = json else {
            return Err(incomplete("the resource is not a JSON object"));
        };
        let id = identifier(resource)?;
        schema.declare_schemas(&mut members);
        let meta = members
            .entry("meta")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(meta) = meta {
            meta.insert("resourceType".to_owned(), schema.name().into());
            meta.insert(
                "location".to_owned(),
                location(self.base_url(context), schema.endpoint(), id).into(),
            );
        }
        Ok(Value::Object(projection.apply(schema, members)))
    }

    fn outcome<R: Resource>(
        &self,
        status: StatusCode,
        context: &RequestContext<T>,
        resource: &R,
        view: &View,
    ) -> Result<Outcome, ScimError> {
        let id = identifier(resource)?;
        let body = (!view.omits_body)
            .then(|| self.render(context, resource, &view.projection))
            .transpose()?;
        Ok(Outcome {
            status,
            id: Some(id.to_owned()),
            body,
            location: Some(location(self.base_url(context), R::ENDPOINT, id)),
            version: resource.meta().and_then(|meta| meta.version.clone()),
        })
    }

    pub(crate) async fn create<R>(
        &self,
        context: &RequestContext<T>,
        body: Value,
        selection: &Selection,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        let view = self.view::<R>(selection)?;
        let resource = self.parse_resource::<R>(body)?;
        let created = self
            .provider
            .create(context, resource)
            .await
            .map_err(|error| ScimError::from_provider(error, None))?;
        self.outcome(StatusCode::CREATED, context, &created, &view)
    }

    pub(crate) async fn get<R>(
        &self,
        context: &RequestContext<T>,
        id: &str,
        selection: &Selection,
        known_versions: Option<&Precondition>,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        let view = self.view::<R>(selection)?;
        let resource: R = self
            .provider
            .get(context, id, &view.projection)
            .await
            .map_err(|error| ScimError::from_provider(error, Some(id)))?;
        let mut outcome = self.outcome(StatusCode::OK, context, &resource, &view)?;
        let is_known =
            |version: &ETag| known_versions.is_some_and(|known| known.check(Some(version)).is_ok());
        if outcome.version.as_ref().is_some_and(is_known) {
            outcome.status = StatusCode::NOT_MODIFIED;
            outcome.body = None;
        }
        Ok(outcome)
    }

    pub(crate) async fn replace<R>(
        &self,
        context: &RequestContext<T>,
        id: &str,
        body: Value,
        selection: &Selection,
        precondition: &Precondition,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        let view = self.view::<R>(selection)?;
        let resource = self.parse_resource::<R>(body)?;
        let schema = self.config.schema_of::<R>()?;
        let replaced = if schema.has_immutable_attributes() {
            let guarded = |current: &R| {
                refuse_immutable_changes(schema, current, &resource)?;
                Ok(PatchOutcome::Changed(resource.clone()))
            };
            modify(&self.provider, context, id, precondition, guarded).await
        } else {
            self.provider
                .replace(context, id, resource, precondition)
                .await
        };
        let replaced = replaced.map_err(|error| ScimError::from_provider(error, Some(id)))?;
        self.outcome(StatusCode::OK, context, &replaced, &view)
    }

    pub(crate) async fn patch<R>(
        &self,
        context: &RequestContext<T>,
        id: &str,
        body: Value,
        selection: &Selection,
        precondition: &Precondition,
        budget: &Arc<Budget>,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        let mut view = self.view::<R>(selection)?;
        let envelope = rename_operation_keys(
            rename_keys(body, &["schemas", "Operations"]),
            &["op", "path", "value"],
        );
        let request: PatchRequest = typed(envelope)?;
        let patch = self.config.compile_patch_within::<R>(&request, budget)?;
        let is_quiet = R::NAME == Group::NAME
            && self.config.group_patch_response == PatchResponse::NoContent
            && view.projection.is_default();
        view.omits_body |= is_quiet;
        if view.omits_body {
            view.projection = Projection::none();
        }
        let patched: R = self
            .provider
            .patch(context, id, &patch, precondition, &view.projection)
            .await
            .map_err(|error| ScimError::from_provider(error, Some(id)))?;
        let status = if is_quiet {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::OK
        };
        self.outcome(status, context, &patched, &view)
    }

    pub(crate) async fn delete<R>(
        &self,
        context: &RequestContext<T>,
        id: &str,
        precondition: &Precondition,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        ResourceProvider::<T, R>::delete(&self.provider, context, id, precondition)
            .await
            .map_err(|error| ScimError::from_provider(error, Some(id)))?;
        Ok(Outcome::no_content())
    }

    pub(crate) async fn list<R>(
        &self,
        context: &RequestContext<T>,
        request: &SearchRequest,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        let query = self.config.list_query::<R>(request)?;
        let page = self.page::<R>(context, &query).await?;
        let resources = self.render_page(context, &page, &query)?;
        Outcome::ok(&ListResponse::page(
            resources,
            query.start_index(),
            page.total_results,
        ))
    }

    async fn page<R>(
        &self,
        context: &RequestContext<T>,
        query: &ListQuery,
    ) -> Result<Page<R>, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        if query.matches_nothing() {
            return Ok(Page::empty());
        }
        let mut page: Page<R> = self
            .provider
            .list(context, query)
            .await
            .map_err(|error| ScimError::from_provider(error, None))?;
        page.resources.truncate(query.count());
        Ok(page)
    }

    fn render_page<R: Resource>(
        &self,
        context: &RequestContext<T>,
        page: &Page<R>,
        query: &ListQuery,
    ) -> Result<Vec<Value>, ScimError> {
        page.resources
            .iter()
            .map(|resource| self.render(context, resource, query.projection()))
            .collect()
    }

    pub(crate) async fn search_all(
        &self,
        context: &RequestContext<T>,
        request: &SearchRequest,
    ) -> Result<Outcome, ScimError>
    where
        P: ScimProvider<T>,
    {
        if request.sort_by.is_some() {
            return Err(ScimError::new(
                StatusCode::NOT_IMPLEMENTED,
                "`sortBy` is not supported across resource types",
            ));
        }
        let config = &self.config;
        let users = ListQuery::for_any_type(&config.users, request, config)?;
        let user_page = self.page::<User>(context, &users).await?;
        let mut resources = self.render_page(context, &user_page, &users)?;

        let start_index = users.start_index();
        let remaining = users.count().saturating_sub(resources.len());
        let groups = ListQuery::for_any_type(&config.groups, request, config)?.window(
            start_index.saturating_sub(user_page.total_results).max(1),
            remaining,
        );
        let group_page = self.page::<Group>(context, &groups).await?;
        resources.extend(self.render_page(context, &group_page, &groups)?);

        Outcome::ok(&ListResponse::page(
            resources,
            start_index,
            user_page.total_results + group_page.total_results,
        ))
    }
}

fn identifier<R: Resource>(resource: &R) -> Result<&str, ScimError> {
    resource
        .id()
        .ok_or_else(|| incomplete("the resource has no id"))
}

fn incomplete(reason: &'static str) -> ScimError {
    let ProviderError::Internal(source) = ProviderError::internal(reason) else {
        return ScimError::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error");
    };
    ScimError::internal(source.as_ref())
}

fn refuse_immutable_changes<R: Resource>(
    schema: &ResourceSchema,
    current: &R,
    replacement: &R,
) -> Result<(), ProviderError> {
    let current = serde_json::to_value(current).map_err(ProviderError::internal)?;
    let replacement = serde_json::to_value(replacement).map_err(ProviderError::internal)?;
    match schema.changed_immutable_attribute(&current, &replacement) {
        Some(name) => Err(ProviderError::Mutability(format!("`{name}` is immutable"))),
        None => Ok(()),
    }
}
