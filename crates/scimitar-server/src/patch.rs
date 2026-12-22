use std::collections::HashMap;
use std::sync::Arc;

use scimitar_filter::{
    AttrPath, AttributeTest, CompValue, CompareOp, Expr, PatchPath, ValueFilter,
};
use scimitar_types::{
    AttributeDefinition, AttributeType, Mutability, PatchOp, PatchOperation, PatchRequest, Resource,
};
use serde_json::{Map, Value};

use crate::budget::{Budget, element_count};
use crate::canonical::{Canonicalizer, is_primary, refuse_repeated_names};
use crate::config::{ServerConfig, UnknownAttributes};
use crate::error::{ProviderError, ScimError};
use crate::filter::{Bound, bind_selector};
use crate::schema::{AttributeRef, ResourceSchema, SCHEMAS, VALUE};

type Object = Map<String, Value>;

#[derive(Clone, Debug, PartialEq)]
pub enum PatchTarget {
    Extension(String),
    Unregistered(AttrPath),
    Attribute(AttrPath),
    Elements {
        path: AttrPath,
        filter: Option<ValueFilter>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatchAction {
    pub op: PatchOp,
    pub target: PatchTarget,
    pub value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatchOutcome<R> {
    Unchanged,
    Changed(R),
}

#[derive(Clone, Debug)]
pub struct Patch {
    schema: Arc<ResourceSchema>,
    budget: Arc<Budget>,
    actions: Vec<PatchAction>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadOnly {
    Reject,
    Ignore,
}

struct Compiler<'a> {
    canonicalizer: Canonicalizer<'a>,
    limits: scimitar_filter::Limits,
    actions: Vec<PatchAction>,
}

impl Patch {
    pub(crate) fn compile(
        schema: &Arc<ResourceSchema>,
        request: &PatchRequest,
        config: &ServerConfig,
        budget: &Arc<Budget>,
    ) -> Result<Self, ScimError> {
        if request.operations.is_empty() {
            return Err(ScimError::syntax("`Operations` must not be empty"));
        }
        if request.operations.len() > config.max_patch_operations {
            return Err(ScimError::too_large(format!(
                "The number of PATCH operations exceeds the maximum ({})",
                config.max_patch_operations
            )));
        }
        let mut compiler = Compiler {
            canonicalizer: Canonicalizer {
                schema,
                unknown: config.unknown_attributes,
            },
            limits: config.filter_limits,
            actions: Vec::with_capacity(request.operations.len()),
        };
        for operation in &request.operations {
            compiler.operation(operation)?;
        }
        Ok(Self {
            schema: Arc::clone(schema),
            budget: Arc::clone(budget),
            actions: compiler.actions,
        })
    }

    pub fn actions(&self) -> &[PatchAction] {
        &self.actions
    }

    pub fn apply<R: Resource>(&self, current: &R) -> Result<PatchOutcome<R>, ProviderError> {
        let before = serde_json::to_value(current).map_err(ProviderError::internal)?;
        self.budget.spend(element_count(&before))?;
        let Value::Object(mut before) = before else {
            return Err(ProviderError::internal("a resource is not a JSON object"));
        };
        self.schema.declare_schemas(&mut before);

        let mut after = before.clone();
        for action in &self.actions {
            self.apply_action(&mut after, action)?;
        }
        after.retain(|name, value| !(name.contains(':') && is_unassigned(value)));
        self.schema.declare_schemas(&mut after);
        if after == before {
            return Ok(PatchOutcome::Unchanged);
        }
        serde_json::from_value(Value::Object(after))
            .map(PatchOutcome::Changed)
            .map_err(|error| ProviderError::InvalidValue(error.to_string()))
    }

    fn apply_action(
        &self,
        resource: &mut Object,
        action: &PatchAction,
    ) -> Result<(), ProviderError> {
        let path = match &action.target {
            PatchTarget::Extension(uri) => {
                resource.remove(uri);
                return Ok(());
            }
            PatchTarget::Unregistered(path) => {
                self.budget
                    .spend(resource.values().map(element_count).sum())?;
                return apply_to_unregistered(resource, path, action.op, action.value.as_ref());
            }
            PatchTarget::Attribute(path) | PatchTarget::Elements { path, .. } => path,
        };
        let found = self
            .schema
            .find(path)
            .ok_or_else(|| ProviderError::internal("a compiled path is not defined"))?;
        let Some(container) = container(resource, found.extension, action.op) else {
            return Ok(());
        };
        let name = &found.attribute.name;
        let filter = match &action.target {
            PatchTarget::Elements { filter, .. } => filter.as_ref(),
            _ => None,
        };
        let terms = filter.map_or(1, ValueFilter::term_count);
        let existing = container.get(name).map_or(0, element_count);
        self.budget
            .spend(1 + existing * terms + action.value.as_ref().map_or(0, element_count))?;

        let frozen = (found.attribute.mutability == Mutability::Immutable)
            .then(|| container.get(name).cloned())
            .flatten();
        match (&action.target, found.sub_attribute) {
            (PatchTarget::Elements { .. }, _) => {
                self.apply_to_elements(container, found, filter, action.op, action.value.as_ref())?;
            }
            (_, None) => set(container, found.attribute, action.op, action.value.as_ref())?,
            (_, Some(sub)) => {
                let mut parent = match container.remove(name) {
                    Some(Value::Object(parent)) => parent,
                    _ => Object::new(),
                };
                set(&mut parent, sub, action.op, action.value.as_ref())?;
                if !parent.is_empty() {
                    container.insert(name.clone(), Value::Object(parent));
                }
            }
        }
        if frozen.is_some() && container.get(name) != frozen.as_ref() {
            return Err(immutable(name));
        }
        Ok(())
    }

    fn apply_to_elements(
        &self,
        container: &mut Object,
        found: AttributeRef<'_>,
        filter: Option<&ValueFilter>,
        op: PatchOp,
        value: Option<&Value>,
    ) -> Result<(), ProviderError> {
        let name = &found.attribute.name;
        let parent = AttrPath::new(
            name.parse()
                .map_err(|_| ProviderError::internal("an attribute name is not valid"))?,
        );
        let mut elements = match container.remove(name) {
            Some(Value::Array(elements)) => elements,
            _ => Vec::new(),
        };
        let mut selected = match filter {
            Some(filter) => filter.positions(&elements, &parent, self.schema.as_ref())?,
            None => (0..elements.len()).collect(),
        };

        if selected.is_empty() && op != PatchOp::Remove {
            let seed = match (filter, op) {
                (None, _) => Some(Object::new()),
                (Some(filter), PatchOp::Add) => element_described_by(filter),
                (Some(_), _) => None,
            };
            let seed = seed.ok_or_else(|| {
                ProviderError::NoTarget(format!("No value of `{name}` matches the path"))
            })?;
            selected.push(elements.len());
            elements.push(Value::Object(seed));
        }
        if let (Some(value), [_, copies @ ..]) = (value, selected.as_slice())
            && !copies.is_empty()
        {
            self.budget
                .spend(copies.len().saturating_mul(value.to_string().len()))?;
        }

        match (op, found.sub_attribute) {
            (PatchOp::Remove, None) => {
                let mut index = 0;
                elements.retain(|_| {
                    let keep = selected.binary_search(&index).is_err();
                    index += 1;
                    keep
                });
            }
            (_, sub) => {
                for index in &selected {
                    let Some(element) = elements.get_mut(*index) else {
                        continue;
                    };
                    match (sub, value) {
                        (Some(sub), value) => {
                            if let Value::Object(members) = element {
                                set(members, sub, op, value)?;
                            }
                        }
                        (None, Some(value)) if op == PatchOp::Add => {
                            overlay(element, value, found.attribute);
                        }
                        (None, Some(value)) => *element = value.clone(),
                        (None, None) => {}
                    }
                }
                let sets_primary = match (sub, value) {
                    (Some(sub), Some(value)) => {
                        sub.name == "primary" && *value == Value::Bool(true)
                    }
                    (None, Some(value)) => is_primary(value),
                    (_, None) => false,
                };
                if sets_primary {
                    keep_one_primary(&mut elements, &selected, name)?;
                }
                elements.retain(|element| !is_unassigned(element));
            }
        }
        if !elements.is_empty() {
            container.insert(name.clone(), Value::Array(elements));
        }
        Ok(())
    }
}

fn container<'r>(
    resource: &'r mut Object,
    extension: Option<&str>,
    op: PatchOp,
) -> Option<&'r mut Object> {
    let Some(uri) = extension else {
        return Some(resource);
    };
    if op != PatchOp::Remove && !resource.contains_key(uri) {
        resource.insert(uri.to_owned(), Value::Object(Object::new()));
    }
    resource.get_mut(uri).and_then(Value::as_object_mut)
}

fn existing_name(object: &Object, name: &str) -> Option<String> {
    object
        .keys()
        .find(|existing| existing.eq_ignore_ascii_case(name))
        .cloned()
}

fn apply_to_unregistered(
    resource: &mut Object,
    path: &AttrPath,
    op: PatchOp,
    value: Option<&Value>,
) -> Result<(), ProviderError> {
    let whole = path.to_string();
    let schema = path.schema().unwrap_or_default();
    let existing_whole = existing_name(resource, &whole);
    let existing_schema = existing_name(resource, schema);
    let names_the_extension = existing_whole.is_some()
        || (existing_schema.is_none() && value.is_none_or(Value::is_object));
    if names_the_extension {
        let uri = existing_whole.unwrap_or(whole);
        return change_extension(resource, uri, op, value);
    }

    let uri = existing_schema.unwrap_or_else(|| schema.to_owned());
    let Some(mut object) = container(resource, Some(&uri), op) else {
        return Ok(());
    };
    let mut name = path.name();
    if let Some(sub) = path.sub_attribute() {
        let parent = existing_name(object, name.as_str()).unwrap_or_else(|| name.to_string());
        if op != PatchOp::Remove {
            object
                .entry(parent.clone())
                .or_insert_with(|| Value::Object(Object::new()));
        }
        let Some(Value::Object(members)) = object.get_mut(&parent) else {
            return Ok(());
        };
        object = members;
        name = sub;
    }
    let name = existing_name(object, name.as_str()).unwrap_or_else(|| name.to_string());
    match (op, value) {
        (PatchOp::Remove, Some(removed)) => remove_elements(object, &name, removed)?,
        (_, None) => {
            object.remove(&name);
        }
        (_, Some(value)) => {
            if let (PatchOp::Add, Some(Value::Array(existing)), Value::Array(added)) =
                (op, object.get_mut(&name), value)
            {
                let known = existing.clone();
                let known = ElementIndex::of(&known);
                let is_new = |element: &&Value| known.position_of(element).is_none();
                existing.extend(added.iter().filter(is_new).cloned());
            } else {
                object.insert(name, value.clone());
            }
        }
    }
    Ok(())
}

fn change_extension(
    resource: &mut Object,
    uri: String,
    op: PatchOp,
    value: Option<&Value>,
) -> Result<(), ProviderError> {
    let changes = match (op, value) {
        (PatchOp::Remove, _) | (_, None) => {
            resource.remove(&uri);
            return Ok(());
        }
        (_, Some(Value::Object(changes))) => changes,
        _ => {
            return Err(ProviderError::InvalidValue(format!(
                "`{uri}` must be an object"
            )));
        }
    };
    let extension = resource
        .entry(uri)
        .or_insert_with(|| Value::Object(Object::new()));
    if let Value::Object(extension) = extension {
        for (name, value) in changes {
            if value.is_null() {
                extension.remove(name);
            } else {
                extension.insert(name.clone(), value.clone());
            }
        }
    }
    Ok(())
}

fn set(
    object: &mut Object,
    attribute: &AttributeDefinition,
    op: PatchOp,
    value: Option<&Value>,
) -> Result<(), ProviderError> {
    let name = &attribute.name;
    let (op, value) = match (op, value) {
        (PatchOp::Remove, Some(removed)) if attribute.multi_valued => {
            return remove_elements(object, name, removed);
        }
        (PatchOp::Add | PatchOp::Replace, Some(value)) => (op, value),
        _ => return unset(object, attribute),
    };
    if attribute.multi_valued {
        if op == PatchOp::Add && attribute.mutability != Mutability::Immutable {
            return add_elements(object, attribute, value);
        }
    } else if let (Value::Object(incoming), AttributeType::Complex) = (value, attribute.kind) {
        let mut merged = match object.get(name) {
            Some(Value::Object(existing)) => existing.clone(),
            _ => Object::new(),
        };
        for (key, value) in incoming {
            match attribute.sub_attribute(key) {
                Some(sub) => set(&mut merged, sub, PatchOp::Replace, Some(value))?,
                None => {
                    merged.insert(key.clone(), value.clone());
                }
            }
        }
        return assign(object, attribute, Value::Object(merged));
    }
    assign(object, attribute, value.clone())
}

fn assign(
    object: &mut Object,
    attribute: &AttributeDefinition,
    value: Value,
) -> Result<(), ProviderError> {
    let is_frozen = attribute.mutability == Mutability::Immutable
        && object
            .get(&attribute.name)
            .is_some_and(|existing| *existing != value);
    if is_frozen {
        return Err(immutable(&attribute.name));
    }
    object.insert(attribute.name.clone(), value);
    Ok(())
}

fn unset(object: &mut Object, attribute: &AttributeDefinition) -> Result<(), ProviderError> {
    if attribute.required {
        return Err(ProviderError::Mutability(format!(
            "`{}` is required and cannot be removed",
            attribute.name
        )));
    }
    if attribute.mutability == Mutability::Immutable && object.contains_key(&attribute.name) {
        return Err(immutable(&attribute.name));
    }
    object.remove(&attribute.name);
    Ok(())
}

fn immutable(name: &str) -> ProviderError {
    ProviderError::Mutability(format!("`{name}` is immutable"))
}

fn remove_elements(object: &mut Object, name: &str, removed: &Value) -> Result<(), ProviderError> {
    let Some(Value::Array(existing)) = object.get_mut(name) else {
        return Ok(());
    };
    let removed = ElementIndex::of(removed.as_array().map(Vec::as_slice).unwrap_or_default());
    existing.retain(|element| removed.position_of(element).is_none());
    if existing.is_empty() {
        object.remove(name);
    }
    Ok(())
}

fn add_elements(
    object: &mut Object,
    attribute: &AttributeDefinition,
    added: &Value,
) -> Result<(), ProviderError> {
    let mut elements = match object.remove(&attribute.name) {
        Some(Value::Array(existing)) => existing,
        _ => Vec::new(),
    };
    let existing = elements.clone();
    let mut index = ElementIndex::of(&existing);
    let mut primaries = Vec::new();
    for incoming in added.as_array().into_iter().flatten() {
        match index.position_of(incoming) {
            Some(position) => {
                if let Some(element) = elements.get_mut(position) {
                    overlay(element, incoming, attribute);
                }
                primaries.extend(is_primary(incoming).then_some(position));
            }
            None => {
                index.insert(elements.len(), incoming);
                primaries.extend(is_primary(incoming).then_some(elements.len()));
                elements.push(incoming.clone());
            }
        }
    }
    keep_one_primary(&mut elements, &primaries, &attribute.name)?;
    if !elements.is_empty() {
        object.insert(attribute.name.clone(), Value::Array(elements));
    }
    Ok(())
}

fn overlay(element: &mut Value, incoming: &Value, attribute: &AttributeDefinition) {
    let (Value::Object(element), Value::Object(incoming)) = (element, incoming) else {
        return;
    };
    for (name, value) in incoming {
        let is_immutable = attribute
            .sub_attribute(name)
            .is_some_and(|sub| sub.mutability == Mutability::Immutable);
        if !is_immutable || !element.contains_key(name) {
            element.insert(name.clone(), value.clone());
        }
    }
}

fn keep_one_primary(
    elements: &mut [Value],
    touched: &[usize],
    name: &str,
) -> Result<(), ProviderError> {
    let mut preferred = touched
        .iter()
        .copied()
        .filter(|index| elements.get(*index).is_some_and(is_primary));
    let Some(kept) = preferred.next() else {
        return Ok(());
    };
    if preferred.any(|other| other != kept) {
        return Err(ProviderError::InvalidValue(format!(
            "`{name}` has more than one primary value"
        )));
    }
    for (index, element) in elements.iter_mut().enumerate() {
        if index != kept
            && is_primary(element)
            && let Value::Object(members) = element
        {
            members.insert("primary".to_owned(), Value::Bool(false));
        }
    }
    Ok(())
}

#[derive(Default)]
struct ElementIndex<'e> {
    by_value: HashMap<&'e str, SameValue>,
    others: HashMap<String, usize>,
}

