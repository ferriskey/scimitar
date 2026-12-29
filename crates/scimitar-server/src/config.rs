use std::sync::Arc;

use scimitar_filter::Limits;
use scimitar_types::{
    AuthenticationScheme, Group, PatchRequest, Resource, Schema, SearchRequest, User,
    enterprise_user_schema, group_schema, user_schema,
};

use crate::budget::Budget;
use crate::error::ScimError;
use crate::patch::Patch;
use crate::query::ListQuery;
use crate::schema::{InvalidExtension, ResourceSchema};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnknownAttributes {
    #[default]
    Reject,
    Ignore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchResponse {
    Resource,
    NoContent,
}

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub(crate) base_url: String,
    pub(crate) max_results: usize,
    pub(crate) max_payload_size: usize,
    pub(crate) bulk: bool,
    pub(crate) max_bulk_operations: usize,
    pub(crate) max_patch_operations: usize,
    pub(crate) max_work: usize,
    pub(crate) filter_limits: Limits,
    pub(crate) unknown_attributes: UnknownAttributes,
    pub(crate) group_patch_response: PatchResponse,
    pub(crate) change_password: bool,
    pub(crate) documentation_uri: Option<String>,
    pub(crate) authentication_schemes: Vec<AuthenticationScheme>,
    pub(crate) users: Arc<ResourceSchema>,
    pub(crate) groups: Arc<ResourceSchema>,
}

impl ServerConfig {
    pub fn new(base_url: &str) -> Self {
        let mut users = ResourceSchema::new::<User>(user_schema());
        let enterprise = users.extend(enterprise_user_schema(), false);
        debug_assert_eq!(enterprise, Ok(()));
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            max_results: 200,
            max_payload_size: 1024 * 1024,
            bulk: true,
            max_bulk_operations: 1000,
            max_patch_operations: 1000,
            max_work: 5_000_000,
            filter_limits: Limits::default(),
            unknown_attributes: UnknownAttributes::default(),
            group_patch_response: PatchResponse::NoContent,
            change_password: false,
            documentation_uri: None,
            authentication_schemes: vec![AuthenticationScheme::oauth_bearer_token()],
            users: Arc::new(users),
            groups: Arc::new(ResourceSchema::new::<Group>(group_schema())),
        }
    }

    #[must_use]
    pub fn max_results(mut self, resources: usize) -> Self {
        self.max_results = resources;
        self
    }

    #[must_use]
    pub fn max_payload_size(mut self, bytes: usize) -> Self {
        self.max_payload_size = bytes;
        self
    }

    #[must_use]
    pub fn bulk(mut self, supported: bool) -> Self {
        self.bulk = supported;
        self
    }

    #[must_use]
    pub fn max_bulk_operations(mut self, operations: usize) -> Self {
        self.max_bulk_operations = operations;
        self
    }

    #[must_use]
    pub fn max_patch_operations(mut self, operations: usize) -> Self {
        self.max_patch_operations = operations;
        self
    }

    #[must_use]
    pub fn max_work(mut self, units: usize) -> Self {
        self.max_work = units;
        self
    }

    #[must_use]
    pub fn filter_limits(mut self, limits: Limits) -> Self {
        self.filter_limits = limits;
        self
    }

    #[must_use]
    pub fn unknown_attributes(mut self, policy: UnknownAttributes) -> Self {
        self.unknown_attributes = policy;
        self
    }

    #[must_use]
    pub fn group_patch_response(mut self, response: PatchResponse) -> Self {
        self.group_patch_response = response;
        self
    }

    #[must_use]
    pub fn change_password(mut self, supported: bool) -> Self {
        self.change_password = supported;
        self
    }

    #[must_use]
    pub fn documentation_uri(mut self, uri: impl Into<String>) -> Self {
        self.documentation_uri = Some(uri.into());
        self
    }

    #[must_use]
    pub fn authentication_schemes(mut self, schemes: Vec<AuthenticationScheme>) -> Self {
        self.authentication_schemes = schemes;
        self
    }

    pub fn extend_users(
        mut self,
        schema: Schema,
        required: bool,
    ) -> Result<Self, InvalidExtension> {
        Arc::make_mut(&mut self.users).extend(schema, required)?;
        Ok(self)
    }

    pub fn extend_groups(
        mut self,
        schema: Schema,
        required: bool,
    ) -> Result<Self, InvalidExtension> {
        Arc::make_mut(&mut self.groups).extend(schema, required)?;
        Ok(self)
    }

    pub fn list_query<R: Resource>(&self, request: &SearchRequest) -> Result<ListQuery, ScimError> {
        ListQuery::for_type(self.schema_of::<R>()?, request, self)
    }

    pub fn compile_patch<R: Resource>(&self, request: &PatchRequest) -> Result<Patch, ScimError> {
        self.compile_patch_within::<R>(request, &self.budget())
    }

    pub(crate) fn compile_patch_within<R: Resource>(
        &self,
        request: &PatchRequest,
        budget: &Arc<Budget>,
    ) -> Result<Patch, ScimError> {
        Patch::compile(self.schema_of::<R>()?, request, self, budget)
    }

    pub(crate) fn budget(&self) -> Arc<Budget> {
        Arc::new(Budget::new(self.max_work))
    }

    pub(crate) fn schemas(&self) -> [&Arc<ResourceSchema>; 2] {
        [&self.users, &self.groups]
    }

    pub(crate) fn schema_of<R: Resource>(&self) -> Result<&Arc<ResourceSchema>, ScimError> {
        self.schemas()
            .into_iter()
            .find(|schema| schema.name() == R::NAME)
            .ok_or_else(|| {
                ScimError::new(
                    axum::http::StatusCode::NOT_IMPLEMENTED,
                    format!("Resource type {} is not served", R::NAME),
                )
            })
    }
}
