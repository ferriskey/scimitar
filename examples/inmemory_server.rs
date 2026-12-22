use std::env;
use std::error::Error;

use axum::extract::Request;
use axum::http::HeaderValue;
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};
use axum::serve;
use scimitar::server::{InMemoryProvider, RequestContext, ScimError, ServerConfig, Tenant, router};
use tokio::net::TcpListener;

const DEFAULT_ADDRESS: &str = "127.0.0.1:8080";
const DEMO_TOKENS: [(&str, &str, &str); 2] = [
    ("acme-demo-token", "acme", "entra-id"),
    ("globex-demo-token", "globex", "okta"),
];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Organization(&'static str);

#[derive(Clone, Debug)]
struct Provisioner(&'static str);

impl Tenant for Organization {
    type Principal = Provisioner;
}

fn authenticate(request: &Request) -> Option<RequestContext<Organization>> {
    let header = request.headers().get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, presented) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    DEMO_TOKENS
        .iter()
        .find(|(token, _, _)| *token == presented.trim())
        .map(|(_, tenant, principal)| {
            RequestContext::new(Organization(tenant), Provisioner(principal))
        })
}

async fn require_bearer(mut request: Request, next: Next) -> Response {
    let Some(context) = authenticate(&request) else {
        let mut response =
            ScimError::unauthorized("A valid bearer token is required").into_response();
        response
            .headers_mut()
            .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    };
    println!(
        "{} {} tenant={} principal={}",
        request.method(),
        request.uri(),
        context.tenant().0,
        context.principal().0
    );
    request.extensions_mut().insert(context);
    next.run(request).await
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let address = env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_ADDRESS.to_owned());
    let base_url = format!("http://{address}");
    let config = ServerConfig::new(&base_url);
    let app =
        router(InMemoryProvider::<Organization>::default(), config).layer(from_fn(require_bearer));

    let listener = TcpListener::bind(&address).await?;
    println!("SCIM service on {base_url}");
    for (token, tenant, _) in DEMO_TOKENS {
        println!("  tenant {tenant}: Authorization: Bearer {token}");
    }
    serve(listener, app).await?;
    Ok(())
}