struct SameValue {
    first: usize,
    untyped: Option<usize>,
    by_type: HashMap<String, usize>,
}

impl<'e> ElementIndex<'e> {
    fn of(elements: &'e [Value]) -> Self {
        let mut index = Self::default();
        for (position, element) in elements.iter().enumerate() {
            index.insert(position, element);
        }
        index
    }

    fn insert(&mut self, position: usize, element: &'e Value) {
        let Some(value) = element.get(VALUE).and_then(Value::as_str) else {
            self.others.entry(element.to_string()).or_insert(position);
            return;
        };
        let same_value = self.by_value.entry(value).or_insert_with(|| SameValue {
            first: position,
            untyped: None,
            by_type: HashMap::new(),
        });
        match kind(element) {
            Some(kind) => {
                same_value.by_type.entry(kind).or_insert(position);
            }
            None => {
                same_value.untyped.get_or_insert(position);
            }
        }
    }

    fn position_of(&self, element: &Value) -> Option<usize> {
        let Some(value) = element.get(VALUE).and_then(Value::as_str) else {
            return self.others.get(&element.to_string()).copied();
        };
        let same_value = self.by_value.get(value)?;
        match kind(element) {
            Some(kind) => same_value
                .by_type
                .get(&kind)
                .copied()
                .or(same_value.untyped),
            None => Some(same_value.first),
        }
    }
}

