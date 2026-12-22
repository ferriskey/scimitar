use std::sync::Arc;

pub trait Tenant: Clone + Send + Sync + 'static {
    type Principal: Clone + Send + Sync + 'static;
}

#[derive(Clone, Debug)]
pub struct RequestContext<T: Tenant> {
    tenant: T,
    principal: T::Principal,
    base_url: Option<Arc<str>>,
}

impl<T: Tenant> RequestContext<T> {
    pub fn new(tenant: T, principal: T::Principal) -> Self {
        Self {
            tenant,
            principal,
            base_url: None,
        }
    }

    #[must_use]
    pub fn with_base_url(mut self, base_url: &str) -> Self {
        self.base_url = Some(base_url.trim_end_matches('/').into());
        self
    }

    pub fn tenant(&self) -> &T {
        &self.tenant
    }

    pub fn principal(&self) -> &T::Principal {
        &self.principal
    }

    pub fn base_url(&self) -> Option<&str> {
        self.base_url.as_deref()
    }
}
