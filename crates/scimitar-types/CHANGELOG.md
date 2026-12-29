# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this crate follows [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.0.2](https://github.com/ferriskey/scimitar/compare/v0.0.1...v0.0.2) - 2026-12-29

No change in this crate. All the crates of the workspace share one version.

## [0.0.1](https://github.com/ferriskey/scimitar/releases/tag/v0.0.1) - 2026-12-29

### Added

- `User`, `EnterpriseUser` and `Group`, with open extensions
- List, search, PATCH, bulk and error messages, and the discovery documents
- Schema definitions of RFC 7643 as Rust values, with the corrections listed in the README
- `Password`, which hides its content from `Debug` and erases it on drop
