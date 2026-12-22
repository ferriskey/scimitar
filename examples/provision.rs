use std::env;
use std::error::Error;

use scimitar::client::{BearerToken, ScimClient};
use scimitar::types::{Group, Member, PatchOperation, PatchRequest, User};
use serde_json::json;

const DEFAULT_URL: &str = "http://127.0.0.1:8080";
const DEMO_TOKEN: &str = "acme-demo-token";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let url = env::args().nth(1).unwrap_or_else(|| DEFAULT_URL.to_owned());
    let token = env::var("SCIM_TOKEN").unwrap_or_else(|_| DEMO_TOKEN.to_owned());
    let client = ScimClient::builder(url, BearerToken::new(token)?)
        .allow_http()
        .build()?;

    let user = client.create(&User::new("bjensen")).await?;
    println!("created user {} version {:?}", user.id, user.version);

    let mut staff = Group::new("Staff");
    staff.members = vec![Member::new(&user.id)];
    let staff = client.create(&staff).await?;
    println!("created group {}", staff.id);

    let deactivate = PatchRequest::new(vec![PatchOperation::replace("active", json!(false))]);
    client.patch::<User>(&user.id, &deactivate, None).await?;
    let found: Vec<User> = client.find_by("userName", "bjensen").await?;
    for user in found {
        println!("{} active={:?}", user.user_name, user.active);
    }

    client.delete::<Group>(&staff.id, None).await?;
    client.delete::<User>(&user.id, None).await?;
    println!("deleted both");
    Ok(())
}
