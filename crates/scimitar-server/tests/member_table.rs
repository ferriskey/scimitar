#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::sync::{Arc, Mutex};

use axum::http::Method;
use common::{Acme, Api, BASE, acme};
use scimitar_filter::{AttributeTest, CompValue, CompareOp, Expr};
use scimitar_server::{
    ListQuery, Page, Patch, PatchAction, PatchTarget, Precondition, Projection, ProviderError,
    RequestContext, ResourceProvider, ServerConfig, modify, router,
};
use scimitar_types::{ETag, Group, Member, Meta, PatchOp, Resource, User};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Statement {
    InsertMember(String),
    DeleteMember(String),
    SelectMembers,
    RewriteGroup,
}

enum MemberChange {
    Insert(String),
    Delete(String),
}

struct Row {
    header: Group,
    revision: u64,
    members: BTreeSet<String>,
}

impl Row {
    fn version(&self) -> ETag {
        ETag::weak(self.revision.to_string()).unwrap()
    }

    fn render(&self, with_members: bool) -> Group {
        let mut group = self.header.clone();
        let mut meta = Meta::for_type(Group::NAME);
        meta.version = Some(self.version());
        group.set_meta(meta);
        if with_members {
            group.members = self.members.iter().map(Member::new).collect();
        }
        group
    }
}

#[derive(Default)]
struct Database {
    groups: BTreeMap<String, Row>,
    statements: Vec<Statement>,
}

impl Database {
    fn row(&mut self, id: &str, precondition: &Precondition) -> Result<&mut Row, ProviderError> {
        let row = self.groups.get_mut(id).ok_or(ProviderError::NotFound)?;
        precondition.check(Some(&row.version()))?;
        Ok(row)
    }

    fn select(&mut self, id: &str, with_members: bool) -> Result<Group, ProviderError> {
        let group = self.row(id, &Precondition::none())?.render(with_members);
        if with_members {
            self.statements.push(Statement::SelectMembers);
        }
        Ok(group)
    }
}

#[derive(Clone, Default)]
struct MemberTable {
    database: Arc<Mutex<Database>>,
}

impl MemberTable {
    fn api(&self) -> Api {
        Api::unauthenticated(router(self.clone(), ServerConfig::new(BASE))).tenant("acme")
    }

    fn take_statements(&self) -> Vec<Statement> {
        mem::take(&mut self.database.lock().unwrap().statements)
    }
}

fn split(mut group: Group) -> (Group, BTreeSet<String>) {
    let members = mem::take(&mut group.members)
        .into_iter()
        .filter_map(|member| member.value)
        .collect();
    (group, members)
}

fn listed_ids(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|member| match member.as_object()? {
            only_value if only_value.len() == 1 => {
                only_value.get("value")?.as_str().map(str::to_owned)
            }
            _ => None,
        })
        .collect()
}

fn member_changes(action: &PatchAction) -> Option<Vec<MemberChange>> {
    match (&action.target, action.op, &action.value) {
        (PatchTarget::Attribute(path), op, Some(value))
            if op != PatchOp::Replace && path.to_string() == "members" =>
        {
            let change = match op {
                PatchOp::Remove => MemberChange::Delete,
                _ => MemberChange::Insert,
            };
            Some(listed_ids(value)?.into_iter().map(change).collect())
        }
        (
            PatchTarget::Elements {
                path,
                filter:
                    Some(Expr::Term(AttributeTest::Compare {
                        path: tested,
                        op: CompareOp::Equal,
                        value: CompValue::String(id),
                    })),
            },
            PatchOp::Remove,
            None,
        ) if path.to_string() == "members" && tested.to_string() == "value" => {
            Some(vec![MemberChange::Delete(id.clone())])
        }
        _ => None,
    }
}

impl ResourceProvider<Acme, Group> for MemberTable {
    async fn create(
        &self,
        _: &RequestContext<Acme>,
        mut group: Group,
    ) -> Result<Group, ProviderError> {
        let mut database = self.database.lock().unwrap();
        let id = format!("group-{}", database.groups.len());
        group.set_id(id.clone());
        let (header, members) = split(group);
        let row = Row {
            header,
            revision: 1,
            members,
        };
        let created = row.render(true);
        database.groups.insert(id, row);
        Ok(created)
    }

