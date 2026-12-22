use serde::{Deserialize, Serialize};

use crate::meta::Meta;
use crate::nullable::null_as_default;
use crate::schemas::SchemaDefinitionSchema;
use crate::urn;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttributeType {
    #[default]
    String,
    Boolean,
    Decimal,
    Integer,
    DateTime,
    Binary,
    Reference,
    Complex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mutability {
    ReadOnly,
    #[default]
    ReadWrite,
    Immutable,
    WriteOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Returned {
    Always,
    Never,
    #[default]
    Default,
    Request,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Uniqueness {
    #[default]
    None,
    Server,
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AttributeDefinition {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: AttributeType,
    #[serde(default)]
    pub multi_valued: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(
        default,
        deserialize_with = "null_as_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub canonical_values: Vec<String>,
    #[serde(default)]
    pub case_exact: bool,
    #[serde(default)]
    pub mutability: Mutability,
    #[serde(default)]
    pub returned: Returned,
    #[serde(default)]
    pub uniqueness: Uniqueness,
    #[serde(
        default,
        deserialize_with = "null_as_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub reference_types: Vec<String>,
    #[serde(
        default,
        deserialize_with = "null_as_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub sub_attributes: Vec<AttributeDefinition>,
}

impl AttributeDefinition {
    pub fn new(
        name: impl Into<String>,
        kind: AttributeType,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            multi_valued: false,
            description: Some(description.into()),
            required: false,
            canonical_values: Vec::new(),
            case_exact: matches!(kind, AttributeType::Binary | AttributeType::Reference),
            mutability: Mutability::default(),
            returned: Returned::default(),
            uniqueness: Uniqueness::default(),
            reference_types: Vec::new(),
            sub_attributes: Vec::new(),
        }
    }

    pub fn string(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self::new(name, AttributeType::String, description)
    }

    pub fn boolean(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self::new(name, AttributeType::Boolean, description)
    }

    pub fn reference<const N: usize>(
        name: impl Into<String>,
        targets: [&str; N],
        description: impl Into<String>,
    ) -> Self {
        Self {
            reference_types: targets.map(str::to_owned).into(),
            ..Self::new(name, AttributeType::Reference, description)
        }
    }

    pub fn complex(
        name: impl Into<String>,
        description: impl Into<String>,
        sub_attributes: Vec<Self>,
    ) -> Self {
        Self {
            sub_attributes,
            ..Self::new(name, AttributeType::Complex, description)
        }
    }

    #[must_use]
    pub fn multi_valued(mut self) -> Self {
        self.multi_valued = true;
        self
    }

    #[must_use]
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    #[must_use]
    pub fn case_exact(mut self) -> Self {
        self.case_exact = true;
        self
    }

    #[must_use]
    pub fn canonical_values<const N: usize>(mut self, values: [&str; N]) -> Self {
        self.canonical_values = values.map(str::to_owned).into();
        self
    }

    #[must_use]
    pub fn mutability(mut self, mutability: Mutability) -> Self {
        self.mutability = mutability;
        self
    }

    #[must_use]
    pub fn returned(mut self, returned: Returned) -> Self {
        self.returned = returned;
        self
    }

    #[must_use]
    pub fn uniqueness(mut self, uniqueness: Uniqueness) -> Self {
        self.uniqueness = uniqueness;
        self
    }

    pub fn sub_attribute(&self, name: &str) -> Option<&Self> {
        find(&self.sub_attributes, name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Schema {
    #[serde(default)]
    pub schemas: SchemaDefinitionSchema,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub attributes: Vec<AttributeDefinition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
}

impl Schema {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
        attributes: Vec<AttributeDefinition>,
    ) -> Self {
        Self {
            schemas: SchemaDefinitionSchema,
            id: id.into(),
            name: Some(name.into()),
            description: Some(description.into()),
            attributes,
            meta: None,
        }
    }

    pub fn attribute(&self, name: &str) -> Option<&AttributeDefinition> {
        find(&self.attributes, name)
    }
}

fn find<'a>(attributes: &'a [AttributeDefinition], name: &str) -> Option<&'a AttributeDefinition> {
    attributes
        .iter()
        .find(|attribute| attribute.name.eq_ignore_ascii_case(name))
}

fn display() -> AttributeDefinition {
    AttributeDefinition::string("display", "A human-readable name, for display only")
}

fn primary() -> AttributeDefinition {
    AttributeDefinition::boolean("primary", "Whether this is the preferred value")
}

fn kind<const N: usize>(canonical_values: [&str; N]) -> AttributeDefinition {
    AttributeDefinition::string("type", "A label for the function of the value")
        .canonical_values(canonical_values)
}

fn multi_valued<const N: usize>(
    name: &str,
    description: &str,
    value: AttributeDefinition,
    canonical_types: [&str; N],
) -> AttributeDefinition {
    AttributeDefinition::complex(
        name,
        description,
        vec![value, display(), kind(canonical_types), primary()],
    )
    .multi_valued()
}

pub fn user_schema() -> Schema {
    use AttributeDefinition as A;

    Schema::new(
        urn::USER,
        "User",
        "User account",
        vec![
            A::string("userName", "The identifier the user signs in with")
                .required()
                .uniqueness(Uniqueness::Server),
            A::complex(
                "name",
                "The components of the user's name",
                vec![
                    A::string("formatted", "The full name, formatted for display"),
                    A::string("familyName", "The family name"),
                    A::string("givenName", "The given name"),
                    A::string("middleName", "The middle names"),
                    A::string("honorificPrefix", "The title, such as `Ms.`"),
                    A::string("honorificSuffix", "The suffix, such as `III`"),
                ],
            ),
            A::string("displayName", "The name shown to end users"),
            A::string("nickName", "The casual name of the user"),
            A::reference(
                "profileUrl",
                ["external"],
                "The URL of the user's profile page",
            ),
            A::string("title", "The job title of the user"),
            A::string(
                "userType",
                "The relationship between the organization and the user",
            ),
            A::string(
                "preferredLanguage",
                "The preferred languages, as in `Accept-Language`",
            ),
            A::string(
                "locale",
                "The language tag used to localize dates, numbers and currency",
            ),
            A::string("timezone", "The IANA time zone name"),
            A::boolean("active", "Whether the account is enabled"),
            A::string("password", "The cleartext password to set, never returned")
                .mutability(Mutability::WriteOnly)
                .returned(Returned::Never),
            multi_valued(
                "emails",
                "The email addresses of the user",
                A::string("value", "The email address"),
                ["work", "home", "other"],
            ),
            multi_valued(
                "phoneNumbers",
                "The phone numbers of the user",
                A::string("value", "The phone number"),
                ["work", "home", "mobile", "fax", "pager", "other"],
            ),
            multi_valued(
                "ims",
                "The instant messaging addresses of the user",
                A::string("value", "The instant messaging address"),
                ["aim", "gtalk", "icq", "xmpp", "msn", "skype", "qq", "yahoo"],
            ),
            multi_valued(
                "photos",
                "The URLs of photos of the user",
                A::reference("value", ["external"], "The URL of the photo"),
                ["photo", "thumbnail"],
            ),
            A::complex(
                "addresses",
                "The physical mailing addresses of the user",
                vec![
                    A::string("formatted", "The full address, formatted for display"),
                    A::string("streetAddress", "The street address"),
                    A::string("locality", "The city or locality"),
                    A::string("region", "The state or region"),
                    A::string("postalCode", "The postal code"),
                    A::string("country", "The ISO 3166-1 alpha-2 country code"),
                    kind(["work", "home", "other"]),
                    primary(),
                ],
            )
            .multi_valued(),
            A::complex(
                "groups",
                "The groups the user belongs to, managed through the Group resource",
                vec![
                    A::string("value", "The identifier of the group")
                        .case_exact()
                        .mutability(Mutability::ReadOnly),
                    A::reference("$ref", ["User", "Group"], "The URI of the group")
                        .mutability(Mutability::ReadOnly),
                    display().mutability(Mutability::ReadOnly),
                    kind(["direct", "indirect"]).mutability(Mutability::ReadOnly),
                ],
            )
            .multi_valued()
            .mutability(Mutability::ReadOnly),
            multi_valued(
                "entitlements",
                "The entitlements of the user",
                A::string("value", "The entitlement"),
                [],
            ),
            multi_valued(
                "roles",
                "The roles of the user",
                A::string("value", "The role"),
                [],
            ),
            multi_valued(
                "x509Certificates",
                "The X.509 certificates issued to the user",
                A::new(
                    "value",
                    AttributeType::Binary,
                    "The DER-encoded certificate, in base64",
                ),
                [],
            ),
        ],
    )
}

pub fn group_schema() -> Schema {
    use AttributeDefinition as A;

    Schema::new(
        urn::GROUP,
        "Group",
        "Group",
        vec![
            A::string("displayName", "The name of the group").required(),
            A::complex(
                "members",
                "The members of the group",
                vec![
                    A::string("value", "The identifier of the member")
                        .case_exact()
                        .mutability(Mutability::Immutable),
                    A::reference("$ref", ["User", "Group"], "The URI of the member")
                        .mutability(Mutability::Immutable),
                    kind(["User", "Group"]).mutability(Mutability::Immutable),
                    display().mutability(Mutability::Immutable),
                ],
            )
            .multi_valued(),
        ],
    )
}

pub fn enterprise_user_schema() -> Schema {
    use AttributeDefinition as A;

    Schema::new(
        urn::ENTERPRISE_USER,
        "EnterpriseUser",
        "Enterprise user",
        vec![
            A::string(
                "employeeNumber",
                "The identifier assigned by the organization",
            ),
            A::string("costCenter", "The name of the cost center"),
            A::string("organization", "The name of the organization"),
            A::string("division", "The name of the division"),
            A::string("department", "The name of the department"),
            A::complex(
                "manager",
                "The manager of the user",
                vec![
                    A::string("value", "The identifier of the manager").case_exact(),
                    A::reference("$ref", ["User"], "The URI of the manager"),
                    A::string("displayName", "The display name of the manager")
                        .mutability(Mutability::ReadOnly),
                ],
            ),
        ],
    )
}
