use std::collections::HashMap;
use std::sync::Arc;

use axum::http::StatusCode;
use percent_encoding::percent_decode_str;
use scimitar_types::{
    BulkMethod, BulkOperation, BulkOperationResult, BulkRequest, BulkResponse, Group, Resource,
    ScimType, User,
};
use serde_json::Value;

use crate::budget::Budget;
use crate::canonical::{rename_keys, rename_operation_keys};
use crate::context::{RequestContext, Tenant};
use crate::error::ScimError;
use crate::provider::{Precondition, ResourceProvider, ScimProvider};
use crate::respond::Outcome;
use crate::service::{Selection, Service, location, typed};

const REFERENCE_PREFIX: &str = "bulkId:";

#[derive(Clone, Debug)]
enum Reference {
    Pending,
    Created(String),
    Failed,
}

type References = HashMap<String, Reference>;

struct Job {
    position: usize,
    operation: BulkOperation,
    references: Vec<String>,
}

enum Readiness {
    Ready,
    Waiting,
    Broken(ScimError),
}

enum Endpoint<'a> {
    Users(Option<&'a str>),
    Groups(Option<&'a str>),
}

impl<'a> Endpoint<'a> {
    fn parse(path: &'a str) -> Result<Self, ScimError> {
        let unknown = || {
            ScimError::bad_request(
                ScimType::InvalidPath,
                format!("`{path}` is not a resource path"),
            )
        };
        let relative = path.strip_prefix('/').unwrap_or(path);
        let (endpoint, id) = match relative.split_once('/') {
            Some((_, id)) if id.is_empty() || id.contains('/') => return Err(unknown()),
            Some((endpoint, id)) => (endpoint, Some(id)),
            None => (relative, None),
        };
        [
            (User::ENDPOINT, Self::Users(id)),
            (Group::ENDPOINT, Self::Groups(id)),
        ]
        .into_iter()
        .find(|(known, _)| known.trim_start_matches('/') == endpoint)
        .map(|(_, parsed)| parsed)
        .ok_or_else(unknown)
    }
}

impl<T: Tenant, P: ScimProvider<T>> Service<T, P> {
    pub(crate) async fn bulk(
        &self,
        context: &RequestContext<T>,
        body: Value,
    ) -> Result<Outcome, ScimError> {
        let envelope = rename_operation_keys(
            rename_keys(body, &["schemas", "failOnErrors", "Operations"]),
            &["method", "path", "bulkId", "version", "data"],
        );
        let request: BulkRequest = typed(envelope)?;
        let max = self.config.max_bulk_operations;
        if request.operations.len() > max {
            return Err(ScimError::too_large(format!(
                "The number of bulk operations exceeds the maxOperations ({max})."
            )));
        }

        let mut references = declared_references(&request.operations)?;
        let max_errors = request.fail_on_errors.map(|errors| errors.max(1));
        let budget = self.config.budget();
        let mut errors = 0;
        let mut results = Vec::with_capacity(request.operations.len());
        let mut queue: Vec<Job> = request
            .operations
            .into_iter()
            .enumerate()
            .map(|(position, operation)| Job::new(position, operation))
            .collect();

        'passes: while !queue.is_empty() {
            let waiting_before = queue.len();
            let mut waiting = Vec::new();
            for mut job in queue {
                let outcome = match job.readiness(&references) {
                    Readiness::Waiting => {
                        waiting.push(job);
                        continue;
                    }
                    Readiness::Broken(error) => Err(error),
                    Readiness::Ready => {
                        job.resolve(&references);
                        self.execute(context, &job.operation, &budget).await
                    }
                };
                errors += u32::from(outcome.is_err());
                job.settle(&outcome, &mut references);
                results.push((job.position, self.result(context, &job.operation, outcome)?));
                if max_errors.is_some_and(|max| errors >= max) {
                    break 'passes;
                }
            }
            if waiting.len() == waiting_before {
                for job in waiting {
                    let circular = Err(ScimError::new(
                        StatusCode::CONFLICT,
                        "The operation is part of a circular bulkId reference",
                    ));
                    errors += 1;
                    results.push((
                        job.position,
                        self.result(context, &job.operation, circular)?,
                    ));
                    if max_errors.is_some_and(|max| errors >= max) {
                        break;
                    }
                }
                break;
            }
            queue = waiting;
        }

        results.sort_by_key(|(position, _)| *position);
        Outcome::ok(&BulkResponse {
            schemas: Default::default(),
            operations: results.into_iter().map(|(_, result)| result).collect(),
        })
    }

    async fn execute(
        &self,
        context: &RequestContext<T>,
        operation: &BulkOperation,
        budget: &Arc<Budget>,
    ) -> Result<Outcome, ScimError> {
        budget
            .spend(1)
            .map_err(|error| ScimError::from_provider(error, None))?;
        match Endpoint::parse(&operation.path)? {
            Endpoint::Users(id) => {
                self.execute_on::<User>(context, operation, id, budget)
                    .await
            }
            Endpoint::Groups(id) => {
                self.execute_on::<Group>(context, operation, id, budget)
                    .await
            }
        }
    }

    async fn execute_on<R>(
        &self,
        context: &RequestContext<T>,
        operation: &BulkOperation,
        id: Option<&str>,
        budget: &Arc<Budget>,
    ) -> Result<Outcome, ScimError>
    where
        R: Resource,
        P: ResourceProvider<T, R>,
    {
        let selection = Selection {
            omits_body: true,
            ..Selection::default()
        };
        let precondition = operation
            .version
            .clone()
            .map_or_else(Precondition::none, Precondition::version);
        let data = || {
            operation
                .data
                .clone()
                .ok_or_else(|| ScimError::syntax("`data` is required"))
        };
        let id = id
            .map(|id| percent_decode_str(id).decode_utf8())
            .transpose()
            .map_err(|_| ScimError::path("The resource identifier is not valid UTF-8"))?;
        match (operation.method, id.as_deref()) {
            (BulkMethod::Post, None) if operation.bulk_id.is_none() => {
                Err(ScimError::syntax("`bulkId` is required by POST"))
            }
            (BulkMethod::Post, None) => self.create::<R>(context, data()?, &selection).await,
            (BulkMethod::Put, Some(id)) => {
                self.replace::<R>(context, id, data()?, &selection, &precondition)
                    .await
            }
            (BulkMethod::Patch, Some(id)) => {
                self.patch::<R>(
                    context,
                    id,
                    with_patch_schema(data()?),
                    &selection,
                    &precondition,
                    budget,
                )
                .await
            }
            (BulkMethod::Delete, Some(id)) => self.delete::<R>(context, id, &precondition).await,
            (BulkMethod::Post, Some(_)) => {
                Err(ScimError::path("POST requires a resource type endpoint"))
            }
            (_, None) => Err(ScimError::path("The path must name a resource")),
        }
    }

    fn result(
        &self,
        context: &RequestContext<T>,
        operation: &BulkOperation,
        outcome: Result<Outcome, ScimError>,
    ) -> Result<BulkOperationResult, ScimError> {
        let status = match &outcome {
            Ok(outcome) => outcome.status,
            Err(error) => error.status(),
        };
        let mut result = BulkOperationResult::new(operation.method, status.as_u16());
        result.bulk_id.clone_from(&operation.bulk_id);
        match outcome {
            Ok(outcome) => {
                result.version = outcome.version;
                result.location = outcome
                    .location
                    .or_else(|| self.requested_location(context, operation));
            }
            Err(error) => {
                result.location = self.requested_location(context, operation);
                let body = serde_json::to_value(error.to_body());
                result.response = Some(body.map_err(|e| ScimError::internal(&e))?);
            }
        }
        Ok(result)
    }

    fn requested_location(
        &self,
        context: &RequestContext<T>,
        operation: &BulkOperation,
    ) -> Option<String> {
        let (endpoint, id) = match Endpoint::parse(&operation.path).ok()? {
            Endpoint::Users(id) => (User::ENDPOINT, id?),
            Endpoint::Groups(id) => (Group::ENDPOINT, id?),
        };
        let id = percent_decode_str(id).decode_utf8().ok()?;
        Some(location(self.base_url(context), endpoint, &id))
    }
}

