#!/usr/bin/env python3
"""Exercise Linux setup against local Git tags with real Cargo builds."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import pytest


REPOSITORY = "https://github.com/v4z00/Ansible-TUI.git"
LOWERCASE_REPOSITORY = "https://github.com/v4z00/ansible-tui.git"
INSTALLER = Path(__file__).resolve().parents[1] / "install.sh"
DEBIAN_LAUNCHER = INSTALLER.with_name("install-debian.sh")
PROGRAM = r"""
fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.last().map(String::as_str) {
        Some("--version") => println!("ansible-tui {}", env!("CARGO_PKG_VERSION")),
        Some("validate") => {
            let path = &args[2];
            let config = std::fs::read_to_string(path).unwrap();
            assert_eq!(config, "original configuration\n");
        }
        _ => {
            let path = &args[2];
            assert_eq!(&args[3], "init");
            assert_eq!(&args[4], "--project");
            assert!(std::path::Path::new(&args[5]).is_dir());
            assert_eq!(&args[6..], ["--inventory", "inventory.yml"]);
            std::fs::write(path, "original configuration\n").unwrap();
        }
    }
}
"""


def run(*args, cwd=None, env=None, success=True):
    result = subprocess.run(
        args,
        cwd=cwd,
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        timeout=90,
    )
    if (result.returncode == 0) != success:
        raise AssertionError(f"{args[0]} returned {result.returncode}\n{result.stdout}")
    return result.stdout


@pytest.mark.parametrize(
    ("selection", "ref"),
    [
        ((), "refs/heads/main"),
        (("--branch", "feature/debian"), "refs/heads/feature/debian"),
        (("--tag", "v0.3.4"), "refs/tags/v0.3.4"),
    ],
)
def test_debian_launcher_pins_installer_and_cleans_up(tmp_path, selection, ref):
    os_release = Path("/etc/os-release")
    if not os_release.exists() or not {"ID=debian", 'ID="debian"'}.intersection(os_release.read_text().splitlines()):
        pytest.skip("Debian entry point requires Debian")

    stub = tmp_path / "curl"
    stub.write_text(
        f"#!{sys.executable}\n"
        """
import os
from pathlib import Path
import sys

args = sys.argv[1:]
assert args[0] == "-q" and "--location" not in args and "-L" not in args
assert "--header" not in args and "--data-urlencode" not in args
assert args[args.index("--url") + 1] == (
    "https://raw.githubusercontent.com/v4z00/Ansible-TUI/" + os.environ["TEST_REF"] + "/install.sh"
)
assert "GH_TOKEN" not in os.environ
if os.environ["TEST_STATUS"] == "403":
    assert "--fail" in args
    print("403", end="")
    sys.exit(22)
Path(args[args.index("--output") + 1]).write_bytes(Path(os.environ["TEST_PAYLOAD"]).read_bytes())
print(os.environ["TEST_STATUS"], end="")
"""
    )
    stub.chmod(0o700)
    payload = tmp_path / "payload"
    payload.write_text("""\
