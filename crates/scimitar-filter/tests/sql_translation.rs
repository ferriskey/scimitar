#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use scimitar_filter::{
    AttrPath, AttributeVisitor, CompValue, CompareOp, Filter, FilterVisitor, ValueFilter,
};

#[derive(Debug, PartialEq)]
struct Unsupported(String);

struct Postgres<'p> {
    columns: fn(&str) -> Option<&'static str>,
    parameters: &'p mut Vec<String>,
}

impl Postgres<'_> {
    fn column(&self, path: &AttrPath) -> Result<&'static str, Unsupported> {
        (self.columns)(&path.to_string()).ok_or_else(|| Unsupported(path.to_string()))
    }

    fn bind(&mut self, value: String) -> String {
        self.parameters.push(value);
        format!("${}", self.parameters.len())
    }
}

fn escape_like(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

impl AttributeVisitor for Postgres<'_> {
    type Output = String;
    type Error = Unsupported;

    fn present(&mut self, path: &AttrPath) -> Result<String, Unsupported> {
        Ok(format!("{} IS NOT NULL", self.column(path)?))
    }

    fn compare(
        &mut self,
        path: &AttrPath,
        op: CompareOp,
        value: &CompValue,
    ) -> Result<String, Unsupported> {
        let column = self.column(path)?;
        let CompValue::String(text) = value else {
            return Err(Unsupported(value.to_string()));
        };
        let text = text.to_lowercase();
        let (sql_operator, operand) = match op {
            CompareOp::Equal => ("=", text),
            CompareOp::NotEqual => ("IS DISTINCT FROM", text),
            CompareOp::Contains => ("LIKE", format!("%{}%", escape_like(&text))),
            CompareOp::StartsWith => ("LIKE", format!("{}%", escape_like(&text))),
            CompareOp::EndsWith => ("LIKE", format!("%{}", escape_like(&text))),
            other => return Err(Unsupported(other.to_string())),
        };
        let parameter = self.bind(operand);
        Ok(format!(
            "(lower({column}) {sql_operator} {parameter}) IS TRUE"
        ))
    }

    fn and(&mut self, operands: Vec<String>) -> Result<String, Unsupported> {
        Ok(format!("({})", operands.join(" AND ")))
    }

    fn or(&mut self, operands: Vec<String>) -> Result<String, Unsupported> {
        Ok(format!("({})", operands.join(" OR ")))
    }

    fn not(&mut self, operand: String) -> Result<String, Unsupported> {
        Ok(format!("NOT ({operand})"))
    }
}

impl FilterVisitor for Postgres<'_> {
    fn value_path(&mut self, path: &AttrPath, filter: &ValueFilter) -> Result<String, Unsupported> {
        if path.name() != "emails" {
            return Err(Unsupported(path.to_string()));
        }
        let mut emails = Postgres {
            columns: |path| match path {
                "value" => Some("e.address"),
                "type" => Some("e.kind"),
                _ => None,
            },
            parameters: self.parameters,
        };
        let condition = filter.accept(&mut emails)?;
        Ok(format!(
            "EXISTS (SELECT 1 FROM user_emails e WHERE e.user_id = u.id AND {condition})"
        ))
    }
}

fn translate(raw: &str) -> Result<(String, Vec<String>), Unsupported> {
    let mut parameters = Vec::new();
    let sql = raw.parse::<Filter>().unwrap().accept(&mut Postgres {
        columns: |path| match path {
            "userName" => Some("u.user_name"),
            "title" => Some("u.title"),
            _ => None,
        },
        parameters: &mut parameters,
    })?;
    Ok((sql, parameters))
}

#[test]
fn a_backend_translates_the_tree_to_bound_sql() {
    let (sql, parameters) = translate(
        r#"userName sw "B_" and (title pr or not (emails[type eq "work" and value co "x"]))"#,
    )
    .unwrap();

    assert_eq!(
        sql,
        concat!(
            "((lower(u.user_name) LIKE $1) IS TRUE AND (u.title IS NOT NULL OR NOT (",
            "EXISTS (SELECT 1 FROM user_emails e WHERE e.user_id = u.id AND (",
            "(lower(e.kind) = $2) IS TRUE AND (lower(e.address) LIKE $3) IS TRUE)))))"
        )
    );
    assert_eq!(parameters, ["b\\_%", "work", "%x%"]);
}

#[test]
fn a_backend_can_refuse_an_attribute() {
    assert_eq!(
        translate(r#"password eq "a""#),
        Err(Unsupported("password".to_owned()))
    );
}
