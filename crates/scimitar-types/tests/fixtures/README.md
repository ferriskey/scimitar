# RFC examples

Every complete JSON example of RFC 7643 and RFC 7644, one file per example, named
`<section>-<position>.json`.

Code Components extracted from RFC 7643 and RFC 7644 are Copyright (c) 2015 IETF Trust and the
persons identified as authors of the code, and are licensed under the Revised BSD License described
in Section 4.e of the [Trust Legal Provisions](https://trustee.ietf.org/license-info). They are used
in tests only and are not part of the published crates.

Line breaks added by the RFC layout inside strings are removed. Some examples are not valid JSON, or
contradict the normative text. They are repaired as follows:

| File | Repair |
|---|---|
| `rfc7643/3-1.json`, `rfc7644/3.4.2.4-1.json`, `rfc7644/3.4.3-2.json`, `rfc7644/3.5.2-1.json` | `...` placeholders removed |
| `rfc7644/3.5.2.1-2.json`, `rfc7644/3.5.2.3-4.json` | missing `}` added after `value` |
| `rfc7644/3.7.3-3.json`, `rfc7644/3.7.3-4.json`, `rfc7644/3.12-2.json` | missing `,` added after `scimType` |
| `rfc7644/3.7.3-1.json` | PATCH `data` is `{[...]}`, changed to `{"Operations": [...]}` |
| `rfc7644/3.7.2-2.json` | `status` is `{"code": "201"}`, changed to `"201"` as defined in section 3.7 |
