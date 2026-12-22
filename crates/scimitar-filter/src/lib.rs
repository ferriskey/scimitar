#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

mod error;
mod evaluate;
mod expr;
mod parser;
mod path;
mod visitor;

pub use error::{EvaluationError, ParseError, ParseErrorKind};
pub use evaluate::{AttributeTypes, CommonAttributeTypes, ValueType, compare};
pub use expr::{
    AttributeTest, CompValue, CompareOp, Expr, Filter, FilterTerm, ValueFilter, ValuePath,
};
pub use parser::Limits;
pub use path::{AttrName, AttrPath, PatchPath};
pub use visitor::{AttributeVisitor, FilterVisitor};
