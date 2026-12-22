use std::fmt;
use std::str::FromStr;

use serde_json::Number;

use crate::error::ParseError;
use crate::parser::{Limits, Parser};
use crate::path::AttrPath;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompareOp {
    Equal,
    NotEqual,
    Contains,
    StartsWith,
    EndsWith,
    GreaterThan,
    GreaterOrEqual,
    LessThan,
    LessOrEqual,
}

impl CompareOp {
    pub const ALL: [Self; 9] = [
        Self::Equal,
        Self::NotEqual,
        Self::Contains,
        Self::StartsWith,
        Self::EndsWith,
        Self::GreaterThan,
        Self::GreaterOrEqual,
        Self::LessThan,
        Self::LessOrEqual,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "eq",
            Self::NotEqual => "ne",
            Self::Contains => "co",
            Self::StartsWith => "sw",
            Self::EndsWith => "ew",
            Self::GreaterThan => "gt",
            Self::GreaterOrEqual => "ge",
            Self::LessThan => "lt",
            Self::LessOrEqual => "le",
        }
    }

    pub fn is_ordering(self) -> bool {
        matches!(
            self,
            Self::GreaterThan | Self::GreaterOrEqual | Self::LessThan | Self::LessOrEqual
        )
    }

    pub fn is_substring(self) -> bool {
        matches!(self, Self::Contains | Self::StartsWith | Self::EndsWith)
    }

    pub(crate) fn accepts(self, value: &CompValue) -> bool {
        match value {
            CompValue::String(_) => true,
            CompValue::Number(_) => !self.is_substring(),
            CompValue::Boolean(_) | CompValue::Null => {
                matches!(self, Self::Equal | Self::NotEqual)
            }
        }
    }
}

impl fmt::Display for CompareOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompValue {
    Null,
    Boolean(bool),
    Number(Number),
    String(String),
}

impl fmt::Display for CompValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Boolean(value) => value.fmt(f),
            Self::Number(value) => value.fmt(f),
            Self::String(value) => serde_json::Value::from(value.as_str()).fmt(f),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttributeTest {
    Present(AttrPath),
    Compare {
        path: AttrPath,
        op: CompareOp,
        value: CompValue,
    },
}

impl fmt::Display for AttributeTest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Present(path) => write!(f, "{path} pr"),
            Self::Compare { path, op, value } => write!(f, "{path} {op} {value}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ValuePath {
    pub path: AttrPath,
    pub filter: ValueFilter,
}

impl fmt::Display for ValuePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]", self.path, self.filter)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FilterTerm {
    Attribute(AttributeTest),
    ValuePath(ValuePath),
}

impl fmt::Display for FilterTerm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Attribute(test) => test.fmt(f),
            Self::ValuePath(value_path) => value_path.fmt(f),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr<T> {
    Term(T),
    And(Vec<Expr<T>>),
    Or(Vec<Expr<T>>),
    Not(Box<Expr<T>>),
}

pub type Filter = Expr<FilterTerm>;
pub type ValueFilter = Expr<AttributeTest>;

impl<T> Expr<T> {
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let mut operands = match self {
            Self::And(operands) => operands,
            single => vec![single],
        };
        match other {
            Self::And(more) => operands.extend(more),
            single => operands.push(single),
        }
        Self::And(operands)
    }

    #[must_use]
    pub fn or(self, other: Self) -> Self {
        let mut operands = match self {
            Self::Or(operands) => operands,
            single => vec![single],
        };
        match other {
            Self::Or(more) => operands.extend(more),
            single => operands.push(single),
        }
        Self::Or(operands)
    }

    #[must_use]
    pub fn negated(self) -> Self {
        Self::Not(Box::new(self))
    }

    fn count(&self, count_term: &impl Fn(&T) -> usize) -> usize {
        match self {
            Self::Term(term) => count_term(term),
            Self::Not(operand) => operand.count(count_term),
            Self::And(operands) | Self::Or(operands) => operands
                .iter()
                .map(|operand| operand.count(count_term))
                .sum(),
        }
    }
}

impl ValueFilter {
    pub fn term_count(&self) -> usize {
        self.count(&|_| 1)
    }
}

impl Filter {
    pub fn parse(raw: &str, limits: Limits) -> Result<Self, ParseError> {
        Parser::new(raw, limits)?.whole(Parser::expr)
    }

    pub fn term_count(&self) -> usize {
        self.count(&|term| match term {
            FilterTerm::Attribute(_) => 1,
            FilterTerm::ValuePath(selector) => selector.filter.term_count(),
        })
    }
}

impl FromStr for Filter {
    type Err = ParseError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse(raw, Limits::default())
    }
}

impl FromStr for ValueFilter {
    type Err = ParseError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Parser::new(raw, Limits::default())?.whole(Parser::expr)
    }
}

impl<T: fmt::Display> fmt::Display for Expr<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Term(term) => term.fmt(f),
            Self::Not(operand) => write!(f, "not ({operand})"),
            Self::And(operands) => write_joined(f, operands, " and ", |operand| {
                matches!(operand, Self::And(_) | Self::Or(_))
            }),
            Self::Or(operands) => write_joined(f, operands, " or ", |operand| {
                matches!(operand, Self::Or(_))
            }),
        }
    }
}

fn write_joined<T: fmt::Display>(
    f: &mut fmt::Formatter<'_>,
    operands: &[Expr<T>],
    separator: &str,
    needs_parentheses: fn(&Expr<T>) -> bool,
) -> fmt::Result {
    for (index, operand) in operands.iter().enumerate() {
        if index > 0 {
            f.write_str(separator)?;
        }
        if needs_parentheses(operand) {
            write!(f, "({operand})")?;
        } else {
            write!(f, "{operand}")?;
        }
    }
    Ok(())
}
