# Security policy

scimitar parses untrusted input and sits on the path that creates and disables accounts. Reports are handled as a priority.

## Reporting a vulnerability

Do not open a public issue or pull request. Send the report to <security@ferriskey.rs>, the address of the FerrisKey project.

Include what you can of the following: the affected versions, the request or the code that reproduces the problem, and the impact you see.

## Scope

In scope, for example: a panic, unbounded memory or CPU use triggered by a request, a read or a write across tenants, a password that appears in a response or a log, a write that ignores `If-Match`.

Authentication is out of scope. The router expects it from the application, and refuses resource requests that carry no tenant.

## Supported versions

The project is pre-1.0. Fixes go to the latest minor version only.
