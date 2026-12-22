#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use scimitar_types::{
    AttributeDefinition, Schema, enterprise_user_schema, group_schema, user_schema,
};

fn characteristics(prefix: &str, attributes: &[AttributeDefinition], into: &mut BTreeSet<String>) {
    for a in attributes {
        let path = format!("{prefix}{}", a.name);
        for characteristic in [
            format!("type={:?}", a.kind),
            format!("multiValued={}", a.multi_valued),
            format!("required={}", a.required),
            format!("caseExact={}", a.case_exact),
            format!("mutability={:?}", a.mutability),
            format!("returned={:?}", a.returned),
            format!("uniqueness={:?}", a.uniqueness),
            format!("canonicalValues={:?}", a.canonical_values),
            format!("referenceTypes={:?}", a.reference_types),
        ] {
            into.insert(format!("{path} {characteristic}"));
        }
        characteristics(&format!("{path}."), &a.sub_attributes, into);
    }
}

fn of(schema: &Schema) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    characteristics("", &schema.attributes, &mut set);
    set
}

fn published(id: &str) -> Schema {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rfc7643/8.7.1-1.json");
    let schemas: Vec<Schema> = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    schemas.into_iter().find(|schema| schema.id == id).unwrap()
}

fn assert_only_deviates_by(schema: &Schema, changed: &[&str], added_attributes: &[&str]) {
    let ours = of(schema);
    let theirs = of(&published(&schema.id));

    let missing: Vec<_> = theirs
        .difference(&ours)
        .map(|line| line.rsplit_once('=').unwrap().0.to_owned())
        .collect();
    assert_eq!(missing, changed, "{}", schema.id);

    let known: BTreeSet<_> = theirs
        .iter()
        .map(|line| line.split_once(' ').unwrap().0.to_owned())
        .collect();
    let added: BTreeSet<_> = ours
        .iter()
        .map(|line| line.split_once(' ').unwrap().0.to_owned())
        .filter(|path| !known.contains(path))
        .collect();
    assert_eq!(added.into_iter().collect::<Vec<_>>(), added_attributes);
}

#[test]
fn user_schema_matches_the_rfc() {
    assert_only_deviates_by(
        &user_schema(),
        &[
            "groups.$ref caseExact",
            "groups.value caseExact",
            "photos.value caseExact",
            "profileUrl caseExact",
            "x509Certificates.value caseExact",
        ],
        &["addresses.primary"],
    );
}

#[test]
fn group_schema_matches_the_rfc() {
    assert_only_deviates_by(
        &group_schema(),
        &[
            "displayName required",
            "members.$ref caseExact",
            "members.value caseExact",
        ],
        &["members.display"],
    );
}

#[test]
fn enterprise_user_schema_matches_the_rfc() {
    assert_only_deviates_by(
        &enterprise_user_schema(),
        &["manager.$ref caseExact", "manager.value caseExact"],
        &[],
    );
}
