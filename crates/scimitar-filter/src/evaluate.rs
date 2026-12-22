use std::cmp::Ordering;

use serde_json::{Number, Value};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::EvaluationError;
use crate::expr::{
    AttributeTest, CompValue, CompareOp, Expr, Filter, FilterTerm, ValueFilter, ValuePath,
};
use crate::path::{AttrName, AttrPath};

const CORE_SCHEMA_PREFIX: &str = "urn:ietf:params:scim:schemas:core:";
const VALUE: &str = "value";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueType {
    CaseInsensitiveString,
    CaseExactString,
    DateTime,
    Number,
    Boolean,
    Binary,
    Complex,
}

impl ValueType {
    pub fn supports(self, op: CompareOp) -> bool {
        match self {
            Self::Boolean | Self::Binary => !op.is_ordering() && !op.is_substring(),
            Self::Number => !op.is_substring(),
            Self::CaseInsensitiveString
            | Self::CaseExactString
            | Self::DateTime
            | Self::Complex => true,
        }
    }
}

pub trait AttributeTypes {
    fn value_type(&self, path: &AttrPath) -> Option<ValueType>;

    fn is_core_schema(&self, uri: &str) -> bool {
        uri.get(..CORE_SCHEMA_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(CORE_SCHEMA_PREFIX))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CommonAttributeTypes;

impl AttributeTypes for CommonAttributeTypes {
    fn value_type(&self, path: &AttrPath) -> Option<ValueType> {
        let name = path.name();
        match path.sub_attribute() {
            None if name == "id" || name == "externalId" || name == "schemas" => {
                Some(ValueType::CaseExactString)
            }
            Some(sub) if name == "meta" => {
                if sub == "created" || sub == "lastModified" {
                    Some(ValueType::DateTime)
                } else {
                    Some(ValueType::CaseExactString)
                }
            }
            _ => None,
        }
    }
}

impl Filter {
    pub fn matches<T: AttributeTypes>(
        &self,
        resource: &Value,
        types: &T,
    ) -> Result<bool, EvaluationError> {
        self.evaluate(&|term| match term {
            FilterTerm::Attribute(test) => {
                let (path, comparison) = test.parts();
                let test = ResolvedTest::new(path, path.name(), comparison, types)?;
                Ok(test.holds(&path.select(resource, types)))
            }
            FilterTerm::ValuePath(selector) => selector.matches(resource, types),
        })
    }
}

impl ValuePath {
    fn matches<T: AttributeTypes>(
        &self,
        resource: &Value,
        types: &T,
    ) -> Result<bool, EvaluationError> {
        let filter = self.filter.resolve(&self.path, types)?;
        Ok(self
            .path
            .select(resource, types)
            .into_iter()
            .any(|element| filter.accepts(element)))
    }
}

impl ValueFilter {
    pub fn matches<T: AttributeTypes>(
        &self,
        element: &Value,
        parent: &AttrPath,
        types: &T,
    ) -> Result<bool, EvaluationError> {
        Ok(self.resolve(parent, types)?.accepts(element))
    }

    pub fn positions<T: AttributeTypes>(
        &self,
        elements: &[Value],
        parent: &AttrPath,
        types: &T,
    ) -> Result<Vec<usize>, EvaluationError> {
        let filter = self.resolve(parent, types)?;
        Ok(elements
            .iter()
            .enumerate()
            .filter(|(_, element)| filter.accepts(element))
            .map(|(position, _)| position)
            .collect())
    }

    fn resolve<'f, T: AttributeTypes>(
        &'f self,
        parent: &AttrPath,
        types: &T,
    ) -> Result<Expr<ResolvedTest<'f>>, EvaluationError> {
        let resolve_all = |operands: &'f [Self]| {
            operands
                .iter()
                .map(|operand| operand.resolve(parent, types))
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(match self {
            Self::Term(test) => {
                let (path, comparison) = test.parts();
                let qualified = parent.clone().with_sub_attribute(path.name().clone());
                Expr::Term(ResolvedTest::new(
                    &qualified,
                    path.name(),
                    comparison,
                    types,
                )?)
            }
            Self::Not(operand) => operand.resolve(parent, types)?.negated(),
            Self::And(operands) => Expr::And(resolve_all(operands)?),
            Self::Or(operands) => Expr::Or(resolve_all(operands)?),
        })
    }
}

