#!/usr/bin/env bash
# Fetch a pinned setup script and hand off to the signed release installer.
set +x
set +a
set -euo pipefail
unset GH_TOKEN
umask 077

readonly api=https://api.github.com/repos/v4z00/Ansible-TUI/contents/install.sh
readonly raw=https://raw.githubusercontent.com/v4z00/Ansible-TUI

die() { printf 'Ansible TUI Debian setup: %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'HELP'
Usage:
  bash install-debian.sh --installer-sha256 SHA256 [--branch NAME | --tag TAG] [--private] -- [setup options]

Fetches install.sh from GitHub main by default. The SHA-256 must come from
your trusted provisioning channel. The downloaded installer still verifies
the signed stable release against the separately provisioned TUI policy.

Setup options after -- include --check, --version vX.Y.Z, --project PATH,
--inventory PATH, --lang en|de, --config PATH, --prefix PATH and --bin-dir PATH.
--private prompts for a GitHub read token for the API download only.
HELP
}

ref=refs/heads/main
ref_selected=no
expected=
private=no
while (( $# )); do
    case "$1" in
        -h|--help) usage; exit 0 ;;
        --) shift; break ;;
        --private) private=yes; shift ;;
        --installer-sha256)
            [[ $# -ge 2 && $2 =~ ^[0-9a-f]{64}$ ]] ||
                die '--installer-sha256 requires an approved lowercase SHA-256.'
            expected=$2
            shift 2 ;;
        --branch|--tag)
            [[ $# -ge 2 && $2 =~ ^[A-Za-z0-9][A-Za-z0-9._/-]*$ && $ref_selected == no ]] ||
                die 'Choose one GitHub branch or tag name.'
            if [[ $1 == --branch ]]; then ref="refs/heads/$2"; else ref="refs/tags/$2"; fi
            ref_selected=yes
            shift 2 ;;
        *) die "Unrecognized bootstrap option: $1. Put setup options after --." ;;
    esac
done

[[ -n "$expected" ]] || die 'Provide an independently approved --installer-sha256.'
grep -Eq '^ID=(debian|"debian")$' /etc/os-release 2>/dev/null || die 'This entry point requires Debian.'
for dependency in curl git python3 ssh-keygen sha256sum realpath; do
    command -v "$dependency" >/dev/null ||
        die "Missing $dependency. Install ca-certificates curl git python3 openssh-client coreutils."
done
git check-ref-format "$ref" || die 'Invalid GitHub ref.'

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
installer="$work/install.sh"

download() {
    # -q ignores .curlrc. Never follow redirects, particularly with authorization.
    curl -q --proto '=https' --tlsv1.2 --fail --silent --show-error \
        --max-time 60 --max-filesize 131072 --output "$installer" --write-out '%{http_code}' "$@"
}

if [[ "$private" == yes ]]; then
    if ! IFS= read -rsp 'GitHub token (Contents: Read-only): ' GH_TOKEN </dev/tty; then
        die 'An interactive terminal is required to read the token.'
    fi
    printf '\n' >&2
    [[ "$GH_TOKEN" =~ ^[A-Za-z0-9_]+$ ]] || die 'Invalid GitHub token format.'
    # printf is a Bash builtin. The header goes to curl over stdin, never argv or the environment.
    status=$(printf 'Accept: application/vnd.github.raw\nAuthorization: Bearer %s\n' "$GH_TOKEN" |
        download --header @- --get --data-urlencode "ref=$ref" --url "$api") ||
        die 'Authenticated GitHub download failed.'
    unset GH_TOKEN
else
    # The validated full ref distinguishes branches and tags, including names with slashes.
    status=$(download --url "$raw/$ref/install.sh") ||
        die 'Anonymous GitHub download failed.'
fi
[[ "$status" == 200 ]] || die 'Expected an HTTP 200 response from GitHub.'
chmod 700 -- "$installer"
actual=$(sha256sum < "$installer")
[[ ${actual%% *} == "$expected" ]] || die 'Downloaded installer SHA-256 does not match.'

bash "$installer" "$@"
