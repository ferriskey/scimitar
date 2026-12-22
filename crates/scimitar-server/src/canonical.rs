use std::collections::HashSet;

use scimitar_filter::AttrPath;
use scimitar_types::{AttributeDefinition, AttributeType, DateTime, Mutability, Schema};
use serde_json::{Map, Value};

use crate::config::UnknownAttributes;
use crate::error::ScimError;
use crate::schema::{ResourceSchema, SCHEMAS};

type Object = Map<String, Value>;

pub(crate) fn rename_keys(value: Value, names: &[&str]) -> Value {
    let Value::Object(members) = value else {
        return value;
    };
    members
        .into_iter()
        .map(|(key, member)| {
            let canonical = names.iter().find(|name| name.eq_ignore_ascii_case(&key));
            (canonical.map_or(key, |name| (*name).to_owned()), member)
        })
        .collect()
}

pub(crate) fn rename_operation_keys(mut envelope: Value, names: &[&str]) -> Value {
    if let Some(Value::Array(operations)) = envelope.get_mut("Operations") {
        for operation in operations {
            *operation = rename_keys(operation.take(), names);
        }
    }
    envelope
}

pub(crate) struct Canonicalizer<'a> {
    pub(crate) schema: &'a ResourceSchema,
    pub(crate) unknown: UnknownAttributes,
}

impl Canonicalizer<'_> {
    pub(crate) fn resource(&self, body: Value) -> Result<Object, ScimError> {
        let Value::Object(members) = body else {
            return Err(ScimError::syntax("The resource must be a JSON object"));
        };
        let mut resource = Object::new();
        let mut declares_core = false;
        for (name, value) in members {
            if value.is_null() {
                continue;
            }
            if name.eq_ignore_ascii_case(SCHEMAS) {
                declares_core = self.declares_core(&value)?;
            } else if let Some(extension) = self.schema.extension(&name) {
                if let Some(attributes) = self.object(&extension.attributes, value, &name)? {
                    insert_once(&mut resource, &extension.id, attributes)?;
                }
            } else {
                self.top_level(&mut resource, name, value)?;
            }
        }
        if !declares_core {
            let core = &self.schema.core().id;
            return Err(ScimError::syntax(format!(
                "`schemas` must contain `{core}`"
            )));
        }
        self.require(&resource)?;
        self.schema.declare_schemas(&mut resource);
        Ok(resource)
    }

    fn declares_core(&self, schemas: &Value) -> Result<bool, ScimError> {
        let uris: Option<Vec<&str>> = schemas
            .as_array()
            .and_then(|uris| uris.iter().map(Value::as_str).collect());
        uris.map(|uris| uris.into_iter().any(|uri| self.schema.is_core(uri)))
            .ok_or_else(|| ScimError::syntax("`schemas` must be an array of URIs"))
    }

    fn top_level(
        &self,
        resource: &mut Object,
        name: String,
        value: Value,
    ) -> Result<(), ScimError> {
        let path: Option<AttrPath> = name.parse().ok();
        let in_registered_schema = path
            .as_ref()
            .and_then(AttrPath::schema)
            .is_some_and(|uri| self.schema.is_registered(uri));
        let qualified = path.as_ref().and_then(|path| self.schema.find(path));
        if let Some(attribute) = self.schema.core_attribute(&name) {
            if let Some(value) = self.assigned(attribute, value)? {
                insert_once(resource, &attribute.name, value)?;
            }
            Ok(())
        } else if !name.contains(':') {
            self.unknown(&name)
        } else if let Some(found) = qualified.filter(|found| found.sub_attribute.is_none()) {
            let Some(value) = self.assigned(found.attribute, value)? else {
                return Ok(());
            };
            match found.extension {
                Some(uri) => {
                    let container = resource
                        .entry(uri)
                        .or_insert_with(|| Value::Object(Object::new()));
                    match container {
                        Value::Object(members) => {
                            insert_once(members, &found.attribute.name, value)
                        }
                        _ => Err(ScimError::syntax(format!("`{uri}` must be an object"))),
                    }
                }
                None => insert_once(resource, &found.attribute.name, value),
            }
        } else if in_registered_schema {
            self.unknown(&name)
        } else {
            insert_once(resource, &name, value)
        }
    }

    fn assigned(
        &self,
        attribute: &AttributeDefinition,
        value: Value,
    ) -> Result<Option<Value>, ScimError> {
        if attribute.mutability == Mutability::ReadOnly {
            Ok(None)
        } else {
            self.value(attribute, value)
        }
    }

    pub(crate) fn unknown(&self, name: &str) -> Result<(), ScimError> {
        match self.unknown {
            UnknownAttributes::Ignore => Ok(()),
            UnknownAttributes::Reject => Err(ScimError::syntax(format!(
                "`{name}` is not an attribute of {}",
                self.schema.name()
            ))),
        }
    }

    pub(crate) fn value(
        &self,
        attribute: &AttributeDefinition,
        value: Value,
    ) -> Result<Option<Value>, ScimError> {
        if !attribute.multi_valued || value.is_null() {
            return self.element(attribute, value);
        }
        let Value::Array(items) = value else {
            return Err(mismatch(attribute, "an array"));
        };
        let mut elements = Vec::with_capacity(items.len());
        for item in items {
            elements.extend(self.element(attribute, item)?);
        }
        if elements
            .iter()
            .filter(|element| is_primary(element))
            .count()
            > 1
        {
            return Err(ScimError::value(format!(
                "`{}` has more than one primary value",
                attribute.name
            )));
        }
        Ok((!elements.is_empty()).then_some(Value::Array(elements)))
    }

    pub(crate) fn element(
        &self,
        attribute: &AttributeDefinition,
        value: Value,
    ) -> Result<Option<Value>, ScimError> {
        let checked = match (attribute.kind, value) {
            (_, Value::Null) => return Ok(None),
            (AttributeType::Complex, value) => {
                return self.object(&attribute.sub_attributes, value, &attribute.name);
            }
            (AttributeType::Boolean, Value::String(text)) => {
                if text.eq_ignore_ascii_case("true") {
                    Value::Bool(true)
                } else if text.eq_ignore_ascii_case("false") {
                    Value::Bool(false)
                } else {
                    return Err(mismatch(attribute, "a boolean"));
                }
            }
            (AttributeType::Boolean, value @ Value::Bool(_)) => value,
            (AttributeType::Boolean, _) => return Err(mismatch(attribute, "a boolean")),
            (AttributeType::Integer, value) if value.is_i64() || value.is_u64() => value,
            (AttributeType::Integer, _) => return Err(mismatch(attribute, "an integer")),
            (AttributeType::Decimal, value @ Value::Number(_)) => value,
            (AttributeType::Decimal, _) => return Err(mismatch(attribute, "a number")),
            (AttributeType::DateTime, Value::String(text)) => {
                if text.parse::<DateTime>().is_err() {
                    return Err(mismatch(attribute, "a dateTime"));
                }
                Value::String(text)
            }
            (_, value @ Value::String(_)) => value,
            _ => return Err(mismatch(attribute, "a string")),
        };
        Ok(Some(checked))
    }

    fn object(
        &self,
        attributes: &[AttributeDefinition],
        value: Value,
        name: &str,
    ) -> Result<Option<Value>, ScimError> {
        let Value::Object(members) = value else {
            return Err(ScimError::value(format!("`{name}` must be an object")));
        };
        let mut object = Object::new();
        for (key, member) in members {
            if member.is_null() {
                continue;
            }
            let known = attributes
                .iter()
                .find(|attribute| attribute.name.eq_ignore_ascii_case(&key));
            match known {
                Some(attribute) => {
                    if let Some(member) = self.assigned(attribute, member)? {
                        insert_once(&mut object, &attribute.name, member)?;
                    }
                }
                None => {
                    let separator = if name.contains(':') { ':' } else { '.' };
                    self.unknown(&format!("{name}{separator}{key}"))?;
                }
            }
        }
        Ok((!object.is_empty()).then_some(Value::Object(object)))
    }

    pub(crate) fn require(&self, resource: &Object) -> Result<(), ScimError> {
        let core = self
            .schema
            .core()
            .attributes
            .iter()
            .find(|attribute| is_missing(attribute, Some(resource)));
        if let Some(attribute) = core {
            return Err(required(&attribute.name));
        }
        for extension in self.schema.extensions() {
            let Schema { id, attributes, .. } = &extension.schema;
            let members = resource.get(id).and_then(Value::as_object);
            if members.is_none() && !extension.required {
                continue;
            }
            if extension.required && members.is_none() {
                return Err(required(id));
            }
            if let Some(attribute) = attributes.iter().find(|a| is_missing(a, members)) {
                return Err(required(&format!("{id}:{}", attribute.name)));
            }
        }
        Ok(())
    }
}

