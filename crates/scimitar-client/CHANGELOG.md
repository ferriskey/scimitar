# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this crate follows [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.0.2](https://github.com/ferriskey/scimitar/compare/v0.0.1...v0.0.2) - 2026-12-29

No change in this crate. All the crates of the workspace share one version.

## [0.0.1](https://github.com/ferriskey/scimitar/releases/tag/v0.0.1) - 2026-12-29

### Added

- Create, get, replace, patch, delete, list, search, pagination and bulk
- Retries that do not repeat a creation, a patch or a bulk request that may already have been applied
- `TokenProvider` trait to fetch and renew bearer tokens
- Normalization of responses that depart from the RFC
- TLS with `rustls` by default, or `native-tls`