impl Expr<ResolvedTest<'_>> {
    fn accepts(&self, element: &Value) -> bool {
        match self {
            Self::Term(test) => test.accepts(element),
            Self::Not(operand) => !operand.accepts(element),
            Self::And(operands) => operands.iter().all(|operand| operand.accepts(element)),
            Self::Or(operands) => operands.iter().any(|operand| operand.accepts(element)),
        }
    }
}

struct ResolvedTest<'f> {
    name: &'f AttrName,
    comparison: Option<(CompareOp, &'f CompValue)>,
    value_type: ValueType,
}

impl<T> Expr<T> {
    fn evaluate(
        &self,
        term: &impl Fn(&T) -> Result<bool, EvaluationError>,
    ) -> Result<bool, EvaluationError> {
        match self {
            Self::Term(inner) => term(inner),
            Self::Not(operand) => operand.evaluate(term).map(|matched| !matched),
            Self::And(operands) => {
                for operand in operands {
                    if !operand.evaluate(term)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Self::Or(operands) => {
                for operand in operands {
                    if operand.evaluate(term)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
        }
    }
}

impl AttributeTest {
    fn parts(&self) -> (&AttrPath, Option<(CompareOp, &CompValue)>) {
        match self {
            Self::Present(path) => (path, None),
            Self::Compare { path, op, value } => (path, Some((*op, value))),
        }
    }
}

impl AttrPath {
    pub fn select<'v, T: AttributeTypes>(&self, resource: &'v Value, types: &T) -> Vec<&'v Value> {
        let container = match self.schema() {
            Some(uri) if !types.is_core_schema(uri) => member(resource, uri),
            _ => Some(resource),
        };
        let values = flatten(container.and_then(|c| member(c, self.name().as_str())));
        match self.sub_attribute() {
            None => values,
            Some(sub) => values
                .into_iter()
                .flat_map(|value| flatten(member(value, sub.as_str())))
                .collect(),
        }
    }
}

fn member<'v>(object: &'v Value, name: &str) -> Option<&'v Value> {
    let members = object.as_object()?;
    members.get(name).or_else(|| {
        members
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    })
}

fn flatten(value: Option<&Value>) -> Vec<&Value> {
    match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.iter().filter(|item| !item.is_null()).collect(),
        Some(single) => vec![single],
    }
}