    async fn get(
        &self,
        _: &RequestContext<Acme>,
        id: &str,
        projection: &Projection,
    ) -> Result<Group, ProviderError> {
        self.database
            .lock()
            .unwrap()
            .select(id, projection.includes("members"))
    }

    async fn list(
        &self,
        _: &RequestContext<Acme>,
        _: &ListQuery,
    ) -> Result<Page<Group>, ProviderError> {
        Ok(Page::empty())
    }

    async fn replace(
        &self,
        _: &RequestContext<Acme>,
        id: &str,
        group: Group,
        precondition: &Precondition,
    ) -> Result<Group, ProviderError> {
        let mut database = self.database.lock().unwrap();
        let row = database.row(id, precondition)?;
        (row.header, row.members) = split(group);
        row.revision += 1;
        let replaced = row.render(true);
        database.statements.push(Statement::RewriteGroup);
        Ok(replaced)
    }

    async fn delete(
        &self,
        _: &RequestContext<Acme>,
        id: &str,
        precondition: &Precondition,
    ) -> Result<(), ProviderError> {
        let mut database = self.database.lock().unwrap();
        database.row(id, precondition)?;
        database.groups.remove(id);
        Ok(())
    }

    async fn patch(
        &self,
        context: &RequestContext<Acme>,
        id: &str,
        patch: &Patch,
        precondition: &Precondition,
        projection: &Projection,
    ) -> Result<Group, ProviderError> {
        let changes: Option<Vec<_>> = patch.actions().iter().map(member_changes).collect();
        let Some(changes) = changes else {
            return modify(self, context, id, precondition, |group: &Group| {
                patch.apply(group)
            })
            .await;
        };
        let mut database = self.database.lock().unwrap();
        let row = database.row(id, precondition)?;
        let mut statements = Vec::new();
        let mut has_changed = false;
        for change in changes.into_iter().flatten() {
            let (affected, statement) = match change {
                MemberChange::Insert(member) => (
                    row.members.insert(member.clone()),
                    Statement::InsertMember(member),
                ),
                MemberChange::Delete(member) => {
                    (row.members.remove(&member), Statement::DeleteMember(member))
                }
            };
            has_changed |= affected;
            statements.push(statement);
        }
        row.revision += u64::from(has_changed);
        database.statements.extend(statements);
        database.select(id, projection.includes("members"))
    }
}

impl ResourceProvider<Acme, User> for MemberTable {
    async fn create(&self, _: &RequestContext<Acme>, _: User) -> Result<User, ProviderError> {
        Err(ProviderError::NotImplemented("no users".to_owned()))
    }

    async fn get(
        &self,
        _: &RequestContext<Acme>,
        _: &str,
        _: &Projection,
    ) -> Result<User, ProviderError> {
        Err(ProviderError::NotFound)
    }

    async fn list(
        &self,
        _: &RequestContext<Acme>,
        _: &ListQuery,
    ) -> Result<Page<User>, ProviderError> {
        Ok(Page::empty())
    }

    async fn replace(
        &self,
        _: &RequestContext<Acme>,
        _: &str,
        _: User,
        _: &Precondition,
    ) -> Result<User, ProviderError> {
        Err(ProviderError::NotFound)
    }

    async fn delete(
        &self,
        _: &RequestContext<Acme>,
        _: &str,
        _: &Precondition,
    ) -> Result<(), ProviderError> {
        Err(ProviderError::NotFound)
    }
}

async fn members(api: &Api, uri: &str) -> BTreeSet<String> {
    let group = api.get(uri).await.expect(200).body;
    group["members"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|member| member["value"].as_str().unwrap().to_owned())
        .collect()
}

fn insert(id: &str) -> Statement {
    Statement::InsertMember(id.to_owned())
}

fn delete(id: &str) -> Statement {
    Statement::DeleteMember(id.to_owned())
}