fn with_patch_schema(mut data: Value) -> Value {
    if let Value::Object(members) = &mut data {
        members
            .entry("schemas")
            .or_insert_with(|| Value::from([scimitar_types::urn::PATCH_OP].as_slice()));
    }
    data
}

fn declared_references(operations: &[BulkOperation]) -> Result<References, ScimError> {
    let mut references = References::new();
    let declared = operations
        .iter()
        .filter(|operation| operation.method == BulkMethod::Post)
        .filter_map(|operation| operation.bulk_id.as_ref());
    for id in declared {
        if references.insert(id.clone(), Reference::Pending).is_some() {
            return Err(ScimError::syntax(format!(
                "The bulkId `{id}` is not unique"
            )));
        }
    }
    Ok(references)
}

impl Job {
    fn new(position: usize, operation: BulkOperation) -> Self {
        let mut found = Vec::new();
        if let Some(data) = &operation.data {
            collect_references(data, &mut found);
        }
        if let Some((_, id)) = operation.path.split_once(REFERENCE_PREFIX) {
            found.push(id.to_owned());
        }
        found.sort_unstable();
        found.dedup();
        Self {
            position,
            operation,
            references: found,
        }
    }

    fn readiness(&self, references: &References) -> Readiness {
        let mut readiness = Readiness::Ready;
        for id in &self.references {
            match references.get(id) {
                Some(Reference::Created(_)) => {}
                Some(Reference::Pending) => readiness = Readiness::Waiting,
                Some(Reference::Failed) => {
                    return Readiness::Broken(ScimError::new(
                        StatusCode::CONFLICT,
                        format!("The operation that creates `{REFERENCE_PREFIX}{id}` failed"),
                    ));
                }
                None => {
                    return Readiness::Broken(ScimError::value(format!(
                        "`{REFERENCE_PREFIX}{id}` is not declared by a POST operation"
                    )));
                }
            }
        }
        readiness
    }

