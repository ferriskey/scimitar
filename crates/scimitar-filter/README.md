# scimitar-filter

Parser, evaluator and visitor for SCIM filters and paths (RFC 7644 sections 3.4.2.2 and 3.5.2).

```rust
use scimitar_filter::{CommonAttributeTypes, Filter};
use serde_json::json;

let filter: Filter = r#"active eq true and emails[type eq "work" and value ew "@example.com"]"#.parse()?;
let user = json!({
    "active": true,
    "emails": [{"type": "work", "value": "bjensen@example.com"}]
});
assert!(filter.matches(&user, &CommonAttributeTypes)?);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`AttrPath` parses `name.familyName` and URN-qualified paths. `PatchPath` also accepts `addresses[type eq "work"].streetAddress`.

The parser takes untrusted input. It never panics, and `Limits` bounds the length of the input (16 KiB by default), the nesting depth (32) and the number of comparisons (256). Both parsers have fuzz targets.

`emails[type eq "work"].value eq "a"` is not in the RFC grammar, but Microsoft Entra ID sends it. It parses to `emails[type eq "work" and value eq "a"]`.

## Translating to SQL

A backend implements `AttributeVisitor` to turn the tree into its own query language, and `FilterVisitor` for the value paths. The tree never contains SQL and the visitor decides which attributes are queryable.

```rust
use scimitar_filter::{
    AttrPath, AttributeVisitor, CompValue, CompareOp, Filter, FilterVisitor, ValueFilter,
};

#[derive(Default)]
struct Sql {
    parameters: Vec<String>,
}

fn column(path: &AttrPath) -> Result<&'static str, String> {
    match path.to_string().as_str() {
        "userName" => Ok("user_name"),
        "externalId" => Ok("external_id"),
        other => Err(format!("{other} is not filterable")),
    }
}

impl AttributeVisitor for Sql {
    type Output = String;
    type Error = String;

    fn present(&mut self, path: &AttrPath) -> Result<String, String> {
        Ok(format!("{} IS NOT NULL", column(path)?))
    }

    fn compare(&mut self, path: &AttrPath, op: CompareOp, value: &CompValue) -> Result<String, String> {
        let (CompareOp::Equal, CompValue::String(text)) = (op, value) else {
            return Err(format!("{op} is not supported"));
        };
        self.parameters.push(text.to_lowercase());
        Ok(format!("(lower({}) = ${}) IS TRUE", column(path)?, self.parameters.len()))
    }

    fn and(&mut self, operands: Vec<String>) -> Result<String, String> {
        Ok(format!("({})", operands.join(" AND ")))
    }

    fn or(&mut self, operands: Vec<String>) -> Result<String, String> {
        Ok(format!("({})", operands.join(" OR ")))
    }

    fn not(&mut self, operand: String) -> Result<String, String> {
        Ok(format!("NOT ({operand})"))
    }
}

impl FilterVisitor for Sql {
    fn value_path(&mut self, path: &AttrPath, _: &ValueFilter) -> Result<String, String> {
        Err(format!("{path} is not filterable"))
    }
}

let filter: Filter = r#"userName eq "BJensen" and not (externalId pr)"#.parse()?;
let mut sql = Sql::default();
assert_eq!(
    filter.accept(&mut sql)?,
    "((lower(user_name) = $1) IS TRUE AND NOT (external_id IS NOT NULL))"
);
assert_eq!(sql.parameters, ["bjensen"]);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Keep `IS TRUE`. A comparison with an unassigned attribute is false in SCIM, so its negation is true, whereas SQL yields `NULL` for both. [`tests/sql_translation.rs`](https://github.com/ferriskey/scimitar/blob/main/crates/scimitar-filter/tests/sql_translation.rs) shows the translation of value paths and of `LIKE` operands.
