# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this crate follows [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.0.2](https://github.com/ferriskey/scimitar/compare/v0.0.1...v0.0.2) - 2026-12-29

### Added

- `ServerConfig::bulk` turns `/Bulk` off ([#6](https://github.com/ferriskey/scimitar/pull/6))

### Fixed

- Requests on a single resource, schema or resource type no longer answer 404 when the router is nested under a path with parameters ([#6](https://github.com/ferriskey/scimitar/pull/6))

## [0.0.1](https://github.com/ferriskey/scimitar/releases/tag/v0.0.1) - 2026-12-29

### Added

- `scimitar::types`: SCIM 2.0 data model and protocol messages (RFC 7643, RFC 7644)
- `filter` feature: parser, evaluator and visitor for filters and paths
- `server` feature: provisioning server for axum, generic over the storage and the tenant
- `client` feature: async client that provisions users and groups
- Examples `inmemory_server` and `provision`
