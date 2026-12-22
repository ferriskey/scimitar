use thiserror::Error;

use crate::expr::CompareOp;
use crate::path::AttrPath;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{kind} at offset {offset}")]
pub struct ParseError {
    pub kind: ParseErrorKind,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ParseErrorKind {
    #[error("the expression is longer than {max} bytes")]
    TooLong { max: usize },
    #[error("the expression is nested deeper than {max} levels")]
    TooDeep { max: usize },
    #[error("the expression has more than {max} comparisons")]
    TooManyTerms { max: usize },
    #[error("expected {0}")]
    Expected(&'static str),
    #[error("`{0}` is not a valid attribute path")]
    InvalidPath(String),
    #[error("the operator `{0}` is not supported")]
    UnknownOperator(String),
    #[error("`{0}` is not a JSON string, number, boolean or null")]
    InvalidValue(String),
    #[error("the operator `{0}` cannot be applied to this value")]
    IncompatibleValue(CompareOp),
    #[error("a value path cannot contain another value path")]
    NestedValuePath,
    #[error("unexpected trailing input")]
    TrailingInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum EvaluationError {
    #[error("the operator `{op}` cannot be applied to `{path}`")]
    UnsupportedComparison { path: AttrPath, op: CompareOp },
}
