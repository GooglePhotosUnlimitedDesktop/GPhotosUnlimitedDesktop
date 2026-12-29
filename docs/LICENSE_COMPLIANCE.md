# License compliance

GPhotosUnlimitedDesktop is licensed under Apache-2.0.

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
- **Rust crates** keep their own licenses, collected in
  [THIRD_PARTY_LICENSES](../THIRD_PARTY_LICENSES.txt), which ships with every
  package. Run `python scripts/licenses.py` when `Cargo.lock` changes. No crate
  requires the GPL.
- **Material Design** (Apache-2.0): the interface icons are Material Symbols,
  fetched by `scripts/fetch-icons.ps1`; the font is Roboto, with its license in
  `crates/desktop-ui/assets/fonts`. Colors are the Material 3 baseline scheme.
- **gpui-kit-material** 0.7.1 (MIT AND Apache-2.0): the Material 3 components,
  used as an unmodified dependency. It is pinned, since it is not stable yet.
  Its 51 MB of embedded icon fonts are left out; the icons above serve it.
- **Brand**: the name is original. The program icon is a gray version of the
  Google Photos logo (`assets/logo`, light and dark). That logo is a trademark
  of Google LLC; it is not covered by this project's license, and Google has
  not approved its use here. Whoever redistributes the program should replace
  the icon files in `crates/desktop-ui/assets`. GPhotosUnlimitedDesktop is not made by,
  affiliated with or endorsed by Google.

A contribution that adapts GPL code cannot be accepted. See
[CONTRIBUTING](../CONTRIBUTING.md).
