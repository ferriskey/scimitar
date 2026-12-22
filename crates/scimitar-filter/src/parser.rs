use serde_json::Number;

use crate::error::{ParseError, ParseErrorKind};
use crate::expr::{AttributeTest, CompValue, CompareOp, Expr, FilterTerm, ValueFilter, ValuePath};
use crate::path::{AttrName, AttrPath, PatchPath};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_length: usize,
    pub max_depth: usize,
    pub max_terms: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_length: 16 * 1024,
            max_depth: 32,
            max_terms: 256,
        }
    }
}

impl ParseError {
    pub(crate) fn invalid_path(raw: &str, offset: usize) -> Self {
        Self {
            kind: ParseErrorKind::InvalidPath(excerpt(raw)),
            offset,
        }
    }
}

const EXCERPT_CHARS: usize = 64;

fn excerpt(raw: &str) -> String {
    raw.chars().take(EXCERPT_CHARS).collect()
}

pub(crate) trait Term: Sized {
    fn parse(parser: &mut Parser<'_>) -> Result<Expr<Self>, ParseError>;
}

impl Term for AttributeTest {
    fn parse(parser: &mut Parser<'_>) -> Result<Expr<Self>, ParseError> {
        let path = parser.attr_path()?;
        if parser.next_is('[') {
            return Err(parser.error(ParseErrorKind::NestedValuePath));
        }
        parser.attribute_test(path).map(Expr::Term)
    }
}

impl Term for FilterTerm {
    fn parse(parser: &mut Parser<'_>) -> Result<Expr<Self>, ParseError> {
        let path = parser.attr_path()?;
        if !parser.next_is('[') {
            let test = parser.attribute_test(path)?;
            return Ok(Expr::Term(Self::Attribute(test)));
        }
        let mut value_path = parser.value_path(path)?;
        if let Some(sub_attribute) = parser.sub_attribute()? {
            let test = parser.attribute_test(AttrPath::new(sub_attribute))?;
            value_path.filter = value_path.filter.and(ValueFilter::Term(test));
        }
        Ok(Expr::Term(Self::ValuePath(value_path)))
    }
}

pub(crate) struct Parser<'a> {
    input: &'a str,
    position: usize,
    depth: usize,
    terms: usize,
    limits: Limits,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(input: &'a str, limits: Limits) -> Result<Self, ParseError> {
        let parser = Self {
            input,
            position: 0,
            depth: 0,
            terms: 0,
            limits,
        };
        if input.len() > limits.max_length {
            return Err(parser.error(ParseErrorKind::TooLong {
                max: limits.max_length,
            }));
        }
        Ok(parser)
    }

    pub(crate) fn whole<T>(
        mut self,
        rule: impl FnOnce(&mut Self) -> Result<T, ParseError>,
    ) -> Result<T, ParseError> {
        let parsed = rule(&mut self)?;
        self.skip_whitespace();
        if self.rest().is_empty() {
            Ok(parsed)
        } else {
            Err(self.error(ParseErrorKind::TrailingInput))
        }
    }

    pub(crate) fn expr<T: Term>(&mut self) -> Result<Expr<T>, ParseError> {
        let mut expr = self.conjunction()?;
        while self.take_keyword("or") {
            expr = expr.or(self.conjunction()?);
        }
        Ok(expr)
    }

    fn conjunction<T: Term>(&mut self) -> Result<Expr<T>, ParseError> {
        let mut expr = self.operand()?;
        while self.take_keyword("and") {
            expr = expr.and(self.operand()?);
        }
        Ok(expr)
    }

    fn operand<T: Term>(&mut self) -> Result<Expr<T>, ParseError> {
        self.skip_whitespace();
        if self.next_is('(') {
            return self.group();
        }
        if self.at_negated_group() {
            self.take_keyword("not");
            self.skip_whitespace();
            return self.group().map(Expr::negated);
        }
        T::parse(self)
    }

    fn at_negated_group(&self) -> bool {
        self.rest()
            .get(..3)
            .is_some_and(|word| word.eq_ignore_ascii_case("not"))
            && self
                .rest()
                .get(3..)
                .is_some_and(|after| after.trim_start().starts_with('('))
    }

    fn group<T: Term>(&mut self) -> Result<Expr<T>, ParseError> {
        self.nested('(', ')', "`)`", Self::expr)
    }

    pub(crate) fn attr_path(&mut self) -> Result<AttrPath, ParseError> {
        self.skip_whitespace();
        let offset = self.position;
        let token = self.take_while(|c| !c.is_whitespace() && !"()[]\"".contains(c));
        if token.is_empty() {
            return Err(self.error(ParseErrorKind::Expected("an attribute path")));
        }
        AttrPath::parse_token(token).ok_or_else(|| ParseError::invalid_path(token, offset))
    }

    fn value_path(&mut self, path: AttrPath) -> Result<ValuePath, ParseError> {
        let filter = self.nested('[', ']', "`]`", Self::expr)?;
        Ok(ValuePath { path, filter })
    }

    fn sub_attribute(&mut self) -> Result<Option<AttrName>, ParseError> {
        if !self.next_is('.') {
            return Ok(None);
        }
        self.advance(1);
        let offset = self.position;
        let token = self.take_while(|c| !c.is_whitespace() && !"()[]\"".contains(c));
        AttrName::parse(token)
            .map(Some)
            .ok_or_else(|| ParseError::invalid_path(token, offset))
    }

