# Third-party notices

This source snapshot contains Wakkal's own source, documentation and fictional
fixtures. It does not vendor Rust dependencies or distribute a binary. Cargo resolves
dependencies from the versions and checksums in `Cargo.lock`. The counts below are
resolved packages, excluding Wakkal itself. They describe dependency metadata and
include build tools and procedural macros. The upstream licence texts govern.

## Default build

Locked Cargo metadata resolves 71 packages across all targets, or 65 when filtered
to either macOS arm64 or Linux x86-64. The all-target counts are:

| Licence declaration | Packages |
|---|---:|
| MIT OR Apache-2.0, including the reverse spelling | 51 |
| MIT | 12 |
| MPL-2.0 | 4 |
| ISC | 2 |
| (MIT OR Apache-2.0) AND Unicode-3.0 | 1 |
| Unlicense OR MIT | 1 |

The MPL-2.0 packages include three library dependencies and one compile-time
procedural macro. Their exact released source archives are:

- [cssparser 0.38.0](https://static.crates.io/crates/cssparser/cssparser-0.38.0.crate)
- [cssparser-macros 0.7.1](https://static.crates.io/crates/cssparser-macros/cssparser-macros-0.7.1.crate)
- [dtoa-short 0.3.5](https://static.crates.io/crates/dtoa-short/dtoa-short-0.3.5.crate)
- [selectors 0.41.0](https://static.crates.io/crates/selectors/selectors-0.41.0.crate)

The [Mozilla Public License 2.0](https://mozilla.org/MPL/2.0/) covers the applicable
files. Retain their licence and copyright notices if distributing their source.
For a future executable distribution, identify the MPL-covered code in that build,
make its Source Code Form available as required under sections 3.1 and 3.2, and tell
recipients how to obtain it. Review the notice obligations of any other code included
in the actual executable before sharing the artifact.

## Experimental rendered feature

Enabling `rendered` resolves 187 packages across all targets, 116 more than default,
or 163 on either of the two platform filters above. Its additional metadata includes
18 Unicode-3.0 packages, permissive alternatives with BSD-2-Clause, CC0-1.0 or MIT-0,
and Apache-2.0 with LLVM exceptions. The graph also includes the platform-conditional
`r-efi` entry, which declares MIT OR Apache-2.0 OR LGPL-2.1-or-later and is outside
both verified platform filters. These are licence declarations, not selections made
on behalf of an executable distributor.

The default build excludes chromiumoxide and Tokio. The source snapshot does not
distribute Chrome, axe-core or the historical feasibility spike.