[[ -z ${GH_TOKEN+x} && $(stat -c %a "$0") == 700 ]] || exit 1
printf "verified setup: %s\\n" "$@"
""")
    work = tmp_path / "work"
    work.mkdir()
    env = {
        **os.environ,
        "PATH": f"{tmp_path}:{os.environ['PATH']}",
        "TMPDIR": str(work),
        "GH_TOKEN": "fixture_must_not_be_reused",
        "TEST_REF": ref,
        "TEST_PAYLOAD": str(payload),
        "TEST_STATUS": "200",
    }

    def invoke(sha256, *, success=True, **overrides):
        output = run(
            "bash",
            str(DEBIAN_LAUNCHER),
            *selection,
            "--installer-sha256",
            sha256,
            "--",
            "--check",
            "--version",
            "v0.3.4",
            env=env | overrides,
            success=success,
        )
        assert not list(work.iterdir())
        return output

    digest = hashlib.sha256(payload.read_bytes()).hexdigest()
    assert invoke(digest).splitlines() == [
        "verified setup: --check",
        "verified setup: --version",
        "verified setup: v0.3.4",
    ]
    assert "SHA-256 does not match" in invoke("0" * 64, success=False)
    assert "HTTP 200" in invoke(digest, success=False, TEST_STATUS="302")
    assert "Anonymous GitHub download failed" in invoke(digest, success=False, TEST_STATUS="403")
    assert "Invalid GitHub ref" in run(
        "bash",
        str(DEBIAN_LAUNCHER),
        "--branch",
        "feature/../main",
        "--installer-sha256",
        digest,
        "--",
        "--check",
        env=env,
        success=False,
    )


def test_installer():
    with tempfile.TemporaryDirectory(prefix="atui-installer-") as temp:
        root = Path(temp)
        remote = root / "remote"
        remote.mkdir()
        (remote / "src").mkdir()
        trust = root / "release-trust"
        trust.mkdir()
        installer = root / "install.sh"
        local_install = (
            INSTALLER.read_text()
            .replace("/etc/ansible-controller/release-trust", str(trust))
            .replace("readonly trust_owner=0", f"readonly trust_owner={os.getuid()}")
        )
        installer.write_text(local_install)
        (remote / "install.sh").write_text(local_install)
        signer, foreign = root / "signer", root / "foreign"
        for key in (signer, foreign):
            run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key))
        allowed = trust / "tui.allowed"
        allowed.write_text('fixture namespaces="git" ' + signer.with_suffix(".pub").read_text())
        revoked = trust / "tui.revoked"
        revoked.touch()
        policy = trust / "policy.json"
        rule = {
            "allowed_signers": allowed.name,
            "revoked": revoked.name,
            "minimum": "v0.2.9",
        }
        policy.write_text(
            json.dumps(
                {
                    "schema": 1,
                    "generation": 1,
                    "modules": {"TUI": {"url": REPOSITORY, "stable": rule}},
                }
            )
        )
        run("git", "init", "-q", cwd=remote)

        env = {
            **os.environ,
            "GIT_CONFIG_COUNT": "1",
            "GIT_CONFIG_KEY_0": f"url.file://{remote}.insteadOf",
            "GIT_CONFIG_VALUE_0": REPOSITORY,
            "CARGO_NET_OFFLINE": "true",
            "XDG_CONFIG_HOME": str(root / "xdg config"),
        }

        def tag(tag_name, *, broken=False, key=signer, module="TUI", origin=REPOSITORY):
            version = tag_name[1:].split("-", 1)[0]
            (remote / "Cargo.toml").write_text(
                f'[package]\nname = "ansible-tui"\nversion = "{version}"\nedition = "2021"\n'
            )
            (remote / "src/main.rs").write_text("broken build" if broken else PROGRAM)
            run("cargo", "generate-lockfile", "--offline", cwd=remote)
            run("git", "add", ".", cwd=remote)
            git = (
                "git",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            )
            run(*git, "commit", "-qm", tag_name, "--allow-empty", cwd=remote)
            if key is None:
                run(*git, "tag", "-a", tag_name, "-m", tag_name, cwd=remote)
            else:
                metadata = json.dumps(
                    {
                        "schema": "ansible-controller-release-v1",
                        "module": module,
                        "origin": origin,
                        "channel": "stable",
                        "tag": tag_name,
                    }
                )
                run(
                    *git,
                    "-c",
                    "gpg.format=ssh",
                    "-c",
                    f"user.signingkey={key}",
                    "tag",
                    "-s",
                    tag_name,
                    "-m",
                    metadata,
                    cwd=remote,
                )

        tag("v0.2.8")
        tag("v0.2.9")
        prefix = root / "custom prefix"
        commands = root / "custom commands"
        project = root / "test project"
        project.mkdir()
        config = Path(env["XDG_CONFIG_HOME"]) / "ansible-tui" / "config.json"
        config.parent.mkdir(parents=True)
        launcher = commands / "ansible-tui"
        updater = commands / "ansible-tui-setup"
        settings = ("--prefix", str(prefix), "--bin-dir", str(commands))
        setup = ("bash", str(installer), *settings)

        assert "v0.2.9" in run(*setup, "--check", env=env)
        assert not prefix.exists()
        assert "policy minimum" in run(*setup, "--version", "v0.2.8", "--check", env=env, success=False)
        initial = ("--project", str(project), "--inventory", "inventory.yml")
        commands.mkdir()
        launcher.write_text("foreign command\n")
        assert "Fremder Befehl" in run(*setup, *initial, env=env, success=False)
        assert launcher.read_text() == "foreign command\n"
        launcher.unlink()

        run(*setup, *initial, env=env)
        assert run(str(launcher), "--version").strip() == "ansible-tui 0.2.9"
        assert "Installiert: v0.2.9" in run(str(updater), "--check", env=env)

        # The installed setup comes from v0.2.9 and must accept the other spelling.
        tag("v0.2.10", origin=LOWERCASE_REPOSITORY)
        tag("v1.0.0-rc1")
        assert "v0.2.10" in run(str(updater), "--check", env=env)
        run(str(updater), env=env)
        assert run(str(launcher), "--version").strip() == "ansible-tui 0.2.10"
        assert config.read_text() == "original configuration\n"
        assert (prefix / "releases/v0.2.9/ansible-tui").is_file()
        assert "Lade und baue" not in run(str(updater), env=env)
        assert "Downgrade" in run(str(updater), "--version", "v0.2.9", env=env, success=False)

        tag("v0.2.11", broken=True)
        run(str(updater), env=env, success=False)
        assert run(str(launcher), "--version").strip() == "ansible-tui 0.2.10"
        assert config.read_text() == "original configuration\n"
        for version, key, module, message in (
            ("v0.2.12", None, "TUI", "missing SSH signature"),
            ("v0.2.13", foreign, "TUI", "Release verification failed"),
            ("v0.2.14", signer, "Allgm", "unexpected signed release metadata"),
        ):
            tag(version, key=key, module=module)
            output = run(str(updater), "--version", version, env=env, success=False)
            assert message in output and "Lade und baue" not in output
            assert not (prefix / "releases" / version).exists()
        for patch, origin in enumerate(
            (
                "https://github.com/foreign/ansible-tui.git",
                "https://github.com/v4z00/other.git",
                "https://github.com/v4z00/ansible-tui.git/other",
                "https://example.invalid/v4z00/ansible-tui.git",
                "http://github.com/v4z00/ansible-tui.git",
                "https://github.com/v4z00/ansible-tui",
                "https://github.com/v4z00/ANSIBLE-TUI.git",
                "https://github.com/V4Z00/ansible-tui.git",
                [REPOSITORY, LOWERCASE_REPOSITORY],
            ),
            start=20,
        ):
            version = f"v0.2.{patch}"
            tag(version, origin=origin)
            output = run(str(updater), "--version", version, env=env, success=False)
            assert "unexpected signed release metadata" in output and "Lade und baue" not in output, origin
            assert not (prefix / "releases" / version).exists()
        # The accepted lowercase spelling does not relax the signature check.
        tag("v0.2.30", key=foreign, origin=LOWERCASE_REPOSITORY)
        output = run(str(updater), "--version", "v0.2.30", env=env, success=False)
        assert "Release verification failed" in output and "Lade und baue" not in output
        assert run(str(launcher), "--version").strip() == "ansible-tui 0.2.10"
        revoked.write_text(signer.with_suffix(".pub").read_text())
        output = run(str(updater), "--version", "v0.2.10", "--check", env=env, success=False)
        assert "Release verification failed" in output
        revoked.write_text("")
        run("git", "tag", "-f", "v0.2.10", cwd=remote)
        assert "verändert" in run(str(updater), "--version", "v0.2.10", "--check", env=env, success=False)
        print(
            "PASS: Erstinstallation, Tags, Update, Wiederholung, Fremdbefehl, "
            "Versionsschutz, fremde und gesperrte Schlüssel, unsignierte Tags, unpassende Metadaten, "
            "beide Repo-Schreibweisen, Fremdorigins und "
            "fehlgeschlagener Build"
        )


if __name__ == "__main__":
    test_installer()
