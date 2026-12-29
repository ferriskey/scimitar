# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this crate follows [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.0.1](https://github.com/ferriskey/scimitar/releases/tag/v0.0.1) - 2026-12-29

### Added

- axum router for users, groups, search, bulk and the discovery endpoints
- `ResourceProvider` and `ScimProvider` traits, generic over the tenant
- PATCH, `ETag` preconditions, filtering, sorting, pagination and projection
- Tolerance for the request shapes documented by Microsoft Entra ID and Okta
- Limits on the size and the work of a request
- `InMemoryProvider` for tests and demonstrations
