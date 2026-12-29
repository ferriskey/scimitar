# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this crate follows [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.0.1](https://github.com/ferriskey/scimitar/releases/tag/v0.0.1) - 2026-12-29

### Added

- `scimitar::types`: SCIM 2.0 data model and protocol messages (RFC 7643, RFC 7644)
- `filter` feature: parser, evaluator and visitor for filters and paths
- `server` feature: provisioning server for axum, generic over the storage and the tenant
- `client` feature: async client that provisions users and groups
- Examples `inmemory_server` and `provision`
