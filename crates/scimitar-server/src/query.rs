use std::cmp::Ordering;
use std::sync::Arc;

use scimitar_filter::{AttrPath, AttributeTypes, Filter, ValueType, compare};
use scimitar_types::{Resource, SearchRequest, SortOrder};
use serde_json::Value;

use crate::budget::{Budget, element_count};
use crate::canonical::is_primary;
use crate::config::ServerConfig;
use crate::error::{ProviderError, ScimError};
use crate::filter::{Bound, Undefined, parse_and_bind};
use crate::projection::Projection;
use crate::provider::Page;
use crate::schema::{AttributeRef, ResourceSchema, VALUE, value_type};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    pub by: AttrPath,
    pub order: SortOrder,
}

#[derive(Clone, Debug)]
pub struct ListQuery {
    schema: Arc<ResourceSchema>,
    filter: Option<Filter>,
    matches_nothing: bool,
    budget: Arc<Budget>,
    sort: Option<Sort>,
    start_index: usize,
    count: usize,
    projection: Projection,
}

impl ListQuery {
    pub(crate) fn for_type(
        schema: &Arc<ResourceSchema>,
        request: &SearchRequest,
        config: &ServerConfig,
    ) -> Result<Self, ScimError> {
        let sort = match &request.sort_by {
            Some(by) => Some(Sort {
                by: sort_path(schema, by)?,
                order: request.sort_order.unwrap_or_default(),
            }),
            None => None,
        };
        Self::build(schema, request, config, Undefined::Reject, sort)
    }

    pub(crate) fn for_any_type(
        schema: &Arc<ResourceSchema>,
        request: &SearchRequest,
        config: &ServerConfig,
    ) -> Result<Self, ScimError> {
        Self::build(schema, request, config, Undefined::NeverPresent, None)
    }

    fn build(
        schema: &Arc<ResourceSchema>,
        request: &SearchRequest,
        config: &ServerConfig,
        undefined: Undefined,
        sort: Option<Sort>,
    ) -> Result<Self, ScimError> {
        let bound = match &request.filter {
            Some(raw) => parse_and_bind(raw, config.filter_limits, schema, undefined)?,
            None => Bound::Constant(true),
        };
        let (filter, matches_nothing) = match bound {
            Bound::Expr(filter) => (Some(filter), false),
            Bound::Constant(matches_all) => (None, !matches_all),
        };
        let requested = request.count.map_or(config.max_results, |count| {
            usize::try_from(count).unwrap_or(0)
        });
        Ok(Self {
            schema: Arc::clone(schema),
            filter,
            matches_nothing,
            budget: config.budget(),
            sort,
            start_index: request
                .start_index
                .and_then(|index| usize::try_from(index).ok())
                .map_or(1, |index| index.max(1)),
            count: requested.min(config.max_results),
            projection: Projection::new(schema, &request.attributes, &request.excluded_attributes)?,
        })
    }

    pub(crate) fn matches_nothing(&self) -> bool {
        self.matches_nothing
    }

    pub(crate) fn window(mut self, start_index: usize, count: usize) -> Self {
        self.start_index = start_index;
        self.count = count;
        self
    }

    pub fn schema(&self) -> &ResourceSchema {
        &self.schema
    }

    pub fn filter(&self) -> Option<&Filter> {
        self.filter.as_ref()
    }

    pub fn sort(&self) -> Option<&Sort> {
        self.sort.as_ref()
    }

    pub fn start_index(&self) -> usize {
        self.start_index
    }

    pub fn offset(&self) -> usize {
        self.start_index.saturating_sub(1)
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn projection(&self) -> &Projection {
        &self.projection
    }

    pub fn evaluate<R: Resource>(
        &self,
        resources: impl IntoIterator<Item = R>,
    ) -> Result<Page<R>, ProviderError> {
        if self.matches_nothing {
            return Ok(Page::empty());
        }
        let terms = self.filter.as_ref().map_or(0, Filter::term_count);
        let mut matching = Vec::new();
        for resource in resources {
            let json = self.json_if_needed(&resource)?;
            let is_match = match &self.filter {
                Some(filter) => {
                    self.budget.spend(terms * element_count(&json))?;
                    filter.matches(&json, self.schema.as_ref())?
                }
                None => true,
            };
            if is_match {
                matching.push((self.sort_key(&json), resource));
            }
        }
        if let Some(sort) = &self.sort {
            let kind = self.comparison_type(&sort.by);
            matching.sort_by(|(left, _), (right, _)| {
                let ordering = compare_keys(left.as_ref(), right.as_ref(), kind);
                match sort.order {
                    SortOrder::Ascending => ordering,
                    SortOrder::Descending => ordering.reverse(),
                }
            });
        }
        Ok(Page {
            total_results: matching.len(),
            resources: matching
                .into_iter()
                .skip(self.offset())
                .take(self.count)
                .map(|(_, resource)| resource)
                .collect(),
        })
    }

    fn json_if_needed<R: Resource>(&self, resource: &R) -> Result<Value, ProviderError> {
        if self.filter.is_none() && self.sort.is_none() {
            return Ok(Value::Null);
        }
        let mut json = serde_json::to_value(resource).map_err(ProviderError::internal)?;
        if let Value::Object(members) = &mut json {
            self.schema.declare_schemas(members);
        }
        Ok(json)
    }

    fn comparison_type(&self, path: &AttrPath) -> ValueType {
        self.schema
            .value_type(path)
            .unwrap_or(ValueType::CaseInsensitiveString)
    }

    fn sort_key(&self, resource: &Value) -> Option<Value> {
        let by = &self.sort.as_ref()?.by;
        let parent = AttrPath::clone(by).without_sub_attribute();
        let values = parent.select(resource, self.schema.as_ref());
        let preferred = values
            .iter()
            .find(|value| is_primary(value))
            .or(values.first())?;
        match by.sub_attribute() {
            Some(sub) => preferred.get(sub.as_str()).cloned(),
            None => Some((*preferred).clone()),
        }
    }
}

fn sort_path(schema: &ResourceSchema, raw: &str) -> Result<AttrPath, ScimError> {
    let requested: AttrPath = raw
        .parse()
        .map_err(|error| ScimError::value(format!("Invalid `sortBy`: {error}")))?;
    let unusable = || ScimError::value(format!("`{requested}` cannot be used to sort"));
    let mut found = schema
        .find(&requested)
        .filter(AttributeRef::is_queryable)
        .ok_or_else(unusable)?;
    if value_type(found.target()) == ValueType::Complex {
        found.sub_attribute = Some(found.attribute.sub_attribute(VALUE).ok_or_else(unusable)?);
    }
    found.path().ok_or_else(unusable)
}

fn compare_keys(left: Option<&Value>, right: Option<&Value>, kind: ValueType) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => compare(left, right, kind).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
