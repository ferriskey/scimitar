use std::collections::HashSet;
use std::sync::LazyLock;

use scimitar_types::{
    AttributeDefinition, AttributeType, ETag, Resource, Schema, enterprise_user_schema,
    group_schema, urn, user_schema,
};
use serde_json::{Map, Value};
use tracing::debug;

type Object = Map<String, Value>;

const META: [&str; 5] = [
    "resourceType",
    "created",
    "lastModified",
    "location",
    "version",
];

const CONFIG: [&str; 18] = [
    "documentationUri",
    "patch",
    "bulk",
    "filter",
    "changePassword",
    "sort",
    "etag",
    "authenticationSchemes",
    "meta",
    "supported",
    "maxOperations",
    "maxPayloadSize",
    "maxResults",
    "type",
    "name",
    "description",
    "specUri",
    "primary",
];

static USER: LazyLock<Schema> = LazyLock::new(user_schema);
static GROUP: LazyLock<Schema> = LazyLock::new(group_schema);
static ENTERPRISE_USER: LazyLock<Schema> = LazyLock::new(enterprise_user_schema);

fn core_schema(uri: &str) -> Option<&'static Schema> {
    match uri {
        urn::USER => Some(&USER),
        urn::GROUP => Some(&GROUP),
        _ => None,
    }
}

pub(crate) fn normalize<R: Resource>(resource: Value) -> Value {
    let (Some(core), Value::Object(members)) = (core_schema(R::SCHEMA), &resource) else {
        return resource;
    };
    let mut normalized = Object::new();
    for (name, value) in members {
        if value.is_null() {
            continue;
        }
        if let Some(attribute) = core.attribute(name) {
            normalized.insert(attribute.name.clone(), known_members(attribute, value));
        } else if name.eq_ignore_ascii_case(urn::ENTERPRISE_USER) {
            normalized.insert(urn::ENTERPRISE_USER.to_owned(), enterprise(value));
        } else if name.contains(':') {
            normalized.insert(name.clone(), value.clone());
        } else if name.eq_ignore_ascii_case("schemas") {
            normalized.insert("schemas".to_owned(), value.clone());
        } else if name.eq_ignore_ascii_case("id") {
            normalized.insert("id".to_owned(), value.clone());
        } else if name.eq_ignore_ascii_case("externalId") {
            normalized.insert("externalId".to_owned(), value.clone());
        } else if name.eq_ignore_ascii_case("meta") {
            normalized.insert("meta".to_owned(), meta(value));
        } else {
            debug!(attribute = %name, "unknown attribute ignored");
        }
    }
    let schemas = declared_schemas(normalized.get("schemas"), R::SCHEMA);
    normalized.insert("schemas".to_owned(), schemas);
    Value::Object(normalized)
}

pub(crate) fn normalize_list(list: Value) -> Value {
    envelope(
        list,
        urn::LIST_RESPONSE,
        &["totalResults", "startIndex", "itemsPerPage", "Resources"],
    )
}

pub(crate) fn normalize_bulk(response: Value) -> Value {
    let mut response = envelope(response, urn::BULK_RESPONSE, &["Operations"]);
    if let Some(Value::Array(operations)) = response.get_mut("Operations") {
        for operation in operations {
            *operation = bulk_result(operation.take());
        }
    }
    response
}

pub(crate) fn normalize_config(config: Value) -> Value {
    envelope(
        renamed_throughout(config),
        urn::SERVICE_PROVIDER_CONFIG,
        &[],
    )
}

fn renamed_throughout(value: Value) -> Value {
    match renamed(value, &CONFIG) {
        Value::Object(members) => members
            .into_iter()
            .map(|(name, member)| (name, renamed_throughout(member)))
            .collect(),
        Value::Array(items) => items.into_iter().map(renamed_throughout).collect(),
        simple => simple,
    }
}

fn bulk_result(operation: Value) -> Value {
    let mut result = renamed(
        operation,
        &[
            "method", "bulkId", "version", "location", "status", "response",
        ],
    );
    if let Value::Object(members) = &mut result {
        if members.get("version").is_some_and(|raw| !is_etag(raw)) {
            members.remove("version");
        }
        if let Some(Value::Number(status)) = members.get("status") {
            let status = status.to_string();
            members.insert("status".to_owned(), status.into());
        }
        if let Some(Value::String(method)) = members.get_mut("method") {
            method.make_ascii_uppercase();
        }
    }
    result
}

fn envelope(message: Value, schema: &str, names: &[&str]) -> Value {
    let mut message = renamed(renamed(message, names), &["schemas"]);
    if let Value::Object(members) = &mut message {
        let schemas = declared_schemas(members.get("schemas"), schema);
        members.insert("schemas".to_owned(), schemas);
    }
    message
}

fn renamed(value: Value, names: &[&str]) -> Value {
    let Value::Object(members) = value else {
        return value;
    };
    members
        .into_iter()
        .map(|(key, member)| {
            let known = names.iter().find(|name| name.eq_ignore_ascii_case(&key));
            (known.map_or(key, |name| (*name).to_owned()), member)
        })
        .collect()
}

fn is_etag(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|raw| raw.parse::<ETag>().is_ok())
}

