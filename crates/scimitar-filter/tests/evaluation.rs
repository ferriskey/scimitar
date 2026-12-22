#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use scimitar_filter::{
    AttrPath, AttributeTypes, CommonAttributeTypes, CompareOp, EvaluationError, Filter, ValueType,
};
use serde_json::{Value, json};

struct UserTypes;

impl AttributeTypes for UserTypes {
    fn value_type(&self, path: &AttrPath) -> Option<ValueType> {
        CommonAttributeTypes
            .value_type(path)
            .or_else(|| match path.to_string().as_str() {
                "active" | "emails.primary" => Some(ValueType::Boolean),
                "x509Certificates" | "emails" => Some(ValueType::Complex),
                "x509Certificates.value" => Some(ValueType::Binary),
                "loginCount" => Some(ValueType::Number),
                "badge" => Some(ValueType::CaseExactString),
                _ => None,
            })
    }
}

fn user() -> Value {
    json!({
        "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User",
                    "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User"],
        "id": "Ab1",
        "userName": "BJensen",
        "name": {"familyName": "O'Malley", "givenName": "Bárbara"},
        "title": "",
        "active": true,
        "loginCount": 10,
        "badge": "Blue",
        "emails": [
            {"value": "bjensen@example.com", "type": "work", "primary": true},
            {"value": "babs@jensen.org", "type": "home"}
        ],
        "x509Certificates": [{"value": "MIID"}],
        "tags": ["red", "green"],
        "addresses": [],
        "nickName": null,
        "meta": {"resourceType": "User", "lastModified": "2011-05-13T04:42:34Z"},
        "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User": {
            "department": "Tour Operations", "manager": {"value": "26118915"}
        }
    })
}

fn matches(raw: &str) -> bool {
    let filter: Filter = raw.parse().unwrap_or_else(|e| panic!("{raw}: {e}"));
    filter
        .matches(&user(), &UserTypes)
        .unwrap_or_else(|e| panic!("{raw}: {e}"))
}

#[test]
fn filters_select_the_expected_resources() {
    let table = [
        (r#"userName eq "bjensen""#, true),
        (r#"USERNAME eq "bjensen""#, true),
        (r#"userName ne "bjensen""#, false),
        (r#"userName co "JEN""#, true),
        (r#"userName sw "bj""#, true),
        (r#"userName sw "jensen""#, false),
        (r#"userName ew "SEN""#, true),
        (r#"userName gt "bjensem""#, true),
        (r#"userName lt "bjensen""#, false),
        (r#"userName le "bjensen""#, true),
        (r#"name.givenName eq "BÁRBARA""#, true),
        (r#"name.familyName co "o'mal""#, true),
        (r#"id eq "ab1""#, false),
        (r#"id eq "Ab1""#, true),
        (r#"badge sw "blue""#, false),
        (r#"meta.resourceType eq "user""#, false),
        ("active eq true", true),
        ("active ne true", false),
        (r#"active eq "true""#, false),
        ("loginCount gt 9", true),
        ("loginCount eq 10.0", true),
        ("loginCount lt 9.5", false),
        (r#"loginCount eq "10""#, false),
        ("title pr", false),
        ("nickName pr", false),
        ("addresses pr", false),
        ("name pr", true),
        ("unknown pr", false),
        (r#"unknown eq "a""#, false),
        (r#"unknown ne "a""#, true),
        ("nickName eq null", true),
        ("userName ne null", true),
        ("userName eq null", false),
        (r#"meta.lastModified ge "2011-05-13T04:42:34Z""#, true),
        (r#"meta.lastModified eq "2011-05-13T06:42:34+02:00""#, true),
        (r#"meta.lastModified gt "2011-05-13T04:42:33.999Z""#, true),
        (r#"meta.lastModified lt "2011-05-13T04:42:34Z""#, false),
        (r#"meta.lastModified gt "yesterday""#, false),
        (r#"emails co "jensen.org""#, true),
        (r#"emails.type eq "home""#, true),
        (r#"emails.type ne "work""#, true),
        (r#"emails[type eq "work" and value co "jensen.org"]"#, false),
        (r#"emails[type eq "home" and value co "jensen.org"]"#, true),
        (
            r#"emails[type eq "work"].value eq "bjensen@example.com""#,
            true,
        ),
        (
            r#"emails[type eq "home"].value eq "bjensen@example.com""#,
            false,
        ),
        ("emails[not (primary eq true)]", true),
        (r#"tags eq "GREEN""#, true),
        (r#"tags[value eq "green"]"#, true),
        (
            r#"schemas eq "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User""#,
            true,
        ),
        (
            r#"urn:ietf:params:scim:schemas:core:2.0:User:userName eq "bjensen""#,
            true,
        ),
        (
            r#"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:department sw "tour""#,
            true,
        ),
        (
            r#"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:manager.value eq "26118915""#,
            true,
        ),
        (
            r#"urn:ietf:params:scim:schemas:extension:enterprise:2.0:User:manager eq "26118915""#,
            true,
        ),
        (r#"urn:example:other:2.0:User:userName pr"#, false),
        (r#"title pr or userName sw "b""#, true),
        (r#"title pr and userName sw "b""#, false),
        (r#"not (title pr) and userName sw "b""#, true),
    ];
    for (raw, expected) in table {
        assert_eq!(matches(raw), expected, "{raw}");
    }
}

#[test]
fn ordering_and_substring_operators_fail_on_booleans_and_binaries() {
    for (raw, op) in [
        (r#"active gt "a""#, CompareOp::GreaterThan),
        (r#"active co "t""#, CompareOp::Contains),
        (r#"x509Certificates.value le "a""#, CompareOp::LessOrEqual),
        (r#"x509Certificates sw "MI""#, CompareOp::StartsWith),
        (r#"emails[primary ge "a"]"#, CompareOp::GreaterOrEqual),
        (r#"loginCount ew "0""#, CompareOp::EndsWith),
    ] {
        let filter: Filter = raw.parse().unwrap();
        let error = filter.matches(&user(), &UserTypes).unwrap_err();
        let EvaluationError::UnsupportedComparison { op: found, .. } = error else {
            panic!("{raw}: {error}");
        };
        assert_eq!(found, op, "{raw}");
    }
}

#[test]
fn resources_that_are_not_objects_match_nothing() {
    let filter: Filter = "userName pr".parse().unwrap();
    for resource in [json!(null), json!([]), json!("userName"), json!(1)] {
        assert_eq!(filter.matches(&resource, &CommonAttributeTypes), Ok(false));
    }
}
