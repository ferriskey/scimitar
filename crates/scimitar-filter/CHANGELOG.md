# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this crate follows [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.0.2](https://github.com/ferriskey/scimitar/compare/v0.0.1...v0.0.2) - 2026-12-29

No change in this crate. All the crates of the workspace share one version.

## [0.0.1](https://github.com/ferriskey/scimitar/releases/tag/v0.0.1) - 2026-12-29

### Added

- Parser for filters, attribute paths and PATCH paths, with limits on length, depth and number of comparisons
- Evaluation of a filter on a JSON value
- `FilterVisitor` and `AttributeVisitor` to translate a filter to another query language
- Support for the `emails[type eq "work"].value eq "a"` form that Microsoft Entra ID sends
