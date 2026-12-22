use std::convert::identity;

use scimitar_filter::{
    AttrName, AttrPath, AttributeTest, AttributeVisitor, CompValue, CompareOp, Expr, Filter,
    FilterTerm, FilterVisitor, Limits, ValueFilter, ValuePath, ValueType,
};
use scimitar_types::{AttributeDefinition, DateTime};
use serde_json::json;

use crate::error::ScimError;
use crate::schema::{AttributeRef, ResourceSchema, VALUE, value_type};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Undefined {
    Reject,
    NeverPresent,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Bound<T> {
    Constant(bool),
    Expr(Expr<T>),
}

impl<T> Bound<T> {
    fn all(operands: Vec<Self>) -> Self {
        Self::combine(operands, true, Expr::and)
    }

    fn any(operands: Vec<Self>) -> Self {
        Self::combine(operands, false, Expr::or)
    }

    fn combine(operands: Vec<Self>, neutral: bool, join: fn(Expr<T>, Expr<T>) -> Expr<T>) -> Self {
        let mut joined = None;
        for operand in operands {
            match operand {
                Self::Constant(value) if value == neutral => {}
                Self::Constant(value) => return Self::Constant(value),
                Self::Expr(expr) => {
                    joined = Some(match joined {
                        None => expr,
                        Some(previous) => join(previous, expr),
                    });
                }
            }
        }
        joined.map_or(Self::Constant(neutral), Self::Expr)
    }

    fn negated(self) -> Self {
        match self {
            Self::Constant(value) => Self::Constant(!value),
            Self::Expr(expr) => Self::Expr(expr.negated()),
        }
    }
}

pub(crate) fn parse_and_bind(
    raw: &str,
    limits: Limits,
    schema: &ResourceSchema,
    undefined: Undefined,
) -> Result<Bound<FilterTerm>, ScimError> {
    Filter::parse(raw, limits)
        .map_err(|error| ScimError::invalid_filter(&error))?
        .accept(&mut ResourceBinder { schema, undefined })
}

pub(crate) fn bind_selector(
    filter: &ValueFilter,
    parent: &AttributeDefinition,
) -> Result<Bound<AttributeTest>, ScimError> {
    filter.accept(&mut ElementBinder {
        parent,
        undefined: Undefined::Reject,
    })
}

struct ResourceBinder<'a> {
    schema: &'a ResourceSchema,
    undefined: Undefined,
}

impl<'a> ResourceBinder<'a> {
    fn find(&self, path: &AttrPath) -> Result<Option<AttributeRef<'a>>, ScimError> {
        match self.schema.find(path) {
            Some(found) if !found.is_queryable() => Err(ScimError::filter(format!(
                "`{path}` cannot be used in a filter"
            ))),
            None if self.undefined == Undefined::Reject => {
                Err(ScimError::filter(format!("`{path}` is not defined")))
            }
            found => Ok(found),
        }
    }

    fn constant(&self, test: AttributeTest) -> Result<Option<bool>, ScimError> {
        let (AttributeTest::Present(path) | AttributeTest::Compare { path, .. }) = &test;
        let is_type = path.name() == "meta"
            && path
                .sub_attribute()
                .is_some_and(|sub| sub == "resourceType");
        let is_core_schema = path.name() == "schemas"
            && matches!(&test, AttributeTest::Compare {
                op: CompareOp::Equal,
                value: CompValue::String(uri),
                ..
            } if self.schema.is_core(uri));
        if !is_type {
            return Ok(is_core_schema.then_some(true));
        }
        Expr::Term(FilterTerm::Attribute(test))
            .matches(
                &json!({"meta": {"resourceType": self.schema.name()}}),
                self.schema,
            )
            .map(Some)
            .map_err(|error| ScimError::filter(error.to_string()))
    }
}

fn canonical_path(found: AttributeRef<'_>, requested: &AttrPath) -> Result<AttrPath, ScimError> {
    found
        .path()
        .ok_or_else(|| ScimError::filter(format!("`{requested}` is not a usable path")))
}

fn attribute_term(test: AttributeTest) -> Bound<FilterTerm> {
    Bound::Expr(Expr::Term(FilterTerm::Attribute(test)))
}

impl AttributeVisitor for ResourceBinder<'_> {
    type Output = Bound<FilterTerm>;
    type Error = ScimError;

    fn present(&mut self, path: &AttrPath) -> Result<Self::Output, ScimError> {
        let Some(found) = self.find(path)? else {
            return Ok(Bound::Constant(false));
        };
        let test = AttributeTest::Present(canonical_path(found, path)?);
        Ok(match self.constant(test.clone())? {
            Some(value) => Bound::Constant(value),
            None => attribute_term(test),
        })
    }

    fn compare(
        &mut self,
        path: &AttrPath,
        op: CompareOp,
        value: &CompValue,
    ) -> Result<Self::Output, ScimError> {
        if *value == CompValue::Null {
            let present = self.present(path)?;
            return Ok(if op == CompareOp::NotEqual {
                present
            } else {
                present.negated()
            });
        }
        let Some(mut found) = self.find(path)? else {
            return Ok(Bound::Constant(op == CompareOp::NotEqual));
        };
        if value_type(found.target()) == ValueType::Complex {
            found.sub_attribute = found.attribute.sub_attribute(VALUE);
        }
        let value = comparable(found.target(), path, op, value)?;
        let test = AttributeTest::Compare {
            path: canonical_path(found, path)?,
            op,
            value,
        };
        Ok(match self.constant(test.clone())? {
            Some(value) => Bound::Constant(value),
            None => attribute_term(test),
        })
    }

    fn and(&mut self, operands: Vec<Self::Output>) -> Result<Self::Output, ScimError> {
        Ok(Bound::all(operands))
    }

    fn or(&mut self, operands: Vec<Self::Output>) -> Result<Self::Output, ScimError> {
        Ok(Bound::any(operands))
    }

    fn not(&mut self, operand: Self::Output) -> Result<Self::Output, ScimError> {
        Ok(operand.negated())
    }
}

