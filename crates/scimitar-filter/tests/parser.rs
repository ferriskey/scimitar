#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use scimitar_filter::{
    AttrPath, AttributeTest, CompValue, CompareOp, Expr, Filter, FilterTerm, Limits, ParseError,
    ParseErrorKind, PatchPath, ValueFilter, ValuePath,
};

fn path(raw: &str) -> AttrPath {
    raw.parse().unwrap()
}

fn text(value: &str) -> CompValue {
    CompValue::String(value.to_owned())
}

fn test(raw: &str, op: CompareOp, value: CompValue) -> AttributeTest {
    AttributeTest::Compare {
        path: path(raw),
        op,
        value,
    }
}

fn term(test: AttributeTest) -> Filter {
    Expr::Term(FilterTerm::Attribute(test))
}

fn pr(raw: &str) -> Filter {
    term(AttributeTest::Present(path(raw)))
}

fn parse(raw: &str) -> Filter {
    raw.parse().unwrap_or_else(|e| panic!("{raw}: {e}"))
}

fn kind(raw: &str) -> ParseErrorKind {
    match raw.parse::<Filter>() {
        Ok(filter) => panic!("{raw} parsed as {filter:?}"),
        Err(ParseError { kind, .. }) => kind,
    }
}

#[test]
fn every_operator_parses_in_any_case() {
    let table = [
        ("eq", CompareOp::Equal),
        ("ne", CompareOp::NotEqual),
        ("co", CompareOp::Contains),
        ("sw", CompareOp::StartsWith),
        ("ew", CompareOp::EndsWith),
        ("gt", CompareOp::GreaterThan),
        ("ge", CompareOp::GreaterOrEqual),
        ("lt", CompareOp::LessThan),
        ("le", CompareOp::LessOrEqual),
    ];
    for (name, op) in table {
        for spelling in [name.to_owned(), name.to_uppercase(), {
            let (head, tail) = name.split_at(1);
            head.to_uppercase() + tail
        }] {
            let raw = format!("userName {spelling} \"bjensen\"");
            assert_eq!(
                parse(&raw),
                term(test("userName", op, text("bjensen"))),
                "{raw}"
            );
        }
    }
    for raw in ["title pr", "title PR", "TITLE Pr", "  title   pr  "] {
        assert_eq!(parse(raw), pr("title"), "{raw}");
    }
}

