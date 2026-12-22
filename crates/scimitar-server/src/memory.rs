use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;
use std::sync::{PoisonError, RwLock};

use scimitar_types::{DateTime, ETag, Group, GroupMembership, Meta, Resource, User};
use uuid::Uuid;

use crate::context::{RequestContext, Tenant};
use crate::error::ProviderError;
use crate::projection::Projection;
use crate::provider::{Page, Precondition, ResourceProvider};
use crate::query::ListQuery;

#[derive(Debug)]
pub struct InMemoryProvider<T> {
    tenants: RwLock<HashMap<T, Directory>>,
}

impl<T> Default for InMemoryProvider<T> {
    fn default() -> Self {
        Self {
            tenants: RwLock::default(),
        }
    }
}

#[derive(Debug, Default)]
struct Directory {
    users: BTreeMap<String, User>,
    groups: BTreeMap<String, Group>,
    revision: u64,
}

impl Directory {
    fn next_version(&mut self) -> Result<ETag, ProviderError> {
        self.revision += 1;
        ETag::weak(self.revision.to_string()).map_err(ProviderError::internal)
    }

    fn insert<R: Stored>(&mut self, mut resource: R) -> Result<R, ProviderError> {
        R::check(self, None, &resource)?;
        let id = Uuid::now_v7().to_string();
        let mut meta = Meta::for_type(R::NAME);
        meta.created = Some(DateTime::now());
        meta.last_modified = meta.created;
        meta.version = Some(self.next_version()?);
        resource.set_id(id.clone());
        resource.set_meta(meta);
        resource.forget_derived();
        R::table_mut(self).insert(id, resource.clone());
        R::propagate(self, None, Some(&resource))?;
        Ok(resource.with_derived(self))
    }

    fn get<R: Stored>(&self, id: &str) -> Result<R, ProviderError> {
        let found = R::table(self).get(id).ok_or(ProviderError::NotFound)?;
        Ok(found.clone().with_derived(self))
    }

    fn update<R: Stored>(
        &mut self,
        id: &str,
        mut resource: R,
        precondition: &Precondition,
    ) -> Result<R, ProviderError> {
        let mut meta = self.checked_meta::<R>(id, precondition)?;
        R::check(self, Some(id), &resource)?;
        meta.last_modified = Some(DateTime::now());
        meta.version = Some(self.next_version()?);
        resource.set_id(id.to_owned());
        resource.set_meta(meta);
        resource.forget_derived();
        let previous = R::table_mut(self).insert(id.to_owned(), resource.clone());
        R::propagate(self, previous.as_ref(), Some(&resource))?;
        Ok(resource.with_derived(self))
    }

    fn remove<R: Stored>(
        &mut self,
        id: &str,
        precondition: &Precondition,
    ) -> Result<(), ProviderError> {
        self.checked_meta::<R>(id, precondition)?;
        let removed = R::table_mut(self).remove(id);
        R::propagate(self, removed.as_ref(), None)?;
        let orphaned: Vec<Group> = self
            .groups
            .values()
            .filter(|group| has_member(group, id))
            .cloned()
            .collect();
        for mut group in orphaned {
            group
                .members
                .retain(|member| member.value.as_deref() != Some(id));
            let group_id = group.id.clone().unwrap_or_default();
            self.update(&group_id, group, &Precondition::none())?;
        }
        Ok(())
    }

    fn checked_meta<R: Stored>(
        &self,
        id: &str,
        precondition: &Precondition,
    ) -> Result<Meta, ProviderError> {
        let current = R::table(self).get(id).ok_or(ProviderError::NotFound)?;
        let meta = current.meta().cloned().unwrap_or_default();
        precondition.check(meta.version.as_ref())?;
        Ok(meta)
    }
}

fn member_ids(group: Option<&Group>) -> BTreeSet<&str> {
    group
        .into_iter()
        .flat_map(|group| &group.members)
        .filter_map(|member| member.value.as_deref())
        .collect()
}

fn has_member(group: &Group, id: &str) -> bool {
    group
        .members
        .iter()
        .any(|member| member.value.as_deref() == Some(id))
}

trait Stored: Resource {
    fn table(directory: &Directory) -> &BTreeMap<String, Self>;
    fn table_mut(directory: &mut Directory) -> &mut BTreeMap<String, Self>;
    fn check(directory: &Directory, id: Option<&str>, resource: &Self)
    -> Result<(), ProviderError>;
    fn propagate(
        directory: &mut Directory,
        before: Option<&Self>,
        after: Option<&Self>,
    ) -> Result<(), ProviderError>;
    fn forget_derived(&mut self);
    fn with_derived(self, directory: &Directory) -> Self;
}

impl Stored for User {
    fn table(directory: &Directory) -> &BTreeMap<String, Self> {
        &directory.users
    }

    fn table_mut(directory: &mut Directory) -> &mut BTreeMap<String, Self> {
        &mut directory.users
    }

    fn check(directory: &Directory, id: Option<&str>, user: &Self) -> Result<(), ProviderError> {
        let name = user.user_name.to_lowercase();
        let is_taken = directory.users.iter().any(|(other, existing)| {
            Some(other.as_str()) != id && existing.user_name.to_lowercase() == name
        });
        if is_taken {
            return Err(ProviderError::Uniqueness(format!(
                "The userName `{}` is already in use",
                user.user_name
            )));
        }
        Ok(())
    }

