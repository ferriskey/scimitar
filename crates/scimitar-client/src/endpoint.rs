use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::Url;
use scimitar_types::{Resource, SearchRequest, SortOrder};

use crate::error::Error;

#[derive(Clone, Debug)]
pub(crate) struct Endpoint(Url);

impl Endpoint {
    pub(crate) fn new(mut base: Url) -> Option<Self> {
        base.path_segments_mut().ok()?.pop_if_empty();
        Some(Self(base))
    }

    pub(crate) fn join(&self, path: &str) -> Url {
        let mut url = self.0.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.extend(path.split('/').filter(|segment| !segment.is_empty()));
        }
        url
    }

    pub(crate) fn resource<R: Resource>(&self, id: &str) -> Result<Url, Error> {
        if matches!(id, "" | "." | "..") || id.contains(char::is_control) {
            return Err(Error::InvalidId(id.to_owned()));
        }
        let mut url = self.join(R::ENDPOINT);
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.push(id);
        }
        Ok(url)
    }

    pub(crate) fn list<R: Resource>(&self, request: &SearchRequest) -> Url {
        let sort_order = request.sort_order.map(|order| match order {
            SortOrder::Ascending => "ascending".to_owned(),
            SortOrder::Descending => "descending".to_owned(),
        });
        let joined = |names: &[String]| (!names.is_empty()).then(|| names.join(","));
        let mut url = self.join(R::ENDPOINT);
        set_query(
            &mut url,
            [
                ("filter", request.filter.clone()),
                ("attributes", joined(&request.attributes)),
                ("excludedAttributes", joined(&request.excluded_attributes)),
                ("sortBy", request.sort_by.clone()),
                ("sortOrder", sort_order),
                (
                    "startIndex",
                    request.start_index.map(|index| index.to_string()),
                ),
                ("count", request.count.map(|count| count.to_string())),
            ],
        );
        url
    }
}

pub(crate) fn set_query<const N: usize>(url: &mut Url, parameters: [(&str, Option<String>); N]) {
    let query: Vec<String> = parameters
        .into_iter()
        .filter_map(|(name, value)| {
            let value = value?;
            Some(format!(
                "{name}={}",
                utf8_percent_encode(&value, NON_ALPHANUMERIC)
            ))
        })
        .collect();
    url.set_query((!query.is_empty()).then(|| query.join("&")).as_deref());
}

#[cfg(test)]
mod tests {
    use scimitar_types::{Group, User};

    use super::*;

    fn endpoint(base: &str) -> Endpoint {
        Endpoint::new(base.parse().unwrap()).unwrap()
    }

    #[test]
    fn the_path_of_the_base_url_is_kept() {
        for base in [
            "https://example.com/scim/v2",
            "https://example.com/scim/v2/",
        ] {
            assert_eq!(
                endpoint(base).join("/Users/.search").as_str(),
                "https://example.com/scim/v2/Users/.search"
            );
        }
        assert_eq!(
            endpoint("https://example.com").join("/Bulk").as_str(),
            "https://example.com/Bulk"
        );
    }

    #[test]
    fn an_id_stays_one_path_segment() {
        let base = endpoint("https://example.com/v2");
        for (id, expected) in [
            ("2819c223", "2819c223"),
            ("a/../b?c#d", "a%2F..%2Fb%3Fc%23d"),
            ("%2e%2e", "%252e%252e"),
            ("é @", "%C3%A9%20@"),
        ] {
            let url = base.resource::<Group>(id).unwrap();
            assert_eq!(
                url.as_str(),
                format!("https://example.com/v2/Groups/{expected}")
            );
        }
    }

    #[test]
    fn an_id_cannot_designate_the_collection() {
        let base = endpoint("https://example.com/v2");
        for id in ["", ".", "..", "\t", ".\n", "..\r", ".\t.", "a\tb"] {
            assert!(
                matches!(base.resource::<User>(id), Err(Error::InvalidId(_))),
                "{id:?}"
            );
        }
    }

    #[test]
    fn a_search_becomes_a_query_string() {
        let mut request = SearchRequest::default();
        request.filter = Some(r#"userName eq "a&b+c""#.to_owned());
        request.excluded_attributes = vec!["members".to_owned(), "meta".to_owned()];
        request.sort_order = Some(SortOrder::Descending);
        request.start_index = Some(11);
        assert_eq!(
            endpoint("https://example.com")
                .list::<User>(&request)
                .query(),
            Some(
                "filter=userName%20eq%20%22a%26b%2Bc%22&excludedAttributes=members%2Cmeta\
                 &sortOrder=descending&startIndex=11"
            )
        );
        assert_eq!(
            endpoint("https://example.com")
                .list::<User>(&SearchRequest::default())
                .query(),
            None
        );
    }
}
