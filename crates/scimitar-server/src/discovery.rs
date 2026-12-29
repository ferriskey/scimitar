use axum::http::StatusCode;
use scimitar_types::{
    BulkSupport, FilterSupport, ListResponse, Meta, ResourceType, Schema, SchemaExtension,
    ServiceProviderConfig, Supported,
};

use crate::config::ServerConfig;
use crate::error::ScimError;
use crate::schema::ResourceSchema;

const SUPPORTED: Supported = Supported { supported: true };

impl ServerConfig {
    fn meta(&self, resource_type: &str, path: &str) -> Meta {
        let mut meta = Meta::for_type(resource_type);
        meta.location = Some(format!("{}{path}", self.base_url));
        meta
    }

    pub(crate) fn service_provider_config(&self) -> ServiceProviderConfig {
        ServiceProviderConfig {
            schemas: Default::default(),
            documentation_uri: self.documentation_uri.clone(),
            patch: SUPPORTED,
            bulk: BulkSupport {
                supported: self.bulk,
                max_operations: self.max_bulk_operations,
                max_payload_size: self.max_payload_size,
            },
            filter: FilterSupport {
                supported: true,
                max_results: self.max_results,
            },
            change_password: Supported {
                supported: self.change_password,
            },
            sort: SUPPORTED,
            etag: SUPPORTED,
            authentication_schemes: self.authentication_schemes.clone(),
            meta: Some(self.meta("ServiceProviderConfig", "/ServiceProviderConfig")),
        }
    }

    fn resource_type(&self, schema: &ResourceSchema) -> ResourceType {
        ResourceType {
            schemas: Default::default(),
            id: Some(schema.name().to_owned()),
            name: schema.name().to_owned(),
            description: schema.core().description.clone(),
            endpoint: schema.endpoint().to_owned(),
            schema: schema.core().id.clone(),
            schema_extensions: schema
                .extensions()
                .iter()
                .map(|extension| SchemaExtension {
                    schema: extension.schema.id.clone(),
                    required: extension.required,
                })
                .collect(),
            meta: Some(self.meta("ResourceType", &format!("/ResourceTypes/{}", schema.name()))),
        }
    }

    pub(crate) fn resource_types(&self) -> ListResponse<ResourceType> {
        whole(
            self.schemas()
                .map(|schema| self.resource_type(schema))
                .into(),
        )
    }

    pub(crate) fn resource_type_named(&self, name: &str) -> Result<ResourceType, ScimError> {
        self.resource_types()
            .resources
            .into_iter()
            .find(|resource_type| resource_type.name == name)
            .ok_or_else(|| ScimError::resource_not_found(name))
    }

    pub(crate) fn schema_definitions(&self) -> ListResponse<Schema> {
        let mut definitions: Vec<Schema> = Vec::new();
        for resource in self.schemas() {
            let extensions = resource.extensions().iter().map(|e| &e.schema);
            for schema in std::iter::once(resource.core()).chain(extensions) {
                if definitions.iter().all(|known| known.id != schema.id) {
                    let mut definition = schema.clone();
                    definition.meta = Some(self.meta("Schema", &format!("/Schemas/{}", schema.id)));
                    definitions.push(definition);
                }
            }
        }
        whole(definitions)
    }

    pub(crate) fn schema_definition(&self, uri: &str) -> Result<Schema, ScimError> {
        self.schema_definitions()
            .resources
            .into_iter()
            .find(|schema| schema.id.eq_ignore_ascii_case(uri))
            .ok_or_else(|| ScimError::resource_not_found(uri))
    }
}

fn whole<T>(resources: Vec<T>) -> ListResponse<T> {
    let total_results = resources.len();
    ListResponse::page(resources, 1, total_results)
}

pub(crate) fn refuse_filter(parameters: &[(String, String)]) -> Result<(), ScimError> {
    let filters = parameters
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("filter"));
    if filters {
        Err(ScimError::new(
            StatusCode::FORBIDDEN,
            "This endpoint does not support filters",
        ))
    } else {
        Ok(())
    }
}