fn known_members(attribute: &AttributeDefinition, value: &Value) -> Value {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| known_members(attribute, item))
            .collect(),
        Value::Object(members) if attribute.kind == AttributeType::Complex => members
            .iter()
            .filter(|(_, value)| !value.is_null())
            .filter_map(|(name, value)| {
                let sub_attribute = attribute.sub_attribute(name);
                if sub_attribute.is_none() {
                    debug!(attribute = %attribute.name, sub_attribute = %name, "unknown attribute ignored");
                }
                Some((sub_attribute?.name.clone(), value.clone()))
            })
            .collect(),
        simple => simple.clone(),
    }
}

fn enterprise(value: &Value) -> Value {
    let Value::Object(members) = value else {
        return value.clone();
    };
    members
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(name, value)| match ENTERPRISE_USER.attribute(name) {
            Some(attribute) => (attribute.name.clone(), known_members(attribute, value)),
            None => (name.clone(), value.clone()),
        })
        .collect()
}

fn meta(value: &Value) -> Value {
    let Value::Object(members) = value else {
        return value.clone();
    };
    members
        .iter()
        .filter_map(|(name, value)| {
            let known = META.iter().find(|known| known.eq_ignore_ascii_case(name))?;
            (*known != "version" || is_etag(value)).then(|| ((*known).to_owned(), value.clone()))
        })
        .collect()
}

fn declared_schemas(declared: Option<&Value>, core: &str) -> Value {
    let mut uris = vec![core];
    let mut known = HashSet::from([core.to_ascii_lowercase()]);
    for uri in declared
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if known.insert(uri.to_ascii_lowercase()) {
            uris.push(uri);
        }
    }
    uris.into()
}

#[cfg(test)]
mod tests {
    use scimitar_types::{BulkMethod, BulkResponse, Group, ServiceProviderConfig, User};
    use serde_json::{from_value, json};

    use super::*;

    #[test]
    fn a_conforming_resource_is_unchanged() {
        let user = json!({
            "schemas": [urn::USER, urn::ENTERPRISE_USER, "urn:example:badge"],
            "id": "1",
            "externalId": "x",
            "userName": "bjensen",
            "name": {"givenName": "Barbara"},
            "emails": [{"value": "b@example.com", "primary": true}],
            "active": true,
            "meta": {"resourceType": "User", "version": "W/\"1\""},
            urn::ENTERPRISE_USER: {"manager": {"value": "26118915"}, "badge": "A1"},
            "urn:example:badge": {"number": 1},
        });
        assert_eq!(normalize::<User>(user.clone()), user);
    }

    #[test]
    fn deviations_do_not_hide_the_resource() {
        let user = normalize::<User>(json!({
            "ID": "1",
            "username": "bjensen",
            "nickName": null,
            "vendorField": 1,
            "Name": {"GivenName": "Barbara", "vendorField": 1},
            "emails": [{"value": "b@example.com", "vendorField": 1, "type": null}],
            "meta": {"version": "3", "vendorField": 1, "resourcetype": "User"},
            urn::ENTERPRISE_USER: {"Manager": {"value": "2", "vendorField": 1}},
        }));
        let user: User = from_value(user).unwrap();
        assert_eq!(user.id.as_deref(), Some("1"));
        assert_eq!(user.user_name, "bjensen");
        assert_eq!(user.name.unwrap().given_name.as_deref(), Some("Barbara"));
        assert_eq!(user.emails.len(), 1);
        assert_eq!(user.meta.unwrap().version, None);
        let manager = user.enterprise.unwrap().manager.unwrap();
        assert_eq!(manager.value.as_deref(), Some("2"));
    }

    #[test]
    fn schemas_are_completed_and_deduplicated() {
        let group = normalize::<Group>(json!({
            "schemas": ["urn:example:a", "URN:example:a"],
            "displayName": "Staff",
        }));
        assert_eq!(group["schemas"], json!([urn::GROUP, "urn:example:a"]));
        assert!(from_value::<Group>(group).is_ok());
    }

    #[test]
    fn a_list_envelope_is_matched_in_any_case() {
        let list = normalize_list(json!({"totalresults": 1, "resources": [{}]}));
        assert_eq!(
            list,
            json!({"schemas": [urn::LIST_RESPONSE], "totalResults": 1, "Resources": [{}]})
        );
    }

    #[test]
    fn configuration_names_are_matched_in_any_case() {
        let config = normalize_config(json!({
            "Patch": {"Supported": true},
            "BULK": {"supported": true, "maxoperations": 10, "maxPayloadSize": 1000},
            "filter": {"supported": true, "MaxResults": 50},
            "changepassword": {"supported": false},
            "sort": {"supported": false},
            "ETag": {"supported": true},
            "authenticationSchemes": [
                {"Type": "oauthbearertoken", "name": "Bearer", "description": "Token"},
            ],
        }));
        let config: ServiceProviderConfig = from_value(config).unwrap();
        assert!(config.patch.supported);
        assert_eq!(config.bulk.max_operations, 10);
        assert_eq!(config.authentication_schemes.len(), 1);
    }

    #[test]
    fn a_deviating_bulk_result_does_not_hide_the_others() {
        let response = normalize_bulk(json!({
            "operations": [
                {"method": "post", "status": 201, "version": "3", "location": "/Users/1"},
                {"method": "DELETE", "status": "204"},
            ],
        }));
        let response: BulkResponse = from_value(response).unwrap();
        assert_eq!(response.operations[0].status, 201);
        assert_eq!(response.operations[0].method, BulkMethod::Post);
        assert_eq!(response.operations[0].version, None);
        assert_eq!(response.operations[0].location.as_deref(), Some("/Users/1"));
        assert_eq!(response.operations[1].status, 204);
    }
}