    fn propagate(
        _: &mut Directory,
        _: Option<&Self>,
        _: Option<&Self>,
    ) -> Result<(), ProviderError> {
        Ok(())
    }

    fn forget_derived(&mut self) {
        self.password = None;
        self.groups.clear();
    }

    fn with_derived(mut self, directory: &Directory) -> Self {
        let id = self.id.as_deref().unwrap_or_default();
        self.groups = directory
            .groups
            .values()
            .filter(|group| has_member(group, id))
            .map(|group| {
                let mut membership = GroupMembership::default();
                membership.value.clone_from(&group.id);
                membership.display = Some(group.display_name.clone());
                membership.kind = Some("direct".to_owned());
                membership
            })
            .collect();
        self
    }
}

impl Stored for Group {
    fn table(directory: &Directory) -> &BTreeMap<String, Self> {
        &directory.groups
    }

    fn table_mut(directory: &mut Directory) -> &mut BTreeMap<String, Self> {
        &mut directory.groups
    }

    fn check(_: &Directory, _: Option<&str>, _: &Self) -> Result<(), ProviderError> {
        Ok(())
    }

    fn propagate(
        directory: &mut Directory,
        before: Option<&Self>,
        after: Option<&Self>,
    ) -> Result<(), ProviderError> {
        let (old, new) = (member_ids(before), member_ids(after));
        let is_renamed =
            before.map(|group| &group.display_name) != after.map(|group| &group.display_name);
        let affected: Vec<&str> = if is_renamed {
            old.union(&new).copied().collect()
        } else {
            old.symmetric_difference(&new).copied().collect()
        };
        for id in affected {
            if directory.users.contains_key(id) {
                let version = directory.next_version()?;
                if let Some(meta) = directory
                    .users
                    .get_mut(id)
                    .and_then(|user| user.meta.as_mut())
                {
                    meta.version = Some(version);
                }
            }
        }
        Ok(())
    }

    fn forget_derived(&mut self) {}

    fn with_derived(self, _: &Directory) -> Self {
        self
    }
}

impl<T: Tenant + Eq + Hash> InMemoryProvider<T> {
    fn read<O>(
        &self,
        context: &RequestContext<T>,
        action: impl FnOnce(&Directory) -> Result<O, ProviderError>,
    ) -> Result<O, ProviderError> {
        let tenants = self.tenants.read().unwrap_or_else(PoisonError::into_inner);
        match tenants.get(context.tenant()) {
            Some(directory) => action(directory),
            None => action(&Directory::default()),
        }
    }

    fn write<O>(
        &self,
        context: &RequestContext<T>,
        action: impl FnOnce(&mut Directory) -> Result<O, ProviderError>,
    ) -> Result<O, ProviderError> {
        let mut tenants = self.tenants.write().unwrap_or_else(PoisonError::into_inner);
        action(tenants.entry(context.tenant().clone()).or_default())
    }
}

macro_rules! provide {
    ($($resource:ty),+) => {$(
        impl<T: Tenant + Eq + Hash> ResourceProvider<T, $resource> for InMemoryProvider<T> {
            async fn create(
                &self,
                context: &RequestContext<T>,
                resource: $resource,
            ) -> Result<$resource, ProviderError> {
                self.write(context, |directory| directory.insert(resource))
            }

            async fn get(
                &self,
                context: &RequestContext<T>,
                id: &str,
                _: &Projection,
            ) -> Result<$resource, ProviderError> {
                self.read(context, |directory| directory.get(id))
            }

            async fn list(
                &self,
                context: &RequestContext<T>,
                query: &ListQuery,
            ) -> Result<Page<$resource>, ProviderError> {
                self.read(context, |directory| {
                    let all = <$resource>::table(directory).values().cloned();
                    query.evaluate(all.map(|resource| resource.with_derived(directory)))
                })
            }

            async fn replace(
                &self,
                context: &RequestContext<T>,
                id: &str,
                resource: $resource,
                precondition: &Precondition,
            ) -> Result<$resource, ProviderError> {
                self.write(context, |directory| directory.update(id, resource, precondition))
            }

            async fn delete(
                &self,
                context: &RequestContext<T>,
                id: &str,
                precondition: &Precondition,
            ) -> Result<(), ProviderError> {
                self.write(context, |directory| {
                    directory.remove::<$resource>(id, precondition)
                })
            }
        }
    )+};
}

provide!(User, Group);

#[cfg(test)]
mod tests {
    use scimitar_types::Password;

    use super::*;

    #[derive(Clone, PartialEq, Eq, Hash)]
    struct Everyone;

    impl Tenant for Everyone {
        type Principal = ();
    }

    #[tokio::test]
    async fn passwords_and_forged_groups_are_never_stored() {
        let provider = InMemoryProvider::default();
        let context = RequestContext::new(Everyone, ());
        let mut user = User::new("bjensen");
        user.password = Some(Password::new("secret"));
        user.groups.push(GroupMembership::default());

        let created = provider.create(&context, user.clone()).await.unwrap();
        let id = created.id.clone().unwrap();
        provider
            .replace(&context, &id, user, &Precondition::none())
            .await
            .unwrap();
        let all = Projection::all();
        let read = ResourceProvider::<_, User>::get(&provider, &context, &id, &all)
            .await
            .unwrap();

        for user in [created, read] {
            assert!(user.password.is_none());
            assert!(user.groups.is_empty());
        }
    }
}
