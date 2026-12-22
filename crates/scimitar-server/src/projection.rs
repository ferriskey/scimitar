use std::collections::HashSet;

use scimitar_types::{AttributeDefinition, Returned};
use serde_json::{Map, Value};

use crate::error::ScimError;
use crate::schema::ResourceSchema;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Selector {
    extension: Option<String>,
    attribute: Option<String>,
    sub_attribute: Option<String>,
}

impl Selector {
    fn parse(schema: &ResourceSchema, raw: &str) -> Result<Option<Self>, ScimError> {
        let raw = raw.trim();
        if raw.contains(':') && !schema.is_core(raw) {
            let uri = schema.extension(raw).map(|extension| &extension.id);
            if let Some(uri) = uri {
                return Ok(Some(Self {
                    extension: Some(uri.clone()),
                    attribute: None,
                    sub_attribute: None,
                }));
            }
        }
        let path = raw
            .parse()
            .map_err(|error| ScimError::value(format!("Invalid attribute name: {error}")))?;
        Ok(schema.find(&path).map(|found| Self {
            extension: found.extension.map(str::to_owned),
            attribute: Some(found.attribute.name.clone()),
            sub_attribute: found.sub_attribute.map(|sub| sub.name.clone()),
        }))
    }

    fn concerns(&self, extension: Option<&str>, attribute: &str) -> bool {
        self.extension.as_deref() == extension
            && self
                .attribute
                .as_deref()
                .is_none_or(|selected| selected.eq_ignore_ascii_case(attribute))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Default,
    Only,
    Except,
}

#[derive(Clone, Debug, Default)]
pub struct Projection {
    mode: Mode,
    selectors: Vec<Selector>,
}

impl Projection {
    pub fn all() -> Self {
        Self::default()
    }

    pub(crate) fn none() -> Self {
        Self {
            mode: Mode::Only,
            selectors: Vec::new(),
        }
    }

    pub(crate) fn new(
        schema: &ResourceSchema,
        attributes: &[String],
        excluded: &[String],
    ) -> Result<Self, ScimError> {
        let (mode, names) = match (attributes, excluded) {
            ([], []) => return Ok(Self::default()),
            (names, []) => (Mode::Only, names),
            ([], names) => (Mode::Except, names),
            _ => {
                return Err(ScimError::value(
                    "`attributes` and `excludedAttributes` are mutually exclusive",
                ));
            }
        };
        let selectors = names
            .iter()
            .filter(|name| !name.trim().is_empty())
            .filter_map(|name| Selector::parse(schema, name).transpose())
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(Self {
            mode,
            selectors: selectors.into_iter().collect(),
        })
    }

    pub(crate) fn is_default(&self) -> bool {
        self.mode == Mode::Default
    }

    pub fn includes(&self, core_attribute: &str) -> bool {
        let mut concerned = self
            .selectors
            .iter()
            .filter(|selector| selector.concerns(None, core_attribute));
        match self.mode {
            Mode::Default => true,
            Mode::Only => concerned.next().is_some(),
            Mode::Except => concerned.all(|selector| selector.sub_attribute.is_some()),
        }
    }

    pub(crate) fn apply(
        &self,
        schema: &ResourceSchema,
        resource: Map<String, Value>,
    ) -> Map<String, Value> {
        resource
            .into_iter()
            .filter_map(|(name, value)| {
                let kept = if let Some(attribute) = schema.core_attribute(&name) {
                    self.attribute(None, &name, Some(attribute), value)
                } else {
                    self.extension(schema, &name, value)
                };
                kept.map(|value| (name, value))
            })
            .collect()
    }

    fn extension(&self, schema: &ResourceSchema, uri: &str, value: Value) -> Option<Value> {
        let definition = schema.extension(uri);
        let uri = definition.map_or(uri, |extension| extension.id.as_str());
        let Value::Object(members) = value else {
            return (self.mode != Mode::Only).then_some(value);
        };
        let kept: Map<_, _> = members
            .into_iter()
            .filter_map(|(name, value)| {
                let attribute = definition.and_then(|extension| extension.attribute(&name));
                self.attribute(Some(uri), &name, attribute, value)
                    .map(|value| (name, value))
            })
            .collect();
        (!kept.is_empty()).then_some(Value::Object(kept))
    }

    fn attribute(
        &self,
        extension: Option<&str>,
        name: &str,
        definition: Option<&AttributeDefinition>,
        value: Value,
    ) -> Option<Value> {
        let returned = definition.map_or(Returned::Default, |attribute| attribute.returned);
        if returned == Returned::Never {
            return None;
        }
        let selected: Vec<&Selector> = self
            .selectors
            .iter()
            .filter(|selector| selector.concerns(extension, name))
            .collect();
        let whole = selected
            .iter()
            .any(|selector| selector.sub_attribute.is_none());
        let names_sub = |sub: &str| {
            selected.iter().any(|selector| {
                selector
                    .sub_attribute
                    .as_deref()
                    .is_some_and(|selected| selected.eq_ignore_ascii_case(sub))
            })
        };
        let always = returned == Returned::Always;
        let keeps_attribute = always
            || match self.mode {
                Mode::Default => returned != Returned::Request,
                Mode::Only => !selected.is_empty(),
                Mode::Except => returned != Returned::Request && !whole,
            };
        if !keeps_attribute {
            return None;
        }
        let keeps_sub = |sub: &str| {
            let returned = definition
                .and_then(|attribute| attribute.sub_attribute(sub))
                .map_or(Returned::Default, |attribute| attribute.returned);
            match returned {
                Returned::Never => false,
                Returned::Always => true,
                Returned::Default | Returned::Request => match self.mode {
                    Mode::Only if !whole && !always => names_sub(sub),
                    Mode::Except => returned != Returned::Request && !names_sub(sub),
                    Mode::Default | Mode::Only => returned != Returned::Request,
                },
            }
        };
        retain_sub_attributes(value, &keeps_sub)
    }
}

fn retain_sub_attributes(value: Value, keeps: &impl Fn(&str) -> bool) -> Option<Value> {
    match value {
        Value::Object(members) => {
            let kept: Map<_, _> = members
                .into_iter()
                .filter(|(name, _)| keeps(name))
                .collect();
            (!kept.is_empty()).then_some(Value::Object(kept))
        }
        Value::Array(items) => {
            let kept: Vec<_> = items
                .into_iter()
                .filter_map(|item| retain_sub_attributes(item, keeps))
                .collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        simple => Some(simple),
    }
}
