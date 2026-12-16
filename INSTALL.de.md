🇬🇧 [English](INSTALL.md) | 🇩🇪 [Deutsch](INSTALL.de.md)

# Ansible TUI auf Debian installieren

[README](README.de.md) · [Betrieb](docs/BETRIEB.md)

## Inhaltsverzeichnis

- [Vorbereitung und Schnellstart](#vorbereitung-und-schnellstart)
- [Optionen](#optionen)
- [Prüfung, Update und Rückweg](#prüfung-update-und-rückweg)

## Vorbereitung und Schnellstart

Debian 12 oder 13 und das Konto verwenden, dem das Ansible-Projekt gehört. Pakete als Root beziehungsweise mit sudo installieren:

```bash
sudo apt-get update
sudo apt-get install ca-certificates curl git python3 openssh-client build-essential util-linux
```

Rust und Cargo ab 1.88 über den üblichen vertrauenswürdigen Weg installieren. `ansible-playbook` und `ansible-inventory` müssen verfügbar sein, etwa über `ansible-core` oder `.venv/bin` des Projekts. Für tmux-Betrieb zusätzlich tmux installieren. Der Launcher installiert keine Systempakete, startet keinen Dienst und plant keinen Neustart.

`install-debian.sh`, den erwarteten SHA-256-Wert von **`install.sh`** für die gewählte Quelle und die root-verwaltete Stable-Policy unabhängig über einen vertrauenswürdigen Bereitstellungsweg beziehen. Die [Release-Trust-Anleitung](descriptions/installation.md#deutsch) beschreibt Policy, Signierer und Sperrliste. Ein Hash aus demselben ungeprüften Download belegt keine Echtheit. Herkunft des Launchers vor Ausführung prüfen. Das folgende Beispiel setzt voraus, dass die geprüfte Launcherdatei im aktuellen Verzeichnis liegt, `INSTALLER_SHA256` den unabhängig bestätigten Wert enthält und das aktuelle Verzeichnis ein vorhandenes Ansible-Projekt ist. Für eine nichtinteraktive Installation `--lang de` (oder `--lang en`) angeben, um eine Sprachabfrage zu vermeiden:

```bash
bash ./install-debian.sh --installer-sha256 "$INSTALLER_SHA256" -- --project "$PWD" --lang de
```

Der öffentliche Rohdownload erfolgt anonym über `raw.githubusercontent.com`. Der Launcher prüft den Hash und führt `install.sh` aus einem privaten temporären Verzeichnis aus. Das Setup prüft getrennt den SSH-signierten Stable-Tag anhand der Policy, bevor es Quellcode auscheckt oder baut.

## Optionen

| Vor `--` | Bedeutung |
|---|---|
| `--installer-sha256 SHA256` | Erforderlicher kleingeschriebener SHA-256-Wert der freigegebenen `install.sh`. |
| `--branch NAME` / `--tag TAG` | Quelle für `install.sh`; Standard `main`, nur eine Option. Ein Branch wie `staging` wählt keinen Build von diesem Branch. |
| `--private` | GitHub-Contents-API mit verdeckter Eingabe. Fine-grained PAT nur für `v4z00/Ansible-TUI`, Contents: Read-only und kurzer Gültigkeit. Einmalige Nutzung am festen API-Endpunkt ohne Redirect; kein Token für Git, Cargo oder Setup. Signierte Tags müssen über den bestehenden Git-Transport separat lesbar sein. |

| Nach `--` | Bedeutung |
|---|---|
| `--version vX.Y.Z` | Exakte signierte Stable-Version, sonst neuester numerischer Tag; beispielsweise `v0.3.4`. |
| `--check` | Release prüfen und installierte/verfügbare Version anzeigen, ohne Installation. |
| `--project PFAD` / `--inventory PFAD` | Vorhandenes Projekt und optionales Inventory; relativer Inventory-Pfad relativ zum Projekt. |
| `--prefix PFAD` / `--bin-dir PFAD` | Absolute Installations- und Befehlsverzeichnisse; Standard `~/.local/opt/ansible-tui` und `~/.local/bin`. |
| `--config PFAD` / `--lang en\|de` | Konfiguration und anfängliche Katalogsprache; bestehende Konfiguration bleibt erhalten. |

Quell-Tag des Launchers und ausgewählte Stable-Version sind getrennte Entscheidungen. Der Anwendungstag ist nicht mit der Version von Debian-Paketen oder Rust gleichzusetzen. Keine Tokens in URLs, Argumenten, Verlaufsdaten oder Logs ablegen.

## Prüfung, Update und Rückweg

```bash
export PATH="$HOME/.local/bin:$PATH"
ansible-tui --version
ansible-tui validate
ansible-tui-setup --check
```

Bei abweichenden Pfaden das gewählte `--bin-dir` und dieselbe Konfiguration verwenden. Dienst getrennt mit `ansible-tui serve` starten und in einem zweiten Terminal `ansible-tui` öffnen; `ansible-tui api '{"method":"status"}'` prüft den laufenden Dienst. Ein fehlender Dienst oder unterschiedlicher Konfigurationspfad kann die Verbindung verhindern. Signaturfehler erfordern die Prüfung der unabhängig bereitgestellten Policy, Signierer und Sperrliste.

Vor Updates Aufträge beenden und Oberflächen schließen. Konfiguration, Jobdateien und SQLite konsistent sichern; auch Sockets und aktive Sitzungen berücksichtigen. Danach `ansible-tui-setup` unter demselben Konto ausführen. Bestehende Konfiguration und alte Releases bleiben erhalten; derselbe Tag verwendet den vorhandenen Build. Downgrade, ungültige Signatur und kollidierende Befehlsdateien werden abgelehnt. Das Umschalten startet einen laufenden Dienst nicht neu.

Für den Rückweg unklare Jobs klären, aktive TUI-Prozesse im freigegebenen Wartungsfenster beenden und Konfiguration sowie Jobdaten mit der älteren Version abgleichen. `prefix` auf das Installationsverzeichnis und `previous_tag` auf einen vorhandenen, früher geprüften Tag setzen. `readlink "$prefix/current"` prüfen und `tag-object` sowie `source-commit` des alten Releases mit den eigenen Aufzeichnungen vergleichen. Dann unter dem Installationskonto:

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

Danach Version und `validate` prüfen, bevor der Dienst separat gestartet wird. Der Wechsel betrifft nur Programme; eine Datenwiederherstellung ist ein separater Vorgang. Details zu Jobs und Sitzungen stehen in der [Betriebsanleitung](docs/BETRIEB.md).