#[tokio::test]
async fn member_changes_become_row_changes_with_the_default_result() {
    let cases = [
        (
            json!([{"op": "add", "path": "members", "value": [{"value": "c"}, {"value": "a"}]}]),
            vec![insert("c"), insert("a")],
        ),
        (
            json!([{"op": "Add", "path": "members", "value": {"value": "c"}}]),
            vec![insert("c")],
        ),
        (
            json!([{"op": "add", "value": {"members": [{"value": "c"}]}}]),
            vec![insert("c")],
        ),
        (
            json!([{"op": "remove", "path": "members[value eq \"a\"]"}]),
            vec![delete("a")],
        ),
        (
            json!([{"op": "Remove", "path": "members", "value": [{"value": "a"}, {"value": "z"}]}]),
            vec![delete("a"), delete("z")],
        ),
        (
            json!([
                {"op": "remove", "path": "members[value eq \"a\"]"},
                {"op": "add", "path": "members", "value": [{"value": "a"}, {"value": "d"}]},
                {"op": "remove", "path": "members[value eq \"d\"]"},
            ]),
            vec![delete("a"), insert("a"), insert("d"), delete("d")],
        ),
    ];
    for (operations, expected) in cases {
        let reference = acme();
        let reference_uri = format!("/Groups/{}", reference.group("Staff", &["a", "b"]).await);
        reference
            .patch(&reference_uri, operations.clone())
            .await
            .expect(204);

        let table = MemberTable::default();
        let api = table.api();
        let uri = format!("/Groups/{}", api.group("Staff", &["a", "b"]).await);
        api.patch(&uri, operations.clone()).await.expect(204);

        assert_eq!(table.take_statements(), expected, "{operations}");
        assert_eq!(
            members(&api, &uri).await,
            members(&reference, &reference_uri).await,
            "{operations}"
        );
    }
}

#[tokio::test]
async fn other_changes_fall_back_to_the_default_patch() {
    let table = MemberTable::default();
    let api = table.api();
    let uri = format!("/Groups/{}", api.group("Staff", &["a"]).await);

    api.patch(
        &uri,
        json!([
            {"op": "replace", "path": "displayName", "value": "Crew"},
            {"op": "add", "path": "members", "value": [{"value": "b"}]},
        ]),
    )
    .await
    .expect(204);

    assert_eq!(
        table.take_statements(),
        [Statement::SelectMembers, Statement::RewriteGroup]
    );
    let group = api.get(&uri).await.expect(200).body;
    assert_eq!(group["displayName"], "Crew");
    assert_eq!(
        members(&api, &uri).await,
        ["a", "b"].map(str::to_owned).into()
    );
}

#[tokio::test]
async fn an_overridden_patch_keeps_versions_and_preconditions() {
    let table = MemberTable::default();
    let api = table.api();
    let uri = format!("/Groups/{}", api.group("Staff", &["a"]).await);
    let created = api.get(&uri).await.header("etag").to_owned();

    let add = |id: &str| json!([{"op": "add", "path": "members", "value": [{"value": id}]}]);
    let unchanged = api.patch(&uri, add("a")).await.expect(204);
    assert_eq!(unchanged.header("etag"), created);
    let changed = api.patch(&uri, add("b")).await.expect(204);
    assert_ne!(changed.header("etag"), created);
    table.take_statements();

    let body = json!({"schemas": [scimitar_types::urn::PATCH_OP], "Operations": add("c")});
    api.call(Method::PATCH, &uri, &[("if-match", &created)], Some(body))
        .await
        .expect_error(412, None);
    assert_eq!(table.take_statements(), []);
}

#[tokio::test]
async fn members_are_only_loaded_for_a_response_that_shows_them() {
    let table = MemberTable::default();
    let api = table.api();
    let uri = format!("/Groups/{}", api.group("Staff", &["a"]).await);
    let add = |id: &str| json!([{"op": "add", "path": "members", "value": [{"value": id}]}]);

    let named = api
        .patch(&format!("{uri}?attributes=displayName"), add("b"))
        .await
        .expect(200);
    assert_eq!(named.body["displayName"], "Staff");
    assert!(named.body.get("members").is_none());
    assert_eq!(table.take_statements(), [insert("b")]);

    let bulk = json!({
        "schemas": [scimitar_types::urn::BULK_REQUEST],
        "Operations": [{
            "method": "PATCH",
            "path": uri,
            "data": {"schemas": [scimitar_types::urn::PATCH_OP], "Operations": add("c")},
        }],
    });
    let bulk = api.post("/Bulk", bulk).await.expect(200);
    assert!(bulk.body["Operations"][0]["version"].is_string());
    assert_eq!(table.take_statements(), [insert("c")]);

    let shown = api
        .patch(&format!("{uri}?attributes=members"), add("d"))
        .await
        .expect(200);
    assert_eq!(shown.body["members"].as_array().unwrap().len(), 4);
    assert_eq!(
        table.take_statements(),
        [insert("d"), Statement::SelectMembers]
    );
}
