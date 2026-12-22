use std::future::Future;

use scimitar_types::{ETag, Group, Resource, User};

use crate::context::{RequestContext, Tenant};
use crate::error::{ProviderError, ScimError};
use crate::patch::{Patch, PatchOutcome};
use crate::projection::Projection;
use crate::query::ListQuery;

const MAX_WRITE_ATTEMPTS: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Page<R> {
    pub resources: Vec<R>,
    pub total_results: usize,
}

impl<R> Page<R> {
    pub fn empty() -> Self {
        Self {
            resources: Vec::new(),
            total_results: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Precondition(Option<Vec<ETag>>);

impl Precondition {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn version(version: ETag) -> Self {
        Self(Some(vec![version]))
    }

    pub fn versions(&self) -> Option<&[ETag]> {
        self.0.as_deref()
    }

    pub fn check(&self, current: Option<&ETag>) -> Result<(), ProviderError> {
        let holds = self.0.as_ref().is_none_or(|accepted| {
            current.is_some_and(|current| accepted.iter().any(|tag| tag.weak_eq(current)))
        });
        if holds {
            Ok(())
        } else {
            Err(ProviderError::PreconditionFailed)
        }
    }

    pub(crate) fn parse(header: &str) -> Result<Self, ScimError> {
        if header.trim() == "*" {
            return Ok(Self::none());
        }
        let malformed = || ScimError::value(format!("`{header}` is not a list of entity tags"));
        let mut tags = Vec::new();
        let mut rest = header.trim();
        while !rest.is_empty() {
            let (_, after_open) = rest.split_once('"').ok_or_else(malformed)?;
            let (_, after_close) = after_open.split_once('"').ok_or_else(malformed)?;
            let tag = rest
                .get(..rest.len() - after_close.len())
                .ok_or_else(malformed)?;
            tags.push(tag.parse().map_err(|_| malformed())?);
            rest = after_close.trim_start();
            if !rest.is_empty() {
                rest = rest.strip_prefix(',').ok_or_else(malformed)?.trim_start();
            }
        }
        if tags.is_empty() {
            return Err(malformed());
        }
        Ok(Self(Some(tags)))
    }
}

pub trait ResourceProvider<T: Tenant, R: Resource>: Send + Sync + 'static {
    fn create(
        &self,
        context: &RequestContext<T>,
        resource: R,
    ) -> impl Future<Output = Result<R, ProviderError>> + Send;

    fn get(
        &self,
        context: &RequestContext<T>,
        id: &str,
        projection: &Projection,
    ) -> impl Future<Output = Result<R, ProviderError>> + Send;

    fn list(
        &self,
        context: &RequestContext<T>,
        query: &ListQuery,
    ) -> impl Future<Output = Result<Page<R>, ProviderError>> + Send;

    fn replace(
        &self,
        context: &RequestContext<T>,
        id: &str,
        resource: R,
        precondition: &Precondition,
    ) -> impl Future<Output = Result<R, ProviderError>> + Send;

    fn delete(
        &self,
        context: &RequestContext<T>,
        id: &str,
        precondition: &Precondition,
    ) -> impl Future<Output = Result<(), ProviderError>> + Send;

    fn patch(
        &self,
        context: &RequestContext<T>,
        id: &str,
        patch: &Patch,
        precondition: &Precondition,
        _projection: &Projection,
    ) -> impl Future<Output = Result<R, ProviderError>> + Send {
        modify(self, context, id, precondition, |current| {
            patch.apply(current)
        })
    }
}

pub trait ScimProvider<T: Tenant>: ResourceProvider<T, User> + ResourceProvider<T, Group> {}

impl<T, P> ScimProvider<T> for P
where
    T: Tenant,
    P: ResourceProvider<T, User> + ResourceProvider<T, Group>,
{
}

pub async fn modify<T, R, P>(
    provider: &P,
    context: &RequestContext<T>,
    id: &str,
    precondition: &Precondition,
    change: impl Fn(&R) -> Result<PatchOutcome<R>, ProviderError> + Send + Sync,
) -> Result<R, ProviderError>
where
    T: Tenant,
    R: Resource,
    P: ResourceProvider<T, R> + ?Sized,
{
    let mut attempt = 1;
    loop {
        let current = provider.get(context, id, &Projection::all()).await?;
        let version = current.meta().and_then(|meta| meta.version.clone());
        precondition.check(version.as_ref())?;

        let changed = match change(&current)? {
            PatchOutcome::Unchanged => return Ok(current),
            PatchOutcome::Changed(changed) => changed,
        };
        let guard = version.map_or_else(Precondition::none, Precondition::version);
        match provider.replace(context, id, changed, &guard).await {
            Err(ProviderError::PreconditionFailed) if attempt < MAX_WRITE_ATTEMPTS => attempt += 1,
            outcome => return outcome,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(opaque: &str) -> ETag {
        ETag::weak(opaque).unwrap()
    }

    #[test]
    fn if_match_accepts_lists_and_the_wildcard() {
        assert_eq!(Precondition::parse("*").unwrap(), Precondition::none());
        assert_eq!(
            Precondition::parse(r#"W/"a,b" , "c""#).unwrap().versions(),
            Some(&[tag("a,b"), ETag::strong("c").unwrap()][..])
        );
    }

    #[test]
    fn malformed_if_match_is_rejected() {
        for header in ["", "abc", "\"a", "W/\"a\" \"b\"", "\"a\",,\"b\"", "x\"a\""] {
            assert!(Precondition::parse(header).is_err(), "{header:?}");
        }
    }

    #[test]
    fn a_required_version_must_match() {
        let precondition = Precondition::version(tag("1"));
        assert!(
            precondition
                .check(Some(&ETag::strong("1").unwrap()))
                .is_ok()
        );
        assert!(precondition.check(Some(&tag("2"))).is_err());
        assert!(precondition.check(None).is_err());
        assert!(Precondition::none().check(None).is_ok());
    }
}