#[test]
fn comparison_values_follow_json() {
    let table = [
        ("a eq null", CompValue::Null),
        ("a eq true", CompValue::Boolean(true)),
        ("a eq False", CompValue::Boolean(false)),
        ("a eq 42", CompValue::Number(42.into())),
        ("a eq -7", CompValue::Number((-7).into())),
        (
            "a eq 1.5e3",
            CompValue::Number(serde_json::Number::from_f64(1500.0).unwrap()),
        ),
        (r#"a eq """#, text("")),
        (r#"a eq "O'Malley""#, text("O'Malley")),
        (
            r#"a eq "say \"hi\" \\ \u00e9\n""#,
            text("say \"hi\" \\ é\n"),
        ),
        (
            r#"a eq "héé 日本 (x) [y] and""#,
            text("héé 日本 (x) [y] and"),
        ),
    ];
    for (raw, value) in table {
        assert_eq!(
            parse(raw),
            term(test("a", CompareOp::Equal, value)),
            "{raw}"
        );
    }
}

#[test]
fn not_binds_tighter_than_and_which_binds_tighter_than_or() {
    let (a, b, c) = (pr("a"), pr("b"), pr("c"));
    let table = [
        (
            "a pr and b pr or c pr",
            a.clone().and(b.clone()).or(c.clone()),
        ),
        (
            "a pr or b pr and c pr",
            a.clone().or(b.clone().and(c.clone())),
        ),
        (
            "(a pr or b pr) and c pr",
            a.clone().or(b.clone()).and(c.clone()),
        ),
        (
            "a pr and (b pr or c pr)",
            a.clone().and(b.clone().or(c.clone())),
        ),
        ("not (a pr) and b pr", a.clone().negated().and(b.clone())),
        ("not (a pr and b pr)", a.clone().and(b.clone()).negated()),
        ("NOT(a pr) OR b pr", a.clone().negated().or(b.clone())),
        ("not (not (a pr))", a.clone().negated().negated()),
        ("((a pr))", a.clone()),
        (
            "a pr and b pr and c pr",
            Expr::And(vec![a.clone(), b.clone(), c.clone()]),
        ),
        ("a pr and (b pr and c pr)", Expr::And(vec![a, b, c])),
    ];
    for (raw, expected) in table {
        assert_eq!(parse(raw), expected, "{raw}");
    }
}

#[test]
fn keywords_are_still_usable_as_attribute_names() {
    assert_eq!(parse("not pr"), pr("not"));
    assert_eq!(parse("and pr and or pr"), pr("and").and(pr("or")));
    assert_eq!(
        parse("order pr or android pr"),
        pr("order").or(pr("android"))
    );
}

#[test]
fn value_paths_apply_to_one_element() {
    let work: ValueFilter = Expr::Term(test("type", CompareOp::Equal, text("work")));
    let domain = Expr::Term(test("value", CompareOp::Contains, text("@example.com")));
    let emails = |filter| {
        Filter::Term(FilterTerm::ValuePath(ValuePath {
            path: path("emails"),
            filter,
        }))
    };

    assert_eq!(parse(r#"emails[type eq "work"]"#), emails(work.clone()));
    assert_eq!(
        parse(r#"emails[type eq "work" and value co "@example.com"]"#),
        emails(work.clone().and(domain.clone()))
    );
    assert_eq!(
        parse(r#"emails[type eq "work"].value co "@example.com""#),
        emails(work.clone().and(domain.clone()))
    );
    assert_eq!(
        parse(r#"emails[not (type eq "work")] or title pr"#),
        emails(work.negated()).or(pr("title"))
    );
}

#[test]
fn attribute_paths_accept_schema_uris() {
    let enterprise = "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User";
    let parsed = path(&format!("{enterprise}:manager.displayName"));
    assert_eq!(parsed.schema(), Some(enterprise));
    assert_eq!(parsed.name().as_str(), "manager");
    assert_eq!(parsed.sub_attribute().unwrap().as_str(), "displayName");

    assert_eq!(path("userName").schema(), None);
    assert_eq!(
        path("members.$ref").sub_attribute().unwrap().as_str(),
        "$ref"
    );
    assert_eq!(path("USERNAME"), path("userName"));
    assert_eq!(
        path("URN:IETF:params:scim:schemas:core:2.0:User:USERNAME"),
        path("urn:ietf:params:scim:schemas:core:2.0:User:userName")
    );
}

#[test]
fn the_filters_printed_in_rfc_7644_parse() {
    for raw in [
        r#"userName eq "bjensen""#,
        r#"userName Eq "john""#,
        r#"name.familyName co "O'Malley""#,
        r#"userName sw "J""#,
        r#"urn:ietf:params:scim:schemas:core:2.0:User:userName sw "J""#,
        "title pr",
        r#"meta.lastModified gt "2011-05-13T04:42:34Z""#,
        r#"meta.lastModified ge "2011-05-13T04:42:34Z""#,
        r#"meta.lastModified lt "2011-05-13T04:42:34Z""#,
        r#"meta.lastModified le "2011-05-13T04:42:34Z""#,
        r#"title pr and userType eq "Employee""#,
        r#"title pr or userType eq "Intern""#,
        r#"schemas eq "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User""#,
        "userType eq \"Employee\" and (emails co \"example.com\" or\n  emails.value co \"example.org\")",
        "userType ne \"Employee\" and not (emails co \"example.com\" or\n  emails.value co \"example.org\")",
        r#"userType eq "Employee" and (emails.type eq "work")"#,
        "userType eq \"Employee\" and emails[type eq \"work\" and\n  value co \"@example.com\"]",
        "emails[type eq \"work\" and value co \"@example.com\"] or\n  ims[type eq \"xmpp\" and value co \"@foo.com\"]",
    ] {
        parse(raw);
    }
}

#[test]
fn malformed_filters_are_rejected_with_a_reason() {
    use ParseErrorKind as K;

    let expected_path = K::Expected("an attribute path");
    let table = [
        ("", expected_path.clone()),
        ("   ", expected_path.clone()),
        ("()", expected_path.clone()),
        ("title", K::Expected("an operator")),
        ("title eq", K::Expected("a comparison value")),
        ("title eq )", K::Expected("a comparison value")),
        (r#"title regex "a""#, K::UnknownOperator("regex".into())),
        (r#"title eq "open"#, K::Expected("a closing `\"`")),
        (r#"title eq "a\""#, K::Expected("a closing `\"`")),
        (r#"title eq "\x""#, K::InvalidValue(r#""\x""#.into())),
        ("title eq \"a\u{1}\"", K::InvalidValue("\"a\u{1}\"".into())),
        ("externalId eq jyoung", K::InvalidValue("jyoung".into())),
        ("a eq 01", K::InvalidValue("01".into())),
        ("a eq 1e999", K::InvalidValue("1e999".into())),
        ("a eq NULL", K::InvalidValue("NULL".into())),
        ("a gt true", K::IncompatibleValue(CompareOp::GreaterThan)),
        ("a le null", K::IncompatibleValue(CompareOp::LessOrEqual)),
        ("a co 5", K::IncompatibleValue(CompareOp::Contains)),
        ("a pr and", expected_path.clone()),
        ("and a pr", K::UnknownOperator("a".into())),
        ("a pr b pr", K::TrailingInput),
        ("a pr)", K::TrailingInput),
        ("a pr xor b pr", K::TrailingInput),
        ("(a pr", K::Expected("`)`")),
        ("not a pr", K::UnknownOperator("a".into())),
        ("emails[type pr", K::Expected("`]`")),
        ("emails[]", expected_path),
        ("emails[a[b pr]]", K::NestedValuePath),
        ("emails[type pr].", K::InvalidPath(String::new())),
        ("emails[type pr].value", K::Expected("an operator")),
        ("a.b.c pr", K::InvalidPath("a.b.c".into())),
        ("a. pr", K::InvalidPath("a.".into())),
        (".a pr", K::InvalidPath(".a".into())),
        ("1a pr", K::InvalidPath("1a".into())),
        ("é pr", K::InvalidPath("é".into())),
        ("urn:a: pr", K::InvalidPath("urn:a:".into())),
        ("nocolon:a pr", K::InvalidPath("nocolon:a".into())),
        ("$ pr", K::InvalidPath("$".into())),
    ];
    for (raw, expected) in table {
        assert_eq!(kind(raw), expected, "{raw:?}");
    }
}

#[test]
fn errors_point_at_the_offending_offset() {
    let error = r#"title pr and name regex "a""#.parse::<Filter>().unwrap_err();
    assert_eq!(error.offset, 18);
    assert_eq!(
        error.to_string(),
        "the operator `regex` is not supported at offset 18"
    );
}

#[test]
fn length_and_depth_are_bounded() {
    let limits = Limits {
        max_length: 64,
        max_depth: 3,
        max_terms: 4,
    };
    assert!(Filter::parse("(((a pr)))", limits).is_ok());
    for too_deep in ["((((a pr))))", "not (((e[a pr])))", "((not (not (a pr))))"] {
        let error = Filter::parse(too_deep, limits).unwrap_err();
        assert_eq!(error.kind, ParseErrorKind::TooDeep { max: 3 }, "{too_deep}");
    }
    let error = Filter::parse(&"a".repeat(65), limits).unwrap_err();
    assert_eq!(error.kind, ParseErrorKind::TooLong { max: 64 });

    assert!("(".repeat(16 * 1024).parse::<Filter>().is_err());
    assert!("not(".repeat(4 * 1024).parse::<Filter>().is_err());
    let flat = |terms| vec!["a pr"; terms].join(" and ");
    assert!(matches!(parse(&flat(256)), Expr::And(operands) if operands.len() == 256));
    assert_eq!(kind(&flat(257)), ParseErrorKind::TooManyTerms { max: 256 });
    let nested = Filter::parse("a[b pr or c pr or d pr or e pr or f pr]", limits).unwrap_err();
    assert_eq!(nested.kind, ParseErrorKind::TooManyTerms { max: 4 });
    assert_eq!(parse("a pr and not (b[c pr or d pr])").term_count(), 3);
}

#[test]
fn patch_paths_from_rfc_7644_parse_and_print_back() {
    for raw in [
        "members",
        "name.familyName",
        r#"addresses[type eq "work"]"#,
        r#"members[value eq "2819c223-7f76-453a-919d-413861904646"]"#,
        r#"members[value eq "2819c223-7f76-453a-919d-413861904646"].displayName"#,
        r#"emails[type eq "work" and value ew "example.com"]"#,
        "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:employeeNumber",
    ] {
        assert_eq!(raw.parse::<PatchPath>().unwrap().to_string(), raw);
    }
    let unspaced: PatchPath = r#"members[value eq"2819c223"]"#.parse().unwrap();
    assert_eq!(unspaced.to_string(), r#"members[value eq "2819c223"]"#);
}

#[test]
fn malformed_patch_paths_are_rejected() {
    for raw in [
        "",
        "members[",
        "members[]",
        "members]",
        "members[value eq \"a\"]x",
        "members[value eq \"a\"].",
        "members[value eq \"a\"].a.b",
        "members[0]",
        "userName eq \"a\"",
        "a b",
        "/members/0",
    ] {
        assert!(raw.parse::<PatchPath>().is_err(), "{raw:?}");
    }
}

#[test]
fn printed_numbers_parse_back_to_the_same_value() {
    for number in ["-15e33", "0.1", "9007199254740993", &"6".repeat(109)] {
        let filter: Filter = format!("size ge {number}").parse().unwrap();
        assert_eq!(filter.to_string().parse::<Filter>().unwrap(), filter);
    }
}