impl FilterVisitor for ResourceBinder<'_> {
    fn value_path(
        &mut self,
        path: &AttrPath,
        filter: &ValueFilter,
    ) -> Result<Self::Output, ScimError> {
        let Some(found) = self.find(path)? else {
            return Ok(Bound::Constant(false));
        };
        if value_type(found.target()) != ValueType::Complex {
            return Err(ScimError::filter(format!("`{path}` has no sub-attributes")));
        }
        let bound = filter.accept(&mut ElementBinder {
            parent: found.attribute,
            undefined: self.undefined,
        })?;
        let path = canonical_path(found, path)?;
        Ok(match bound {
            Bound::Constant(false) => Bound::Constant(false),
            Bound::Constant(true) => attribute_term(AttributeTest::Present(path)),
            Bound::Expr(filter) => Bound::Expr(Expr::Term(FilterTerm::ValuePath(ValuePath {
                path,
                filter,
            }))),
        })
    }
}

struct ElementBinder<'a> {
    parent: &'a AttributeDefinition,
    undefined: Undefined,
}

impl<'a> ElementBinder<'a> {
    fn find(
        &self,
        path: &AttrPath,
    ) -> Result<Option<(&'a AttributeDefinition, AttrPath)>, ScimError> {
        let found = (path.schema().is_none() && path.sub_attribute().is_none())
            .then(|| self.parent.sub_attribute(path.name().as_str()))
            .and_then(identity)
            .and_then(|sub| Some((sub, AttrPath::new(sub.name.parse::<AttrName>().ok()?))));
        if found.is_none() && self.undefined == Undefined::Reject {
            return Err(ScimError::filter(format!(
                "`{path}` is not a sub-attribute of `{}`",
                self.parent.name
            )));
        }
        Ok(found)
    }
}

impl AttributeVisitor for ElementBinder<'_> {
    type Output = Bound<AttributeTest>;
    type Error = ScimError;

    fn present(&mut self, path: &AttrPath) -> Result<Self::Output, ScimError> {
        Ok(match self.find(path)? {
            None => Bound::Constant(false),
            Some((_, path)) => Bound::Expr(Expr::Term(AttributeTest::Present(path))),
        })
    }

    fn compare(
        &mut self,
        path: &AttrPath,
        op: CompareOp,
        value: &CompValue,
    ) -> Result<Self::Output, ScimError> {
        if *value == CompValue::Null {
            let present = self.present(path)?;
            return Ok(if op == CompareOp::NotEqual {
                present
            } else {
                present.negated()
            });
        }
        let Some((attribute, path)) = self.find(path)? else {
            return Ok(Bound::Constant(op == CompareOp::NotEqual));
        };
        let value = comparable(attribute, &path, op, value)?;
        Ok(Bound::Expr(Expr::Term(AttributeTest::Compare {
            path,
            op,
            value,
        })))
    }

    fn and(&mut self, operands: Vec<Self::Output>) -> Result<Self::Output, ScimError> {
        Ok(Bound::all(operands))
    }

    fn or(&mut self, operands: Vec<Self::Output>) -> Result<Self::Output, ScimError> {
        Ok(Bound::any(operands))
    }

    fn not(&mut self, operand: Self::Output) -> Result<Self::Output, ScimError> {
        Ok(operand.negated())
    }
}

fn comparable(
    attribute: &AttributeDefinition,
    path: &AttrPath,
    op: CompareOp,
    value: &CompValue,
) -> Result<CompValue, ScimError> {
    let expected = value_type(attribute);
    if !expected.supports(op) {
        return Err(ScimError::filter(format!(
            "The operator `{op}` cannot be applied to `{path}`"
        )));
    }
    let agrees = match (expected, value) {
        (ValueType::Boolean, CompValue::String(text)) => {
            if let Ok(flag) = text.to_ascii_lowercase().parse() {
                return Ok(CompValue::Boolean(flag));
            }
            false
        }
        (ValueType::Boolean, CompValue::Boolean(_)) | (ValueType::Number, CompValue::Number(_)) => {
            true
        }
        (ValueType::DateTime, CompValue::String(text)) => {
            op.is_substring() || text.parse::<DateTime>().is_ok()
        }
        (
            ValueType::CaseExactString | ValueType::CaseInsensitiveString | ValueType::Binary,
            CompValue::String(_),
        ) => true,
        _ => false,
    };
    if agrees {
        Ok(value.clone())
    } else {
        Err(ScimError::filter(format!(
            "`{path}` cannot be compared with {value}"
        )))
    }
}
