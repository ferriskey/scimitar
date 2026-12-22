use scimitar_filter::{AttrPath, AttributeTypes, ValueType};
use scimitar_types::{AttributeDefinition, AttributeType, Mutability, Resource, Returned, Schema};
use serde_json::{Map, Value};
use thiserror::Error;

pub(crate) const SCHEMAS: &str = "schemas";
pub(crate) const VALUE: &str = "value";

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum InvalidExtension {
    #[error("`{0}` is not an absolute schema URI")]
    NotAUri(String),
    #[error("`{0}` is already registered")]
    Duplicate(String),
    #[error("`{0}` is not a valid attribute name")]
    InvalidAttributeName(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Extension {
    pub(crate) schema: Schema,
    pub(crate) required: bool,
}

#[derive(Clone, Debug)]
pub struct ResourceSchema {
    name: &'static str,
    endpoint: &'static str,
    core: Schema,
    common: Vec<AttributeDefinition>,
    extensions: Vec<Extension>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AttributeRef<'a> {
    pub(crate) extension: Option<&'a str>,
    pub(crate) attribute: &'a AttributeDefinition,
    pub(crate) sub_attribute: Option<&'a AttributeDefinition>,
}

impl<'a> AttributeRef<'a> {
    pub(crate) fn target(&self) -> &'a AttributeDefinition {
        self.sub_attribute.unwrap_or(self.attribute)
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.attribute.mutability == Mutability::ReadOnly
            || self.target().mutability == Mutability::ReadOnly
    }

    pub(crate) fn is_queryable(&self) -> bool {
        let is_never_returned =
            self.attribute.returned == Returned::Never || self.target().returned == Returned::Never;
        let is_computed_when_rendering =
            self.attribute.name == "meta" && self.target().name == "location";
        !is_never_returned && !is_computed_when_rendering
    }

    pub(crate) fn path(&self) -> Option<AttrPath> {
        let prefix = self
            .extension
            .map(|uri| format!("{uri}:"))
            .unwrap_or_default();
        let suffix = self
            .sub_attribute
            .map(|sub| format!(".{}", sub.name))
            .unwrap_or_default();
        format!("{prefix}{}{suffix}", self.attribute.name)
            .parse()
            .ok()
    }
}

fn common_attributes() -> Vec<AttributeDefinition> {
    use AttributeDefinition as A;

    let read_only = |attribute: A| attribute.mutability(Mutability::ReadOnly);
    vec![
        A::reference(SCHEMAS, ["uri"], "The schemas of the resource")
            .multi_valued()
            .required()
            .returned(Returned::Always),
        read_only(A::string(
            "id",
            "The identifier assigned by the service provider",
        ))
        .case_exact()
        .returned(Returned::Always),
        A::string("externalId", "The identifier assigned by the client").case_exact(),
        read_only(A::complex(
            "meta",
            "The resource metadata",
            vec![
                read_only(A::string("resourceType", "The resource type name")).case_exact(),
                read_only(A::new(
                    "created",
                    AttributeType::DateTime,
                    "The creation instant",
                )),
                read_only(A::new(
                    "lastModified",
                    AttributeType::DateTime,
                    "The last modification instant",
                )),
                read_only(A::reference("location", ["uri"], "The URI of the resource")),
                read_only(A::string("version", "The entity tag of the resource")).case_exact(),
            ],
        )),
    ]
}

impl ResourceSchema {
    pub(crate) fn new<R: Resource>(core: Schema) -> Self {
        Self {
            name: R::NAME,
            endpoint: R::ENDPOINT,
            core,
            common: common_attributes(),
            extensions: Vec::new(),
        }
    }

    pub(crate) fn extend(
        &mut self,
        schema: Schema,
        required: bool,
    ) -> Result<(), InvalidExtension> {
        for attribute in &schema.attributes {
            let path = format!("{}:{}", schema.id, attribute.name);
            if path.parse::<AttrPath>().is_err() {
                return Err(if attribute.name.parse::<AttrPath>().is_ok() {
                    InvalidExtension::NotAUri(schema.id)
                } else {
                    InvalidExtension::InvalidAttributeName(attribute.name.clone())
                });
            }
        }
        if self.is_core(&schema.id) || self.extension(&schema.id).is_some() {
            return Err(InvalidExtension::Duplicate(schema.id));
        }
        self.extensions.push(Extension { schema, required });
        Ok(())
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn endpoint(&self) -> &'static str {
        self.endpoint
    }

    pub fn core(&self) -> &Schema {
        &self.core
    }

    pub(crate) fn is_registered(&self, uri: &str) -> bool {
        self.is_core(uri) || self.extension(uri).is_some()
    }

    pub fn extension(&self, uri: &str) -> Option<&Schema> {
        self.extensions
            .iter()
            .map(|extension| &extension.schema)
            .find(|schema| schema.id.eq_ignore_ascii_case(uri))
    }

    pub(crate) fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    pub(crate) fn is_core(&self, uri: &str) -> bool {
        self.core.id.eq_ignore_ascii_case(uri)
    }

    pub(crate) fn core_attribute(&self, name: &str) -> Option<&AttributeDefinition> {
        self.common
            .iter()
            .find(|attribute| attribute.name.eq_ignore_ascii_case(name))
            .or_else(|| self.core.attribute(name))
    }

    pub(crate) fn core_attributes(&self) -> impl Iterator<Item = &AttributeDefinition> {
        self.common.iter().chain(&self.core.attributes)
    }

    pub fn attribute(&self, path: &AttrPath) -> Option<&AttributeDefinition> {
        self.find(path).map(|found| found.target())
    }

    pub(crate) fn find(&self, path: &AttrPath) -> Option<AttributeRef<'_>> {
        let name = path.name().as_str();
        let in_core = || self.core_attribute(name).map(|found| (None, found));
        let in_extension = |schema: &'_ Schema| schema.attribute(name).is_some();
        let (extension, attribute) = match path.schema() {
            Some(uri) if self.is_core(uri) => in_core()?,
            Some(uri) => {
                let schema = self.extension(uri)?;
                (Some(schema.id.as_str()), schema.attribute(name)?)
            }
            None => in_core().or_else(|| {
                let schema = self
                    .extensions
                    .iter()
                    .map(|extension| &extension.schema)
                    .find(|schema| in_extension(schema))?;
                Some((Some(schema.id.as_str()), schema.attribute(name)?))
            })?,
        };
        let sub_attribute = match path.sub_attribute() {
            Some(sub) => Some(attribute.sub_attribute(sub.as_str())?),
            None => None,
        };
        Some(AttributeRef {
            extension,
            attribute,
            sub_attribute,
        })
    }

    fn immutable_pointers(&self) -> impl Iterator<Item = Vec<&str>> {
        let core = self.core_attributes().map(|attribute| (None, attribute));
        let extended = self.extensions.iter().flat_map(|extension| {
            let uri = Some(extension.schema.id.as_str());
            extension
                .schema
                .attributes
                .iter()
                .map(move |attribute| (uri, attribute))
        });
        core.chain(extended).flat_map(|(uri, attribute)| {
            let name = attribute.name.as_str();
            if attribute.mutability == Mutability::Immutable {
                vec![pointer(uri, name, None)]
            } else if attribute.multi_valued {
                Vec::new()
            } else {
                attribute
                    .sub_attributes
                    .iter()
                    .filter(|sub| sub.mutability == Mutability::Immutable)
                    .map(|sub| pointer(uri, name, Some(&sub.name)))
                    .collect()
            }
        })
    }

    pub(crate) fn has_immutable_attributes(&self) -> bool {
        self.immutable_pointers().next().is_some()
    }

    pub(crate) fn changed_immutable_attribute(
        &self,
        current: &Value,
        replacement: &Value,
    ) -> Option<String> {
        self.immutable_pointers()
            .find(|pointer| {
                let at = |resource| {
                    pointer
                        .iter()
                        .try_fold(resource, |value: &Value, name| value.get(name))
                };
                at(current).is_some_and(|existing| at(replacement) != Some(existing))
            })
            .map(|pointer| pointer.join("."))
    }

    pub(crate) fn declare_schemas(&self, resource: &mut Map<String, Value>) {
        let declared = std::iter::once(self.core.id.as_str())
            .chain(
                resource
                    .keys()
                    .map(String::as_str)
                    .filter(|name| name.contains(':')),
            )
            .map(Value::from)
            .collect();
        resource.insert(SCHEMAS.to_owned(), Value::Array(declared));
    }
}

fn pointer<'a>(uri: Option<&'a str>, name: &'a str, sub: Option<&'a str>) -> Vec<&'a str> {
    uri.into_iter().chain([name]).chain(sub).collect()
}

impl AttributeTypes for ResourceSchema {
    fn value_type(&self, path: &AttrPath) -> Option<ValueType> {
        self.find(path).map(|found| value_type(found.target()))
    }

    fn is_core_schema(&self, uri: &str) -> bool {
        self.is_core(uri)
    }
}

pub(crate) fn value_type(attribute: &AttributeDefinition) -> ValueType {
    match attribute.kind {
        AttributeType::String if attribute.case_exact => ValueType::CaseExactString,
        AttributeType::String => ValueType::CaseInsensitiveString,
        AttributeType::Reference => ValueType::CaseExactString,
        AttributeType::Boolean => ValueType::Boolean,
        AttributeType::Decimal | AttributeType::Integer => ValueType::Number,
        AttributeType::DateTime => ValueType::DateTime,
        AttributeType::Binary => ValueType::Binary,
        AttributeType::Complex => ValueType::Complex,
    }
}
