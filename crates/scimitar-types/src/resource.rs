use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::group::Group;
use crate::meta::Meta;
use crate::urn;
use crate::user::User;

pub trait Resource: Clone + Serialize + DeserializeOwned + Send + Sync + 'static {
    const NAME: &'static str;
    const ENDPOINT: &'static str;
    const SCHEMA: &'static str;

    fn id(&self) -> Option<&str>;
    fn set_id(&mut self, id: String);
    fn meta(&self) -> Option<&Meta>;
    fn set_meta(&mut self, meta: Meta);
}

impl Resource for User {
    const NAME: &'static str = "User";
    const ENDPOINT: &'static str = "/Users";
    const SCHEMA: &'static str = urn::USER;

    fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    fn set_id(&mut self, id: String) {
        self.id = Some(id);
    }

    fn meta(&self) -> Option<&Meta> {
        self.meta.as_ref()
    }

    fn set_meta(&mut self, meta: Meta) {
        self.meta = Some(meta);
    }
}

impl Resource for Group {
    const NAME: &'static str = "Group";
    const ENDPOINT: &'static str = "/Groups";
    const SCHEMA: &'static str = urn::GROUP;

    fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    fn set_id(&mut self, id: String) {
        self.id = Some(id);
    }

    fn meta(&self) -> Option<&Meta> {
        self.meta.as_ref()
    }

    fn set_meta(&mut self, meta: Meta) {
        self.meta = Some(meta);
    }
}
