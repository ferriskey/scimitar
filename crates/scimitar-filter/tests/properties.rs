#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use proptest::prelude::*;
use scimitar_filter::{
    AttributeTest, CommonAttributeTypes, CompValue, CompareOp, Expr, Filter, FilterTerm, PatchPath,
    ValueFilter, ValuePath,
};
use serde_json::json;

fn value() -> impl Strategy<Value = CompValue> {
    prop_oneof![
        any::<String>().prop_map(CompValue::String),
        any::<i64>().prop_map(|n| CompValue::Number(n.into())),
        any::<bool>().prop_map(CompValue::Boolean),
        Just(CompValue::Null),
    ]
}

fn attribute_test() -> impl Strategy<Value = AttributeTest> {
    let path = "([a-z]{1,5}:[a-z0-9.:]{1,8}:)?[a-zA-Z][a-zA-Z0-9_-]{0,6}(\\.[a-zA-Z]{1,4})?"
        .prop_map(|raw| raw.parse().unwrap());
    let op = prop::sample::select(CompareOp::ALL.to_vec());
    (path, op, value(), any::<bool>()).prop_map(|(path, op, value, present)| {
        let is_plain_equality = matches!(op, CompareOp::Equal | CompareOp::NotEqual);
        if present {
            AttributeTest::Present(path)
        } else if is_plain_equality || matches!(value, CompValue::String(_)) {
            AttributeTest::Compare { path, op, value }
        } else {
            AttributeTest::Compare {
                path,
                op: CompareOp::Equal,
                value,
            }
        }
    })
}

fn expr<T: Clone + std::fmt::Debug + 'static>(
    term: impl Strategy<Value = T> + 'static,
) -> impl Strategy<Value = Expr<T>> {
    term.prop_map(Expr::Term).prop_recursive(4, 24, 3, |inner| {
        prop_oneof![
            (inner.clone(), inner.clone()).prop_map(|(a, b)| a.and(b)),
            (inner.clone(), inner.clone()).prop_map(|(a, b)| a.or(b)),
            inner.prop_map(Expr::negated),
        ]
    })
}

fn filter() -> impl Strategy<Value = Filter> {
    let value_filter = expr(attribute_test()).boxed();
    let value_path = value_filter.prop_map(|filter: ValueFilter| {
        FilterTerm::ValuePath(ValuePath {
            path: "emails".parse().unwrap(),
            filter,
        })
    });
    expr(prop_oneof![
        3 => attribute_test().prop_map(FilterTerm::Attribute),
        1 => value_path,
    ])
}

proptest! {
    #[test]
    fn printing_then_parsing_is_the_identity(filter in filter()) {
        let printed = filter.to_string();
        prop_assert_eq!(printed.parse::<Filter>(), Ok(filter), "{}", printed);
    }

    #[test]
    fn arbitrary_text_never_panics(raw in any::<String>()) {
        let _ = raw.parse::<Filter>();
        let _ = raw.parse::<PatchPath>();
    }

    #[test]
    fn text_close_to_the_grammar_never_panics(
        raw in "(\\(|\\)|\\[|\\]|not|and|or|eq|pr|co| |\"|\\\\|a|\\.|:|é|1|-|true|null){0,40}"
    ) {
        if let Ok(filter) = raw.parse::<Filter>() {
            let resource = json!({"a": [{"a": "x", "b": 1}], "not": null});
            let _ = filter.matches(&resource, &CommonAttributeTypes);
            prop_assert_eq!(filter.to_string().parse::<Filter>(), Ok(filter));
        }
        let _ = raw.parse::<PatchPath>();
    }
}
