# Security policy

## Reporting a vulnerability

Please report it privately through GitHub's private vulnerability reporting (this repository's
Security tab, "Report a vulnerability"). Do not open a public issue for it.

## What counts

- Anything that puts a provider key or the user's contact address into an error, `Debug` or
  `Display` output, the cache, or a request to another host than the provider's.
- Anything that lets one security's figures be shown as another's.

## How releases are protected

The crate is published to crates.io from a signed tag on `main` by its maintainer; the application
pins an exact version. Dependencies are checked on every pull request (`deny.toml`) and the
workflows are audited with zizmor.