fn is_missing(attribute: &AttributeDefinition, members: Option<&Object>) -> bool {
    attribute.required
        && attribute.mutability != Mutability::ReadOnly
        && members
            .and_then(|members| members.get(&attribute.name))
            .is_none_or(|value| value.as_str().is_some_and(|text| text.trim().is_empty()))
}

fn required(name: &str) -> ScimError {
    ScimError::value(format!("`{name}` is required"))
}

fn mismatch(attribute: &AttributeDefinition, expected: &str) -> ScimError {
    ScimError::value(format!("`{}` must be {expected}", attribute.name))
}

fn insert_once(object: &mut Object, name: &str, value: Value) -> Result<(), ScimError> {
    match object.insert(name.to_owned(), value) {
        None => Ok(()),
        Some(_) => Err(repeated(name)),
    }
}

pub(crate) fn refuse_repeated_names(object: &Object) -> Result<(), ScimError> {
    let mut seen = HashSet::new();
    match object
        .keys()
        .find(|name| !seen.insert(name.to_ascii_lowercase()))
    {
        Some(name) => Err(repeated(name)),
        None => Ok(()),
    }
}

fn repeated(name: &str) -> ScimError {
    ScimError::syntax(format!("`{name}` is present more than once"))
}

pub(crate) fn is_primary(element: &Value) -> bool {
    element.get("primary") == Some(&Value::Bool(true))
}
