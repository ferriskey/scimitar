#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod attributes;
mod bulk;
mod date_time;
mod discovery;
mod error;
mod etag;
mod extensions;
mod group;
mod list;
mod meta;
mod nullable;
mod password;
mod patch;
mod resource;
mod schema;
mod schemas;
mod search;
mod status;
pub mod urn;
mod user;

pub use attributes::{Address, GroupMembership, MultiValued};
pub use bulk::{BulkMethod, BulkOperation, BulkOperationResult, BulkRequest, BulkResponse};
pub use date_time::{DateTime, InvalidDateTime};
pub use discovery::{
    AuthenticationScheme, AuthenticationSchemeType, BulkSupport, FilterSupport, ResourceType,
    SchemaExtension, ServiceProviderConfig, Supported,
};
pub use error::{ErrorResponse, ScimType};
pub use etag::{ETag, InvalidETag};
pub use extensions::{Extensions, NotAnExtensionUri};
pub use group::{Group, Member};
pub use list::ListResponse;
pub use meta::Meta;
pub use password::Password;
pub use patch::{PatchOp, PatchOperation, PatchRequest};
pub use resource::Resource;
pub use schema::{
    AttributeDefinition, AttributeType, Mutability, Returned, Schema, Uniqueness,
    enterprise_user_schema, group_schema, user_schema,
};
pub use schemas::{
    BulkRequestSchema, BulkResponseSchema, ErrorSchema, InvalidSchemaSet, ListResponseSchema,
    PatchOpSchema, ResourceTypeSchema, SchemaDefinitionSchema, SchemaSet, SearchRequestSchema,
    ServiceProviderConfigSchema,
};
pub use search::{SearchRequest, SortOrder};
pub use user::{EnterpriseUser, Manager, Name, User};
