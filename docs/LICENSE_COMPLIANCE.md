# License compliance

Photon Harbor is licensed under Apache-2.0.

- **MIT projects** (gotohp, gpmc, Google-Photos-Toolkit, google-photos-backup):
  their notices are reproduced in
  [THIRD_PARTY_NOTICES](../THIRD_PARTY_NOTICES.md), which ships with every
  package.
- **GPL projects** (morphe-patches, kazexor-patches, Jigar-Morphe): only read
  to understand behavior. No code, comments, texts, resources or names were
  copied or translated. Features inspired by them were written from public
  format specifications and this project's own design. For that reason their
  terms, including the additional terms in Jigar-Morphe's NOTICE, do not extend
  to this program; the projects are credited in [REFERENCES](REFERENCES.md).
- **Rust crates** keep their own licenses. The exact versions are in
  `Cargo.lock`.
- **Material Design** (Apache-2.0): the interface icons are Material Symbols,
  fetched by `scripts/fetch-icons.ps1`; the font is Roboto, with its license in
  `crates/desktop-ui/assets/fonts`. Colors are the Material 3 baseline scheme.
- **gpui-kit-material** 0.7.1 (MIT AND Apache-2.0): the Material 3 components,
  used as an unmodified dependency. It is pinned, since it is not stable yet.
  Its 51 MB of embedded icon fonts are left out; the icons above serve it.
- **Brand**: the name and the program icon are original. No Google logo is
  used. "Google Photos" only names the service the program works with.

A contribution that adapts GPL code cannot be accepted. See
[CONTRIBUTING](../CONTRIBUTING.md).
