use crate::expr::{AttributeTest, CompValue, CompareOp, Expr, Filter, FilterTerm, ValueFilter};
use crate::path::AttrPath;

pub trait AttributeVisitor {
    type Output;
    type Error;

    fn present(&mut self, path: &AttrPath) -> Result<Self::Output, Self::Error>;

    fn compare(
        &mut self,
        path: &AttrPath,
        op: CompareOp,
        value: &CompValue,
    ) -> Result<Self::Output, Self::Error>;

    fn and(&mut self, operands: Vec<Self::Output>) -> Result<Self::Output, Self::Error>;

    fn or(&mut self, operands: Vec<Self::Output>) -> Result<Self::Output, Self::Error>;

    fn not(&mut self, operand: Self::Output) -> Result<Self::Output, Self::Error>;
}

pub trait FilterVisitor: AttributeVisitor {
    fn value_path(
        &mut self,
        path: &AttrPath,
        filter: &ValueFilter,
    ) -> Result<Self::Output, Self::Error>;
}

fn walk<T, V: AttributeVisitor>(
    expr: &Expr<T>,
    visitor: &mut V,
    visit_term: impl Fn(&T, &mut V) -> Result<V::Output, V::Error> + Copy,
) -> Result<V::Output, V::Error> {
    let walk_all = |operands: &[Expr<T>], visitor: &mut V| {
        operands
            .iter()
            .map(|operand| walk(operand, visitor, visit_term))
            .collect::<Result<Vec<_>, _>>()
    };
    match expr {
        Expr::Term(term) => visit_term(term, visitor),
        Expr::And(operands) => {
            let operands = walk_all(operands, visitor)?;
            visitor.and(operands)
        }
        Expr::Or(operands) => {
            let operands = walk_all(operands, visitor)?;
            visitor.or(operands)
        }
        Expr::Not(operand) => {
            let operand = walk(operand, visitor, visit_term)?;
            visitor.not(operand)
        }
    }
}

fn visit_test<V: AttributeVisitor>(
    test: &AttributeTest,
    visitor: &mut V,
) -> Result<V::Output, V::Error> {
    match test {
        AttributeTest::Present(path) => visitor.present(path),
        AttributeTest::Compare { path, op, value } => visitor.compare(path, *op, value),
    }
}

impl Filter {
    pub fn accept<V: FilterVisitor>(&self, visitor: &mut V) -> Result<V::Output, V::Error> {
        walk(self, visitor, |term, visitor| match term {
            FilterTerm::Attribute(test) => visit_test(test, visitor),
            FilterTerm::ValuePath(selector) => visitor.value_path(&selector.path, &selector.filter),
        })
    }
}

impl ValueFilter {
    pub fn accept<V: AttributeVisitor>(&self, visitor: &mut V) -> Result<V::Output, V::Error> {
        walk(self, visitor, visit_test)
    }
}
