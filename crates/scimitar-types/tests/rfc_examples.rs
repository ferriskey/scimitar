#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use scimitar_types::{
    BulkRequest, BulkResponse, ErrorResponse, Group, ListResponse, PatchRequest, ResourceType,
    Schema, SearchRequest, ServiceProviderConfig, User,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(name: &str) -> Value {
    let raw = fs::read_to_string(fixtures().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn without_unassigned(value: Value) -> Value {
    match value {
        Value::Object(members) => members
            .into_iter()
            .map(|(name, member)| (name, without_unassigned(member)))
            .filter(|(_, member)| !member.is_null() && *member != json!([]))
            .collect(),
        Value::Array(items) => items.into_iter().map(without_unassigned).collect(),
        scalar => scalar,
    }
}

fn round_trip<T: Serialize + DeserializeOwned>(name: &str, original: &Value) -> Value {
    let typed: T =
        serde_json::from_value(original.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
    serde_json::to_value(typed).unwrap()
}

fn assert_round_trips<T: Serialize + DeserializeOwned>(name: &str) {
    let original = read(name);
    assert_eq!(
        without_unassigned(round_trip::<T>(name, &original)),
        without_unassigned(original),
        "{name}"
    );
}

const USERS: [&str; 12] = [
    "rfc7643/3-1.json",
    "rfc7643/8.1-1.json",
    "rfc7643/8.2-1.json",
    "rfc7643/8.3-1.json",
    "rfc7644/3.3-1.json",
    "rfc7644/3.3-2.json",
    "rfc7644/3.4.1-1.json",
    "rfc7644/3.5.1-1.json",
    "rfc7644/3.5.1-2.json",
    "rfc7644/3.9-1.json",
    "rfc7644/3.14-1.json",
    "rfc7644/3.14-2.json",
];
const GROUPS: [&str; 2] = ["rfc7643/8.4-1.json", "rfc7644/3.7.2-3.json"];
const SERVICE_PROVIDER_CONFIGS: [&str; 1] = ["rfc7643/8.5-1.json"];
const RESOURCE_TYPE_ARRAYS: [&str; 1] = ["rfc7643/8.6-1.json"];
const SCHEMA_ARRAYS: [&str; 2] = ["rfc7643/8.7.1-1.json", "rfc7643/8.7.2-1.json"];
const PARTIAL_LISTS: [&str; 3] = [
    "rfc7644/3.4.2-1.json",
    "rfc7644/3.4.2.4-1.json",
    "rfc7644/3.4.3-2.json",
];
const GROUP_LISTS: [&str; 1] = ["rfc7644/3.7.1-2.json"];
const RESOURCE_TYPE_LISTS: [&str; 1] = ["rfc7644/4-1.json"];
const SEARCHES: [&str; 1] = ["rfc7644/3.4.3-1.json"];
const PATCHES: [&str; 12] = [
    "rfc7644/3.5.2-1.json",
    "rfc7644/3.5.2.1-1.json",
    "rfc7644/3.5.2.1-2.json",
    "rfc7644/3.5.2.2-1.json",
    "rfc7644/3.5.2.2-2.json",
    "rfc7644/3.5.2.2-3.json",
    "rfc7644/3.5.2.2-4.json",
    "rfc7644/3.5.2.2-5.json",
    "rfc7644/3.5.2.3-1.json",
    "rfc7644/3.5.2.3-2.json",
    "rfc7644/3.5.2.3-3.json",
    "rfc7644/3.5.2.3-4.json",
];
const BULK_REQUESTS: [&str; 4] = [
    "rfc7644/3.7.1-1.json",
    "rfc7644/3.7.2-1.json",
    "rfc7644/3.7.2-4.json",
    "rfc7644/3.7.3-1.json",
];
const BULK_RESPONSES: [&str; 4] = [
    "rfc7644/3.7.2-2.json",
    "rfc7644/3.7.3-2.json",
    "rfc7644/3.7.3-3.json",
    "rfc7644/3.7.3-4.json",
];
const ERRORS: [&str; 5] = [
    "rfc7644/3.6-1.json",
    "rfc7644/3.7.4-1.json",
    "rfc7644/3.12-1.json",
    "rfc7644/3.12-2.json",
    "rfc7644/7.5.2-1.json",
];

#[test]
fn users_round_trip() {
    for name in USERS {
        assert_round_trips::<User>(name);
    }
}

#[test]
fn groups_round_trip() {
    for name in GROUPS {
        assert_round_trips::<Group>(name);
    }
}

#[test]
fn discovery_resources_round_trip() {
    for name in SERVICE_PROVIDER_CONFIGS {
        assert_round_trips::<ServiceProviderConfig>(name);
    }
    for name in RESOURCE_TYPE_ARRAYS {
        assert_round_trips::<Vec<ResourceType>>(name);
    }
    for name in RESOURCE_TYPE_LISTS {
        assert_round_trips::<ListResponse<ResourceType>>(name);
    }
}

#[test]
fn messages_round_trip() {
    for name in PARTIAL_LISTS {
        assert_round_trips::<ListResponse<Value>>(name);
    }
    for name in GROUP_LISTS {
        assert_round_trips::<ListResponse<Group>>(name);
    }
    for name in SEARCHES {
        assert_round_trips::<SearchRequest>(name);
    }
    for name in PATCHES {
        assert_round_trips::<PatchRequest>(name);
    }
    for name in BULK_REQUESTS {
        assert_round_trips::<BulkRequest>(name);
    }
    for name in BULK_RESPONSES {
        assert_round_trips::<BulkResponse>(name);
    }
    for name in ERRORS {
        assert_round_trips::<ErrorResponse>(name);
    }
}

fn assert_contains(actual: &Value, expected: &Value, at: &str) {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => {
            for (name, member) in expected {
                let found = actual
                    .get(name)
                    .unwrap_or_else(|| panic!("{at}/{name} is missing"));
                assert_contains(found, member, &format!("{at}/{name}"));
            }
        }
        (Value::Array(actual), Value::Array(expected)) => {
            assert_eq!(actual.len(), expected.len(), "{at}");
            for (index, (a, e)) in actual.iter().zip(expected).enumerate() {
                assert_contains(a, e, &format!("{at}/{index}"));
            }
        }
        _ => assert_eq!(actual, expected, "{at}"),
    }
}

#[test]
fn schema_definitions_round_trip_with_defaults_made_explicit() {
    for name in SCHEMA_ARRAYS {
        let original = without_unassigned(read(name));
        let actual = without_unassigned(round_trip::<Vec<Schema>>(name, &original));
        assert_contains(&actual, &original, name);
    }
}

#[test]
fn every_fixture_is_covered() {
    let covered: BTreeSet<String> = [
        &USERS[..],
        &GROUPS,
        &SERVICE_PROVIDER_CONFIGS,
        &RESOURCE_TYPE_ARRAYS,
        &SCHEMA_ARRAYS,
        &PARTIAL_LISTS,
        &GROUP_LISTS,
        &RESOURCE_TYPE_LISTS,
        &SEARCHES,
        &PATCHES,
        &BULK_REQUESTS,
        &BULK_RESPONSES,
        &ERRORS,
    ]
    .concat()
    .into_iter()
    .map(str::to_owned)
    .collect();

    let on_disk: BTreeSet<String> = ["rfc7643", "rfc7644"]
        .into_iter()
        .flat_map(|rfc| {
            fs::read_dir(fixtures().join(rfc))
                .unwrap()
                .map(move |entry| format!("{rfc}/{}", entry.unwrap().file_name().display()))
        })
        .collect();

    assert_eq!(covered, on_disk);
}
