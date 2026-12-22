use std::marker::PhantomData;

use scimitar_types::{ListResponse, Resource, SearchRequest};

use crate::client::ScimClient;
use crate::error::Error;
use crate::token::TokenProvider;

#[derive(Debug)]
#[must_use]
pub struct Pages<'c, A, R> {
    client: &'c ScimClient<A>,
    request: SearchRequest,
    next: Option<usize>,
    previous: Option<(usize, Option<String>)>,
    resource: PhantomData<fn() -> R>,
}

impl<'c, A: TokenProvider, R: Resource> Pages<'c, A, R> {
    pub(crate) fn new(client: &'c ScimClient<A>, request: SearchRequest) -> Self {
        let start = request.start_index.unwrap_or(1).max(1);
        Self {
            client,
            request,
            next: Some(usize::try_from(start).unwrap_or(usize::MAX)),
            previous: None,
            resource: PhantomData,
        }
    }

    pub async fn next_page(&mut self) -> Result<Option<ListResponse<R>>, Error> {
        let Some(requested) = self.next else {
            return Ok(None);
        };
        self.request.start_index = i64::try_from(requested).ok();
        let page = self.client.list::<R>(&self.request).await?;
        let Some(first) = page.resources.first() else {
            self.next = None;
            return Ok(None);
        };
        let first = first.id().map(str::to_owned);
        let repeated = self
            .previous
            .as_ref()
            .filter(|(_, id)| id.is_some() && *id == first)
            .map(|(start, _)| *start);
        let received = repeated.or(page.start_index).unwrap_or(requested).max(1);
        if received != requested {
            return Err(Error::WrongPage {
                requested,
                received,
            });
        }
        self.previous = Some((requested, first));
        let next = requested.saturating_add(page.resources.len());
        self.next = (next <= page.total_results).then_some(next);
        Ok(Some(page))
    }
}
