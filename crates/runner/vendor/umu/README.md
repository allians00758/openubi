# Bundled umu-launcher

`umu-run` is the zipapp build of [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher),
release tag [`1.4.4`](https://github.com/Open-Wine-Components/umu-launcher/releases/tag/1.4.4)
(`umu/umu-run` from `umu-launcher-1.4.4-zipapp.tar`). It is a Python zip
application run through `#!/usr/bin/env python3`. `openbnet-runner` embeds it
and unpacks it at run time when `/usr/bin/umu-run` is not installed.

- `VERSION`: the release tag.
- `SHA256`: SHA-256 of `umu-run`, checked by the crate's tests.
- `LICENSE`: umu-launcher's license, GPL-3.0, taken from the same tag.

## Licenses of the contents

The zipapp contains umu-launcher (GPL-3.0, see `LICENSE`) and these
third-party Python packages:

| Package     | Version | License              |
|-------------|---------|----------------------|
| python-xlib | 0.33    | LGPL-2.1-or-later    |
| urllib3     | 2.7.0   | MIT                  |
| truststore  | 0.10.4  | MIT                  |
| six         | 1.17.0  | MIT                  |

The zipapp holds uncompiled Python source. The corresponding source is the
upstream repository at the release tag:
<https://github.com/Open-Wine-Components/umu-launcher/tree/1.4.4>.

## Updating

Do not edit these files by hand. Run `scripts/update-umu.sh <version>` from
the workspace root. It replaces `umu-run`, `LICENSE`, `VERSION` and `SHA256`
together and prints the checksums to compare with the release page. Then
update the release tag and package versions in this README.
