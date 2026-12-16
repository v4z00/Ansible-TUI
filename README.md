🇬🇧 [English](README.md) | 🇩🇪 [Deutsch](README.de.md)

# Ansible TUI

[![CI (staging)](https://github.com/v4z00/Ansible-TUI/actions/workflows/ci.yml/badge.svg?branch=staging)](https://github.com/v4z00/Ansible-TUI/actions/workflows/ci.yml?query=branch%3Astaging)

I use this terminal interface to pick an Ansible operation, check which hosts it will touch and find the result afterwards. It works with a regular Ansible project. On an [Ansible-Allgm controller](https://github.com/v4z00/Ansible-Allgm) it also reads the registered commands, their descriptions and the fields for each form.

**[Debian quick install](INSTALL.md)** · Anonymous GitHub download, signed release setup, update and rollback.

## Contents

- [First run](#a-first-run) · [Install and use](#install-and-use)
- [Architecture and prerequisites](#architecture-and-prerequisites)
- [Commands, configuration and security](#commands-configuration-and-security)
- [Update and troubleshooting](#update-and-troubleshooting)
- [Documentation and ecosystem](#documentation-and-ecosystem)

## A first run

Open **Ansible** with **2**. In a standalone project, choose a playbook, select an inventory limit if needed and review the check-mode preview. On an Allgm controller, choose a command and press **Ctrl+D** to read its description before opening the form. The [screen and keyboard guide](descriptions/oberflaeche.md) shows where the list, preview and actions appear.

| View | What you can do |
| --- | --- |
| Hosts | Load the project inventory, inspect the resolved hosts and open an SSH connection if enabled. |
| Docker | Inspect a deployment host and its containers, read logs or preview a management action. |
| Sessions and history | Follow a running job, read its exit code and return to the terminal. With tmux enabled, jobs can continue after disconnecting. |

## Install and use

Follow [INSTALL.md](INSTALL.md) to build a signed release and point it at your project. To start the local service, see the [operator guide](docs/OPERATIONS.md). In a second terminal, run `ansible-tui`. For English descriptions, use `ansible-tui --lang en ui`. Some interface labels are in German; the screen guide shows them as they appear.

[Operator guide](docs/OPERATIONS.md) · [Local API](API.txt) · [Build and test](descriptions/entwicklung.txt) · [Changelog](CHANGELOG.txt)

I develop and test on `staging`. Releases come from `main`. I use AI to help develop the TUI. Issues with the version, command and what you saw on screen are welcome. [Releases](https://github.com/v4z00/Ansible-TUI/releases) · [MIT license](LICENSE) · [Dependency licenses](THIRD_PARTY.txt)

## Architecture and prerequisites

The local service coordinates the UI, inventory, jobs and SQLite history. Ansible performs the actual operations; tmux optionally keeps jobs alive after a client disconnects. Allgm catalog integration is optional.

| Path | Purpose |
|---|---|
| `src/` | Rust UI, service, configuration and job implementation |
| `docs/` | Operating instructions |
| `descriptions/` | Installation, interface and catalog documentation |
| `integration/` | Controller integration |
| `tests/` | Tests |

Debian 12/13, Rust and Cargo 1.88+, Ansible (`ansible-playbook` and `ansible-inventory`), Git, build tools and optionally tmux are required. The installation account needs access to its Ansible project, local state and necessary target credentials. Network access is needed for fetching releases and dependencies; inventory plugins and optional Docker polling may contact configured systems. Review targets and permissions before running jobs.

## Commands, configuration and security

`ansible-tui serve` starts the local service; run `ansible-tui` in another terminal. `ansible-tui validate` checks the local catalog without target actions; `ansible-tui api '{"method":"status"}'` queries the running service. `ansible-tui watch` attaches read-only and `ansible-tui tmux` lists configured and default sockets. `--config PATH` or `ANSIBLE_TUI_CONFIG` selects configuration; `MJH_CONFIG` is a fallback. `--lang en` or `de`, or `CONTROLLER_LANG`, selects language. Configuration and service must agree on the path. See [installation options](INSTALL.md#options) and [operations](docs/OPERATIONS.md).

Use the original terminal for passwords, not command parameters. Job arguments, output, SQLite, configuration and sockets can contain sensitive data; restrict access and protect backups. Inventory plugins can make network calls. Preview targets and actions; a preview is not a guarantee of harmless execution. Docker stop/restart and Ansible jobs can change systems. SSH keys and project permissions remain the operator's responsibility.

## Update and troubleshooting

Finish jobs and close clients, then back up configuration, job files and SQLite consistently. `ansible-tui-setup --check` verifies the signed release without installing; `ansible-tui-setup` updates under the installation account. Verify `ansible-tui --version`, `ansible-tui validate`, and service status separately. Updating does not restart a running service. For signature failures check the independently provisioned policy, signer and revocation files; for connection failures check the service and matching config; for missing hosts check inventory and permissions. [Rollback procedure](INSTALL.md#verify-update-and-roll-back) switches retained executables only, not job data.

## Documentation and ecosystem

[Installation](INSTALL.md) · [Operations](docs/OPERATIONS.md) · [Screen guide](descriptions/oberflaeche.md) · [Detailed installation and release trust](descriptions/installation.md) · [API](API.txt) · [Development](descriptions/entwicklung.txt) · [Changelog](CHANGELOG.txt)

| Project | Purpose |
|---|---|
| [Ansible-Allgm](https://github.com/v4z00/Ansible-Allgm/blob/main/README.md) | Controller, inventory and signed updates |
| [Ansible-Homelab](https://github.com/v4z00/Ansible-Homelab/blob/main/README.md) | Additional infrastructure roles for the controller |
| [Ansible-TUI](README.md) | Terminal interface, catalog and jobs |
| [Ansible-SSS](https://github.com/v4z00/Ansible-SSS/blob/main/README.md) | Secret sharing as a separate project or add-on |
| [Windows-Core-DC](https://github.com/v4z00/Windows-Core-DC/blob/main/README.md) | PowerShell tools for domain controllers |
| [V4Z00-Mail-Relay](https://github.com/v4z00/V4Z00-Mail-Relay/blob/main/README.md) | SMTP relay with Postfix and Compose (WIP) |
