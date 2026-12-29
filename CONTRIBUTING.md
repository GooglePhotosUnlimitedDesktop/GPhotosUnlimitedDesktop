# Contributing

1. Run `scripts\setup.ps1`, then `scripts\test.ps1`.
2. Keep changes small and add a test for behavior that changes.
3. Code, comments, documentation and commit messages are in English. Text shown
   to users goes in `crates/desktop-ui/locales` in every language: English and
   Brazilian Portuguese in `app.yml`, the others in a file each. Corrections by
   native speakers are welcome.

## Rules that are not negotiable

- Never invent endpoints, fields or server behavior. Name the source in
  [PROVENANCE](docs/PROVENANCE.md).
- Unknown storage is unknown, never zero.
- Nothing is trashed outside `domain::may_trash_original` or an explicit user
  confirmation.
- Tests never use real accounts.
- Credentials never reach files, logs or error messages.
- No code adapted from GPL projects.

Contributions are accepted under Apache-2.0.
