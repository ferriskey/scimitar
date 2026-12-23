use std::marker::PhantomData;

use percent_encoding::percent_decode_str;
use reqwest::header::{ETAG, HeaderMap, HeaderName, LOCATION};
use scimitar_types::{ETag, Resource};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::Error;
use crate::normalize::normalize;

#[derive(Clone, Debug, Default)]
pub(crate) struct Received {
    pub(crate) headers: HeaderMap,
    pub(crate) body: Vec<u8>,
}

impl Received {
    fn header(&self, name: HeaderName) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub(crate) fn message<M: DeserializeOwned>(&self) -> Result<M, Error> {
        serde_json::from_slice(&self.body).map_err(Error::decode)
    }

    pub(crate) fn resource<R: Resource>(&self) -> Result<R, Error> {
        let resource = typed(self.message()?)?;
        Ok(with_version(resource, self.version()))
    }

    fn version(&self) -> Option<ETag> {
        self.header(ETAG)?.parse().ok()
    }
}

pub(crate) fn typed<R: Resource>(resource: Value) -> Result<R, Error> {
    serde_json::from_value(normalize::<R>(resource)).map_err(Error::decode)
}

fn with_version<R: Resource>(mut resource: R, version: Option<ETag>) -> R {
    let mut meta = resource.meta().cloned().unwrap_or_default();
    if version.is_some() && meta.version.is_none() {
        meta.version = version;
        resource.set_meta(meta);
    }
    resource
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Saved<R> {
    pub id: String,
    pub version: Option<ETag>,
    pub location: Option<String>,
    body: Option<Value>,
    resource: PhantomData<fn() -> R>,
}

impl<R: Resource> Saved<R> {
    pub(crate) fn new(received: &Received, known_id: Option<&str>) -> Result<Self, Error> {
        let body: Option<Value> = serde_json::from_slice(&received.body)
            .ok()
            .map(normalize::<R>);
        let location = received.header(LOCATION).map(str::to_owned).or_else(|| {
            let location = body.as_ref()?.pointer("/meta/location")?;
            location.as_str().map(str::to_owned)
        });
        let id_in_body = body
            .as_ref()
            .and_then(|body| body.get("id"))
            .and_then(Value::as_str);
        let id = known_id
            .or(id_in_body)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .or_else(|| id_in::<R>(location.as_deref()?))
            .ok_or(Error::MissingId)?;
        let version = received.version().or_else(|| {
            let version = body.as_ref()?.pointer("/meta/version")?;
            version.as_str()?.parse().ok()
        });
        Ok(Self {
            id,
            version,
            location,
            body,
            resource: PhantomData,
        })
    }

    pub fn resource(&self) -> Result<Option<R>, Error> {
        let resource = self.body.clone().map(typed).transpose()?;
        Ok(resource.map(|resource| with_version(resource, self.version.clone())))
    }
}

fn id_in<R: Resource>(location: &str) -> Option<String> {
    let path = location.split(['?', '#']).next()?;
    let (collection, segment) = path.trim_end_matches('/').rsplit_once('/')?;
    if !collection.ends_with(R::ENDPOINT) {
        return None;
    }
    let id = percent_decode_str(segment).decode_utf8().ok()?;
    (!id.is_empty()).then(|| id.into_owned())
}