impl<'f> ResolvedTest<'f> {
    fn new<T: AttributeTypes>(
        qualified: &AttrPath,
        name: &'f AttrName,
        comparison: Option<(CompareOp, &'f CompValue)>,
        types: &T,
    ) -> Result<Self, EvaluationError> {
        let value_type = comparable_type(qualified, types);
        if let (Some(value_type), Some((op, expected))) = (value_type, comparison)
            && *expected != CompValue::Null
            && !value_type.supports(op)
        {
            return Err(EvaluationError::UnsupportedComparison {
                path: qualified.clone(),
                op,
            });
        }
        Ok(Self {
            name,
            comparison,
            value_type: value_type.unwrap_or(ValueType::CaseInsensitiveString),
        })
    }

    fn accepts(&self, element: &Value) -> bool {
        let value = match element {
            Value::Object(_) => member(element, self.name.as_str()),
            simple => (self.name == VALUE).then_some(simple),
        };
        self.holds(&flatten(value))
    }

    fn holds(&self, values: &[&Value]) -> bool {
        let present = values.iter().any(|value| is_present(value));
        let Some((op, expected)) = self.comparison else {
            return present;
        };
        if *expected == CompValue::Null {
            return present == (op == CompareOp::NotEqual);
        }
        let mut actual = values
            .iter()
            .filter_map(|value| match value {
                Value::Object(_) => member(value, VALUE),
                simple => Some(simple),
            })
            .peekable();
        if op == CompareOp::NotEqual {
            return actual.peek().is_none()
                || actual
                    .any(|value| !satisfies(value, CompareOp::Equal, expected, self.value_type));
        }
        actual.any(|value| satisfies(value, op, expected, self.value_type))
    }
}

fn comparable_type<T: AttributeTypes>(path: &AttrPath, types: &T) -> Option<ValueType> {
    match types.value_type(path) {
        Some(ValueType::Complex) if path.sub_attribute().is_none() => {
            let value = AttrName::parse(VALUE)?;
            types.value_type(&path.clone().with_sub_attribute(value))
        }
        found => found,
    }
}

fn is_present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => items.iter().any(is_present),
        Value::Object(members) => members.values().any(is_present),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

fn satisfies(actual: &Value, op: CompareOp, expected: &CompValue, value_type: ValueType) -> bool {
    match (actual, expected) {
        (Value::String(actual), CompValue::String(expected)) if op.is_substring() => {
            let (actual, expected) = match value_type {
                ValueType::CaseExactString => (actual.clone(), expected.clone()),
                _ => (fold_case(actual), fold_case(expected)),
            };
            match op {
                CompareOp::Contains => actual.contains(&expected),
                CompareOp::StartsWith => actual.starts_with(&expected),
                _ => actual.ends_with(&expected),
            }
        }
        (Value::String(actual), CompValue::String(expected)) => {
            compare_text(actual, expected, value_type).is_some_and(|found| accepts(op, found))
        }
        (Value::Number(actual), CompValue::Number(expected)) => {
            compare_numbers(actual, expected).is_some_and(|found| accepts(op, found))
        }
        (Value::Bool(actual), CompValue::Boolean(expected)) => {
            op == CompareOp::Equal && actual == expected
        }
        _ => false,
    }
}

fn accepts(op: CompareOp, found: Ordering) -> bool {
    match op {
        CompareOp::Equal => found.is_eq(),
        CompareOp::NotEqual => found.is_ne(),
        CompareOp::GreaterThan => found.is_gt(),
        CompareOp::GreaterOrEqual => found.is_ge(),
        CompareOp::LessThan => found.is_lt(),
        CompareOp::LessOrEqual => found.is_le(),
        CompareOp::Contains | CompareOp::StartsWith | CompareOp::EndsWith => false,
    }
}

pub fn compare(left: &Value, right: &Value, value_type: ValueType) -> Option<Ordering> {
    match (left, right) {
        (Value::String(left), Value::String(right)) => compare_text(left, right, value_type),
        (Value::Number(left), Value::Number(right)) => compare_numbers(left, right),
        (Value::Bool(left), Value::Bool(right)) => Some(left.cmp(right)),
        _ => None,
    }
}

fn compare_text(left: &str, right: &str, value_type: ValueType) -> Option<Ordering> {
    match value_type {
        ValueType::DateTime => Some(parse_date_time(left)?.cmp(&parse_date_time(right)?)),
        ValueType::CaseExactString | ValueType::Binary => Some(left.cmp(right)),
        ValueType::CaseInsensitiveString
        | ValueType::Number
        | ValueType::Boolean
        | ValueType::Complex => Some(lowercase(left).cmp(lowercase(right))),
    }
}

fn compare_numbers(left: &Number, right: &Number) -> Option<Ordering> {
    match (integer(left), integer(right)) {
        (Some(left), Some(right)) => Some(left.cmp(&right)),
        _ => left.as_f64()?.partial_cmp(&right.as_f64()?),
    }
}

fn integer(number: &Number) -> Option<i128> {
    number
        .as_i64()
        .map(i128::from)
        .or_else(|| number.as_u64().map(i128::from))
}

fn lowercase(text: &str) -> impl Iterator<Item = char> {
    text.chars().flat_map(char::to_lowercase)
}

fn fold_case(text: &str) -> String {
    lowercase(text).collect()
}

fn parse_date_time(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{raw}Z"), &Rfc3339))
        .ok()
}
