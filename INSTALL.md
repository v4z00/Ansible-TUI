🇬🇧 [English](INSTALL.md) | 🇩🇪 [Deutsch](INSTALL.de.md)

# Install Ansible TUI on Debian

[README](README.md) · [Operations](docs/OPERATIONS.md)

## Contents

- [Provisioning and quick install](#one-command-after-provisioning)
- [Options](#options)
- [Verification, update and rollback](#verify-update-and-roll-back)

## One command after provisioning

Use the account that owns your Ansible project. Prepare Debian 12 or 13 with
these packages (omit `sudo` in a root shell):

```bash
sudo apt-get update
sudo apt-get install ca-certificates curl git python3 openssh-client build-essential util-linux
```

Install Rust and Cargo 1.89 or later through your normal toolchain channel.
Your project also needs `ansible-playbook` and `ansible-inventory` (from Debian
`ansible-core` or the project's `.venv/bin`). Install tmux separately if using
tmux-based sessions and jobs. The launcher doesn't install
system packages, start the TUI service or schedule any restart.

Obtain `install-debian.sh`, the expected SHA-256 of **`install.sh`** at the
chosen GitHub ref, and the root-owned TUI release policy through your trusted
provisioning channel. The [release trust guide](descriptions/installation.md#release-trust)
specifies the policy, signer and revocation files. Verify the launcher's
provenance before running it. The expected hash can come from the manifest
in an independently verified checkout; a hash retrieved alongside an
unverified download cannot establish its authenticity.

With `INSTALLER_SHA256` set to that approved value and the project path replaced
with an existing project, run the following. Specify `--lang en` (or `--lang de`)
for noninteractive installation to avoid a language prompt:

```bash
bash ./install-debian.sh --installer-sha256 "$INSTALLER_SHA256" -- --project /path/to/ansible-project --lang en
```

The public download uses `raw.githubusercontent.com` anonymously, without a
Contents API request. The launcher fetches `install.sh` at the validated branch
or tag, checks its SHA-256 and runs it from a private temporary directory. Setup
separately verifies the SSH-signed Stable tag against the provisioned policy
before it checks out or builds code.

## Options

| Before `--` | Meaning |
| --- | --- |
| `--installer-sha256 SHA256` | Required lowercase SHA-256 of the approved `install.sh` bytes. |
| `--branch NAME` / `--tag TAG` | Select where to fetch `install.sh`. Default: `main`. Supply only one. Selecting a branch (including `staging`) never selects a build from that branch. |
| `--private` | Use the GitHub Contents API and prompt with hidden input. Create a GitHub **fine-grained PAT** for owner `v4z00`, limited to repository `Ansible-TUI`, **Contents: Read-only**, with a short expiry. The token is used once at the fixed API endpoint, without redirects, and is not passed to Git, Cargo or setup. Signed Git tags must be independently readable through the existing Git transport; the API token doesn't configure private Git access. |

| After `--` | Meaning |
| --- | --- |
| `--version vX.Y.Z` | Select an exact signed Stable version, for example `v0.3.4`; otherwise setup selects the latest numeric tag. |
| `--check` | Verify the selected release and show installed/available versions without installing. |
| `--project PATH` / `--inventory PATH` | Existing Ansible project for initial setup; optional inventory relative to the project. |
| `--prefix PATH` / `--bin-dir PATH` | Absolute installation and command directories; defaults are `~/.local/opt/ansible-tui` and `~/.local/bin`. |
| `--config PATH` / `--lang en\|de` | Config path and initial catalog language; existing config is preserved. |

## Verify, update and roll back

```bash
export PATH="$HOME/.local/bin:$PATH"
ansible-tui --version
ansible-tui validate
ansible-tui-setup --check
```

For custom locations, use your chosen `--bin-dir` and the same config path.
Start the service separately with `ansible-tui serve`, then use
`ansible-tui api '{"method":"status"}'` in another terminal to query its status.
Before updating, let jobs finish and close open UIs. Back up the configuration,
job files and job database using a consistent backup. Then run `ansible-tui-setup`
under the same account. Existing configuration and previous release directories
are kept. Repeating setup with the same tag reuses the installed build. Setup
refuses a downgrade, an invalid signature or a conflicting command file.
Changing the active executable does not restart a running service.

To roll back, use the retained, previously verified release. Resolve uncertain
jobs and stop active TUI processes in the approved maintenance window. Reconcile
the configuration and job store with the older version before switching. With
the intended prefix and retained tag set, check `readlink "$prefix/current"` and
confirm the older release's `tag-object` and `source-commit` against your records.
Then run under the installation account:

```bash
(
  set -euo pipefail
  flock -n 9
  test -L "$prefix/current"
  test -x "$prefix/releases/$previous_tag/ansible-tui"
  test -x "$prefix/releases/$previous_tag/install.sh"
  work=$(mktemp -d "$prefix/.rollback.XXXXXXXX")
  trap 'rm -rf -- "$work"' EXIT
  ln -s -- "releases/$previous_tag" "$work/current"
  mv -Tf -- "$work/current" "$prefix/current"
) 9<>"$prefix/.install.lock"
```

Verify the version and run `validate` before starting the service separately.
Switching `current` changes executable files only; any data restore is a separate
operation. The [operator guide](docs/OPERATIONS.md) covers the service and jobs.
