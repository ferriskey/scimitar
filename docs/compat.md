# Compatibility with identity providers

What Microsoft Entra ID and Okta send that departs from RFC 7643 and RFC 7644 or uses an unusual part of them, and what scimitar does with it. Each row names the test that covers it.

The request shapes come from the vendor documentation. They have not been captured from a live tenant.

- Entra ID: [Develop a SCIM endpoint](https://learn.microsoft.com/en-us/entra/identity/app-provisioning/use-scim-to-provision-users-and-groups), updated 2026-09-16, and [Known issues with SCIM 2.0 compliance](https://learn.microsoft.com/en-us/entra/identity/app-provisioning/application-provisioning-config-problem-scim-compatibility), updated 2026-02-05.
- Okta: [SCIM 2.0 protocol reference](https://developer.okta.com/docs/api/openapi/okta-scim/guides/scim-20/), updated 2026-09-18. It describes several request bodies without printing them, so the tests reconstruct those.

## Microsoft Entra ID

Entra ID has two behaviours. The default one departs from the RFC. The `aadOptscim062020` flag in the tenant URL turns on the compliant one. Both are supported. The flag itself needs no handling, since the router ignores query parameters it does not know.

Tests are in [`compat_entra.rs`](../crates/scimitar-server/tests/compat_entra.rs).

| Request | Handling | Test |
| --- | --- | --- |
| `"op": "Add"`, `"Replace"`, `"Remove"` | `op` is matched in any case | `updates_use_capitalized_operations` |
| `"operations"`, `"Op"`, `"Path"` instead of the exact member names | Member names of the PATCH envelope are matched in any case | `envelope_keys_are_matched_in_any_case` |
| `"active": "False"` as a string | `"true"` and `"false"` in any case are accepted for boolean attributes, and stored as booleans | `deactivation_uses_a_string_or_a_boolean` |
| Remove members with `"path": "members"` and a `value` array | Only the listed members are removed. The RFC does not define `value` on `remove`, and ignoring it would empty the group | `members_are_removed_by_value_or_by_filter` |
| Same, with an empty `value` array | Nobody is removed | `removing_an_empty_list_of_members_removes_nobody` in `patch.rs` |
| No path, with dotted or URN-qualified keys in `value`, such as `"name.givenName"` | Each key is read as a path | `a_value_without_a_path_can_hold_dotted_and_qualified_keys` |
| `Add` or `Replace` on `emails[type eq "work"].value` | Applies to the matching value | `updates_use_capitalized_operations` |
| `Add` on `phoneNumbers[type eq "mobile"].value` when there is none | The value is created with the attributes that the filter states. `Replace` answers 400 `noTarget`, as the RFC requires | `adding_through_a_filter_creates_the_missing_element` |
| `"path": "manager"` without the enterprise URN | An unknown core attribute is looked up in the registered extensions | `the_manager_is_set_with_an_unqualified_path_in_three_shapes` |
| `manager` as an array of one object, or as a plain string | Read as the object, or as its `value` | same |
| `"$ref": null` in members | Null means unassigned | `groups_follow_the_documented_sequence` |
| `"department": null`, `"manager": null` at the top level of a user | A null member is dropped before names are checked | `null_attributes_are_unassigned_even_when_they_are_not_core_attributes` |
| Unknown URN in `schemas`, such as `…:enterprise:2.0User` or `http://schemas.microsoft.com/…/Group` | Ignored. `schemas` is rebuilt from the content | same, and `groups_follow_the_documented_sequence` |
| `filter=emails[type eq "work"].value eq "…"` | Not in the RFC grammar. Read as `emails[type eq "work" and value eq "…"]` | `users_are_created_then_matched` |
| `filter=userName eq "non-existent user"` during the connection test | 200 with an empty list | `test_connection_expects_an_empty_list` |
| `GET /Groups?excludedAttributes=members` | Honoured, and visible to the provider so that it can skip loading the members | `groups_follow_the_documented_sequence` |
| PATCH on a group expects 204, PATCH on a user expects 200 with the user | Default behaviour. `ServerConfig::group_patch_response` changes the first | `groups_follow_the_documented_sequence`, `the_group_patch_body_is_configurable` |

The Microsoft page also shows `externalId eq jyoung` without quotes. The value is not JSON and is refused with `invalidFilter`. The other filters on that page are quoted.

## Okta

Tests are in [`compat_okta.rs`](../crates/scimitar-server/tests/compat_okta.rs).

| Request | Handling | Test |
| --- | --- | --- |
| `filter=userName eq "…"&startIndex=1&count=100` before each creation | 200 with an empty list, never 404 | `the_existence_check_precedes_the_creation` |
| Paged `GET /Users` during import | `totalResults`, `startIndex` and `itemsPerPage` are numbers, and the order is stable | `setup_and_import_page_through_users` |
| POST with `"groups": []` and `password` | `groups` is read-only and ignored. The password goes to the provider and is never returned | `the_existence_check_precedes_the_creation` |
| GET, then PUT of the whole user, with `id` and `meta` | Read-only attributes are ignored | `profile_updates_put_back_what_was_read` |
| Deactivation: `{"op": "replace", "value": {"active": false}}` without a path | Applied to the user | `deactivation_has_no_path` |
| Group rename without a path, with the `id` of the group in `value` | A read-only attribute is ignored when it appears in the `value` of an operation without a path. It is refused with `mutability` when it is the path | `a_pushed_group_is_created_empty_then_renamed_with_its_id_in_the_value` |
| `remove` with `members[value eq "…"]` and `add` in the same PATCH | Applied in order, and atomically | `membership_changes_combine_remove_and_add` |
| `replace` of all members | The list is replaced | same |
| PUT of the whole group from integrations made with the App Integration Wizard, sometimes with another `id` | The `id` of the URL wins | `wizard_integrations_put_the_whole_group` |
| Duplicate user | 409 with `uniqueness` | `the_existence_check_precedes_the_creation` |

## Applied to every client

- Attribute names are matched in any case, and returned with the case of the schema. The same attribute sent twice in two cases is refused.
- Adding a member that is already in the group changes nothing, and keeps the `ETag`.
- When an operation sets a new `primary` value, the previous one loses the flag, as RFC 7644 section 3.5.2 requires.
- `application/json` and a missing `Content-Type` are accepted besides `application/scim+json`.
- Unknown attributes are refused with `invalidSyntax`, including those of a registered extension such as the enterprise one. `ServerConfig::unknown_attributes(UnknownAttributes::Ignore)` drops them instead.
- Extensions that are not registered are stored as they are, and PATCH can change one of their attributes.
- A `null` sub-attribute in a PATCH value clears that sub-attribute only.

## Responses read by `scimitar-client`

These are precautions, not observations of a given vendor. Tests are in [`normalize.rs`](../crates/scimitar-client/src/normalize.rs) unless a file is named.

| Response | Handling | Test |
| --- | --- | --- |
| Attribute names in another case, `resources`, `operations` and the members of `/ServiceProviderConfig` included | Renamed to the case of the schema | `deviations_do_not_hide_the_resource`, `a_list_envelope_is_matched_in_any_case`, `configuration_names_are_matched_in_any_case` |
| Attributes that are in no schema, `null` values | Dropped from users and groups. Extensions are kept | same |
| `meta.version` that is not an entity tag | Dropped. The version is then the one of the `ETag` header, if there is a valid one | same, and `the_version_comes_from_the_header_or_the_body` in [`failures.rs`](../crates/scimitar-client/tests/failures.rs) |
| `schemas` missing, incomplete or with duplicates | Completed with the schema that was asked for | `schemas_are_completed_and_deduplicated` |
| Error with a numeric `status`, an unknown `scimType`, or a body that is not JSON | The HTTP status is used, and the members that can be read are kept | `an_error_body_is_read_as_far_as_possible` in [`error.rs`](../crates/scimitar-client/src/error.rs) |
| Bulk result with a numeric `status`, a lowercase `method` or a malformed `version` | Read, without the version | `a_deviating_bulk_result_does_not_hide_the_others` |
| Creation without a body, or with one that is cut off or too large | The `id` is taken from `Location` | `a_creation_keeps_its_id_when_the_body_is_unusable` in [`failures.rs`](../crates/scimitar-client/tests/failures.rs) |
| The same page again whatever `startIndex` says | `Pages` stops with `Error::WrongPage`, provided the response has a `startIndex` or its resources have an `id` | `pages_follow_what_the_service_returned` in the same file |