fn kind(element: &Value) -> Option<String> {
    element
        .get("type")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
}

fn is_unassigned(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(members) => members.is_empty(),
        _ => false,
    }
}

fn element_described_by(filter: &ValueFilter) -> Option<Object> {
    match filter {
        Expr::Term(AttributeTest::Compare {
            path,
            op: CompareOp::Equal,
            value,
        }) => {
            let value = match value {
                CompValue::String(text) => Value::from(text.as_str()),
                CompValue::Boolean(flag) => Value::from(*flag),
                CompValue::Number(number) => Value::Number(number.clone()),
                CompValue::Null => return None,
            };
            Some(Object::from_iter([(path.name().to_string(), value)]))
        }
        Expr::And(operands) => {
            let mut element = Object::new();
            for operand in operands {
                element.extend(element_described_by(operand)?);
            }
            Some(element)
        }
        _ => None,
    }
}

impl Compiler<'_> {
    fn operation(&mut self, operation: &PatchOperation) -> Result<(), ScimError> {
        let op = operation.op;
        if op != PatchOp::Remove && operation.value.is_none() {
            return Err(ScimError::value(
                "`value` is required by `add` and `replace`",
            ));
        }
        match (&operation.path, &operation.value) {
            (Some(path), value) => self.targeted(op, path, value.clone(), ReadOnly::Reject),
            (None, _) if op == PatchOp::Remove => Err(ScimError::bad_request(
                scimitar_types::ScimType::NoTarget,
                "`path` is required by `remove`",
            )),
            (None, Some(Value::Object(attributes))) => {
                refuse_repeated_names(attributes)?;
                for (name, value) in attributes {
                    self.targeted(op, name, Some(value.clone()), ReadOnly::Ignore)?;
                }
                Ok(())
            }
            (None, _) => Err(ScimError::value(
                "`value` must be an object when `path` is omitted",
            )),
        }
    }

    fn targeted(
        &mut self,
        op: PatchOp,
        raw: &str,
        value: Option<Value>,
        read_only: ReadOnly,
    ) -> Result<(), ScimError> {
        if raw.eq_ignore_ascii_case(SCHEMAS) {
            return Ok(());
        }
        let schema = self.canonicalizer.schema;
        if let Some(extension) = schema.extension(raw) {
            return self.extension(op, &extension.id, value, read_only);
        }
        let path = PatchPath::parse(raw, self.limits)
            .map_err(|error| ScimError::path(format!("Invalid path: {error}")))?;
        let (attribute_path, filter, selected_sub) = match path {
            PatchPath::Attribute(path) => (path, None, None),
            PatchPath::Value {
                selector,
                sub_attribute,
            } => (selector.path, Some(selector.filter), sub_attribute),
        };
        let full_path = match selected_sub {
            Some(sub) => attribute_path.with_sub_attribute(sub),
            None => attribute_path,
        };
        let Some(found) = schema.find(&full_path) else {
            return self.undefined(op, raw, full_path, filter.is_some(), value);
        };
        self.defined(op, raw, found, filter, value, read_only)
    }

    fn defined(
        &mut self,
        op: PatchOp,
        raw: &str,
        found: AttributeRef<'_>,
        filter: Option<ValueFilter>,
        value: Option<Value>,
        read_only: ReadOnly,
    ) -> Result<(), ScimError> {
        if found.is_read_only() {
            return match read_only {
                ReadOnly::Ignore => Ok(()),
                ReadOnly::Reject => Err(ScimError::mutability(format!("`{raw}` is readOnly"))),
            };
        }

        let merges = op != PatchOp::Remove
            && filter.is_none()
            && !found.target().multi_valued
            && found.target().kind == AttributeType::Complex
            && found.target().mutability != Mutability::Immutable;
        let value = match value {
            Some(value) if merges => match object_of(found.target(), value) {
                Value::Object(members) => return self.merged(op, raw, found, members),
                other => Some(other),
            },
            value => value,
        };

        let filter = match filter {
            None => None,
            Some(_) if !found.attribute.multi_valued => {
                return Err(ScimError::path(format!("`{raw}` is not multi-valued")));
            }
            Some(filter) => match bind_selector(&filter, found.attribute)? {
                Bound::Expr(filter) => Some(filter),
                Bound::Constant(_) => {
                    return Err(ScimError::path(format!("`{raw}` selects nothing")));
                }
            },
        };
        let selects_elements =
            filter.is_some() || (found.attribute.multi_valued && found.sub_attribute.is_some());
        let names_elements_to_remove =
            op == PatchOp::Remove && value.as_ref().is_some_and(|value| !value.is_null());
        let value = match value {
            Some(value) => self.value(found, value, filter.is_some())?,
            None => None,
        };
        if names_elements_to_remove && value.is_none() {
            return Ok(());
        }
        let target_is_blank = value
            .as_ref()
            .and_then(Value::as_str)
            .is_some_and(|text| text.trim().is_empty());
        if found.target().required && target_is_blank {
            return Err(ScimError::value(format!("`{raw}` is required")));
        }
        let op = match (op, &value) {
            (PatchOp::Add, None) => return Ok(()),
            (PatchOp::Replace, None) => PatchOp::Remove,
            (op, _) => op,
        };
        let path = found
            .path()
            .ok_or_else(|| ScimError::path(format!("`{raw}` is not a usable path")))?;
        let target = if selects_elements {
            PatchTarget::Elements { path, filter }
        } else {
            PatchTarget::Attribute(path)
        };
        self.actions.push(PatchAction { op, target, value });
        Ok(())
    }

    fn merged(
        &mut self,
        op: PatchOp,
        raw: &str,
        found: AttributeRef<'_>,
        members: Object,
    ) -> Result<(), ScimError> {
        refuse_repeated_names(&members)?;
        for (name, value) in members {
            let path = format!("{raw}.{name}");
            match found.attribute.sub_attribute(&name) {
                Some(sub) => {
                    let found = AttributeRef {
                        sub_attribute: Some(sub),
                        ..found
                    };
                    self.defined(op, &path, found, None, Some(value), ReadOnly::Ignore)?;
                }
                None if value.is_null() => {}
                None => self.canonicalizer.unknown(&path)?,
            }
        }
        Ok(())
    }

    fn value(
        &self,
        found: AttributeRef<'_>,
        value: Value,
        is_filtered: bool,
    ) -> Result<Option<Value>, ScimError> {
        let target = found.target();
        if is_filtered && found.sub_attribute.is_none() {
            return self.canonicalizer.element(target, first_of_one(value));
        }
        if target.multi_valued {
            let value = match value {
                value @ (Value::Array(_) | Value::Null) => value,
                single => Value::Array(vec![single]),
            };
            return self.canonicalizer.value(target, value);
        }
        if target.kind != AttributeType::Complex {
            return self.canonicalizer.value(target, value);
        }
        self.canonicalizer.value(target, object_of(target, value))
    }

    fn extension(
        &mut self,
        op: PatchOp,
        uri: &str,
        value: Option<Value>,
        read_only: ReadOnly,
    ) -> Result<(), ScimError> {
        match value {
            Some(Value::Object(attributes)) if op != PatchOp::Remove => {
                refuse_repeated_names(&attributes)?;
                for (name, value) in attributes {
                    self.targeted(op, &format!("{uri}:{name}"), Some(value), read_only)?;
                }
                Ok(())
            }
            Some(Value::Null) | None => {
                let is_required = self
                    .canonicalizer
                    .schema
                    .extensions()
                    .iter()
                    .any(|extension| extension.required && extension.schema.id == uri);
                if is_required {
                    return Err(ScimError::mutability(format!(
                        "`{uri}` is required and cannot be removed"
                    )));
                }
                self.actions.push(PatchAction {
                    op: PatchOp::Remove,
                    target: PatchTarget::Extension(uri.to_owned()),
                    value: None,
                });
                Ok(())
            }
            Some(_) => Err(ScimError::value(format!("`{uri}` must be an object"))),
        }
    }

    fn undefined(
        &mut self,
        op: PatchOp,
        raw: &str,
        path: AttrPath,
        is_filtered: bool,
        value: Option<Value>,
    ) -> Result<(), ScimError> {
        let schema = self.canonicalizer.schema;
        let is_unregistered = path.schema().is_some_and(|uri| !schema.is_registered(uri));
        let value = value.filter(|value| !value.is_null());
        if is_unregistered && !is_filtered {
            let op = if value.is_none() { PatchOp::Remove } else { op };
            self.actions.push(PatchAction {
                op,
                target: PatchTarget::Unregistered(path),
                value,
            });
            return Ok(());
        }
        match self.canonicalizer.unknown {
            UnknownAttributes::Ignore => Ok(()),
            UnknownAttributes::Reject if value.is_none() && op != PatchOp::Remove => Ok(()),
            UnknownAttributes::Reject => Err(ScimError::path(format!(
                "`{raw}` is not an attribute of {}",
                schema.name()
            ))),
        }
    }
}

fn object_of(attribute: &AttributeDefinition, value: Value) -> Value {
    match first_of_one(value) {
        Value::String(text) if attribute.sub_attribute(VALUE).is_some() => {
            Value::Object(Object::from_iter([(VALUE.to_owned(), Value::String(text))]))
        }
        other => other,
    }
}

fn first_of_one(value: Value) -> Value {
    match value {
        Value::Array(mut items) if items.len() == 1 => items.remove(0),
        other => other,
    }
}