    pub(crate) fn patch_path(&mut self) -> Result<PatchPath, ParseError> {
        let path = self.attr_path()?;
        if !self.next_is('[') {
            return Ok(PatchPath::Attribute(path));
        }
        Ok(PatchPath::Value {
            selector: self.value_path(path)?,
            sub_attribute: self.sub_attribute()?,
        })
    }

    fn attribute_test(&mut self, path: AttrPath) -> Result<AttributeTest, ParseError> {
        self.terms += 1;
        if self.terms > self.limits.max_terms {
            return Err(self.error(ParseErrorKind::TooManyTerms {
                max: self.limits.max_terms,
            }));
        }
        self.skip_whitespace();
        let offset = self.position;
        let word = self.take_while(|c| c.is_alphanumeric());
        if word.is_empty() {
            return Err(self.error(ParseErrorKind::Expected("an operator")));
        }
        if word.eq_ignore_ascii_case("pr") {
            return Ok(AttributeTest::Present(path));
        }
        let op = CompareOp::ALL
            .into_iter()
            .find(|op| word.eq_ignore_ascii_case(op.as_str()))
            .ok_or_else(|| ParseError {
                kind: ParseErrorKind::UnknownOperator(excerpt(word)),
                offset,
            })?;
        let value = self.comp_value()?;
        if op.accepts(&value) {
            Ok(AttributeTest::Compare { path, op, value })
        } else {
            Err(ParseError {
                kind: ParseErrorKind::IncompatibleValue(op),
                offset,
            })
        }
    }

    fn comp_value(&mut self) -> Result<CompValue, ParseError> {
        self.skip_whitespace();
        if self.next_is('"') {
            return self.string().map(CompValue::String);
        }
        let offset = self.position;
        let token = self.take_while(|c| !c.is_whitespace() && !"()[]\"".contains(c));
        if token.is_empty() {
            return Err(self.error(ParseErrorKind::Expected("a comparison value")));
        }
        match token {
            "null" => Ok(CompValue::Null),
            _ if token.eq_ignore_ascii_case("true") => Ok(CompValue::Boolean(true)),
            _ if token.eq_ignore_ascii_case("false") => Ok(CompValue::Boolean(false)),
            _ => serde_json::from_str::<Number>(token)
                .map(CompValue::Number)
                .map_err(|_| ParseError {
                    kind: ParseErrorKind::InvalidValue(excerpt(token)),
                    offset,
                }),
        }
    }

    fn string(&mut self) -> Result<String, ParseError> {
        let offset = self.position;
        let mut escaped = false;
        let mut content = self.rest().char_indices().skip(1);
        let end = content.find_map(|(index, c)| match c {
            _ if escaped => {
                escaped = false;
                None
            }
            '\\' => {
                escaped = true;
                None
            }
            '"' => Some(index + 1),
            _ => None,
        });
        let quoted = end
            .and_then(|end| self.rest().get(..end))
            .ok_or_else(|| self.error(ParseErrorKind::Expected("a closing `\"`")))?;
        let decoded = serde_json::from_str(quoted).map_err(|_| ParseError {
            kind: ParseErrorKind::InvalidValue(excerpt(quoted)),
            offset,
        })?;
        self.advance(quoted.len());
        Ok(decoded)
    }

    fn nested<T>(
        &mut self,
        open: char,
        close: char,
        expected: &'static str,
        rule: impl FnOnce(&mut Self) -> Result<T, ParseError>,
    ) -> Result<T, ParseError> {
        self.advance(open.len_utf8());
        self.depth += 1;
        if self.depth > self.limits.max_depth {
            return Err(self.error(ParseErrorKind::TooDeep {
                max: self.limits.max_depth,
            }));
        }
        let parsed = rule(self)?;
        self.skip_whitespace();
        if !self.next_is(close) {
            return Err(self.error(ParseErrorKind::Expected(expected)));
        }
        self.advance(close.len_utf8());
        self.depth -= 1;
        Ok(parsed)
    }

    fn take_keyword(&mut self, keyword: &str) -> bool {
        let rest = self.rest();
        let trimmed = rest.trim_start();
        let matches = trimmed
            .get(..keyword.len())
            .is_some_and(|word| word.eq_ignore_ascii_case(keyword))
            && trimmed.get(keyword.len()..).is_some_and(|after| {
                after.is_empty() || after.starts_with(|c: char| c.is_whitespace() || c == '(')
            });
        if matches {
            self.advance(rest.len() - trimmed.len() + keyword.len());
        }
        matches
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !accept(c)).unwrap_or(rest.len());
        self.advance(end);
        rest.get(..end).unwrap_or_default()
    }

    fn skip_whitespace(&mut self) {
        let rest = self.rest();
        self.advance(rest.len() - rest.trim_start().len());
    }

    fn next_is(&self, expected: char) -> bool {
        self.rest().starts_with(expected)
    }

    fn advance(&mut self, bytes: usize) {
        self.position += bytes;
    }

    fn rest(&self) -> &'a str {
        self.input.get(self.position..).unwrap_or_default()
    }

    fn error(&self, kind: ParseErrorKind) -> ParseError {
        ParseError {
            kind,
            offset: self.position,
        }
    }
}