    fn resolve(&mut self, references: &References) {
        if let Some(data) = &mut self.operation.data {
            replace_references(data, references);
        }
        if let Some((prefix, id)) = self.operation.path.split_once(REFERENCE_PREFIX)
            && let Some(Reference::Created(created)) = references.get(id)
        {
            self.operation.path = format!("{prefix}{created}");
        }
    }

    fn settle(&self, outcome: &Result<Outcome, ScimError>, references: &mut References) {
        if self.operation.method != BulkMethod::Post {
            return;
        }
        let Some(bulk_id) = &self.operation.bulk_id else {
            return;
        };
        let created = outcome
            .as_ref()
            .ok()
            .and_then(|outcome| outcome.id.clone())
            .map_or(Reference::Failed, Reference::Created);
        references.insert(bulk_id.clone(), created);
    }
}

fn reference(text: &str) -> Option<String> {
    text.strip_prefix(REFERENCE_PREFIX).map(str::to_owned)
}

fn filtered_path<'v>(name: &str, member: &'v Value) -> Option<&'v str> {
    member
        .as_str()
        .filter(|path| name.eq_ignore_ascii_case("path") && path.contains('['))
}

fn json_string_content(text: &str) -> String {
    let quoted = Value::from(text).to_string();
    let content = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    content.unwrap_or(text).to_owned()
}

fn collect_references(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.extend(reference(text)),
        Value::Array(items) => items
            .iter()
            .for_each(|item| collect_references(item, found)),
        Value::Object(members) => members.iter().for_each(|(name, member)| {
            collect_references(member, found);
            if let Some(path) = filtered_path(name, member) {
                found.extend(path.split('"').filter_map(reference));
            }
        }),
        _ => {}
    }
}

fn replace_references(value: &mut Value, references: &References) {
    match value {
        Value::String(text) => {
            if let Some(id) = text.strip_prefix(REFERENCE_PREFIX)
                && let Some(Reference::Created(created)) = references.get(id)
            {
                text.clone_from(created);
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| replace_references(item, references)),
        Value::Object(members) => members.iter_mut().for_each(|(name, member)| {
            replace_references(member, references);
            if let Some(path) = filtered_path(name, member) {
                let resolved: Vec<_> = path
                    .split('"')
                    .map(|part| {
                        let id = part.strip_prefix(REFERENCE_PREFIX);
                        match id.and_then(|id| references.get(id)) {
                            Some(Reference::Created(created)) => json_string_content(created),
                            _ => part.to_owned(),
                        }
                    })
                    .collect();
                *member = Value::String(resolved.join("\""));
            }
        }),
        _ => {}
    }
}
