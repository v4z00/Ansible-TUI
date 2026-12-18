🇬🇧 [English](README.md) | 🇩🇪 [Deutsch](README.de.md)

# Ansible-TUI

[![CI (staging)](https://github.com/v4z00/Ansible-TUI/actions/workflows/ci.yml/badge.svg?branch=staging)](https://github.com/v4z00/Ansible-TUI/actions/workflows/ci.yml?query=branch%3Astaging)

Hallöchen, mit Ansible TUI bediene ich Ansible direkt im Terminal. Ich kann Playbooks auswählen, vor dem Start die Zielhosts prüfen und später im Verlauf nachsehen, wie ein Lauf ausgegangen ist.

Auf einem Controller mit [Ansible-Allgm](https://github.com/v4z00/Ansible-Allgm) zeigt die TUI auch die dort registrierten Befehle und ihre Beschreibungen. Du kannst sie ebenso mit einem eigenständigen Ansible-Projekt verwenden.

**[Debian-Schnellinstallation](INSTALL.de.md)** · Anonymer GitHub-Download, signierter Release, Update und Rückweg.

## Inhaltsverzeichnis

- [Erster Durchlauf](#so-sieht-ein-erster-durchlauf-aus)
- [Architektur und Voraussetzungen](#architektur-und-voraussetzungen)
- [Installation und Bedienung](#installation-und-bedienung)
- [Befehle, Konfiguration und Sicherheit](#befehle-konfiguration-und-sicherheit)
- [Update und Fehlerdiagnose](#update-und-fehlerdiagnose)
- [Dokumentation und Ökosystem](#dokumentation-und-ökosystem)

## So sieht ein erster Durchlauf aus

Mit **2** öffnest du Ansible. Bei einem eigenständigen Projekt wählst du ein Playbook, bei Bedarf ein Inventory-Limit und prüfst die Vorschau im Check-Modus. Auf einem Allgm-Controller wählst du einen registrierten Befehl. **Ctrl+D** zeigt die Beschreibung, bevor du das Formular öffnest. [Ansicht und Tastenkürzel](descriptions/oberflaeche.md#deutsch)

| Ansicht | Wofür ich sie nutze |
| --- | --- |
| Hosts | Inventory laden, aufgelöste Hosts ansehen und bei Bedarf per SSH verbinden. |
| Docker | Container eines Deployment-Hosts ansehen, Logs öffnen oder eine Aktion vorbereiten. |
| Sitzungen und Verlauf | Einen Auftrag verfolgen, seinen Exitcode nachlesen und zum Terminal zurückkehren. Mit tmux laufen Jobs bei einem Verbindungsabbruch weiter. |

Die TUI entsteht mit KI-Unterstützung und ist noch in Entwicklung. Wenn dir beim Ausprobieren etwas auffällt, schreib mir gern ein Issue.

Der Projektcode steht unter der [MIT-Lizenz](LICENSE). Für mitgelieferte Drittkomponenten gelten deren jeweilige Lizenzen.

[Changelog](CHANGELOG.de.txt) · [GitHub-Releases](https://github.com/v4z00/Ansible-TUI/releases)

Ich entwickle und teste auf `staging`. Freigegebene Änderungen kommen nach `main`.

- [Auf Debian installieren und zum ersten Mal starten](descriptions/installation.md#deutsch)
- [So sieht die TUI aus – Ansicht und Tastenkürzel](descriptions/oberflaeche.md#deutsch)
- [Betrieb](docs/BETRIEB.md) · [API](API.de.txt) · [Entwicklung und Tests](descriptions/entwicklung.txt)

## Architektur und Voraussetzungen

Der lokale Dienst koordiniert Oberfläche, Inventory, Aufträge und SQLite-Verlauf. Ansible führt die eigentlichen Aktionen aus; optional überleben Jobs mit tmux eine Client-Trennung. Die Allgm-Kataloganbindung ist optional.

| Pfad | Zweck |
|---|---|
| `src/` | Rust-Oberfläche, Dienst, Konfiguration und Aufträge |
| `docs/` | Bedienungsanleitungen |
| `descriptions/` | Installation, Oberfläche und Katalogdokumentation |
| `integration/` | Controller-Anbindung |
| `tests/` | Tests |

Vorausgesetzt sind Debian 12/13, Rust und Cargo ab 1.89, Ansible (`ansible-playbook`, `ansible-inventory`), Git, Build-Werkzeuge und optional tmux. Das Installationskonto benötigt Zugriff auf Projekt, lokalen Zustand und benötigte Zielzugänge. Downloads und Abhängigkeiten benötigen Netzwerk; Inventory-Plugins und optionale Docker-Abfragen können konfigurierte Systeme kontaktieren. Ziele und Rechte vor Aufträgen prüfen.

## Installation und Bedienung

Die [Installation](INSTALL.de.md) erklärt vertrauenswürdigen Launcher, unabhängigen Hash und signierte Stable-Releases. Anschließend Dienst mit `ansible-tui serve` in einem Terminal starten und `ansible-tui` in einem zweiten öffnen. Mit **2** Ansible öffnen, Zielauswahl und Vorschau prüfen und erst dann bewusst starten. **Ctrl+Q** schließt die Oberfläche. [Bedienung](docs/BETRIEB.md) beschreibt Sitzungen und Wiederherstellung.

## Befehle, Konfiguration und Sicherheit

`ansible-tui validate` prüft den lokalen Katalog ohne Zielhostaktionen; `ansible-tui api '{"method":"status"}'` fragt den laufenden Dienst ab. `ansible-tui watch` sieht lesend zu, `ansible-tui tmux` listet konfigurierte und Standard-Sockets. `--config PFAD` oder `ANSIBLE_TUI_CONFIG` wählt die Konfiguration, `MJH_CONFIG` ist ein Rückfallwert. `--lang de` oder `en` beziehungsweise `CONTROLLER_LANG` wählt die Sprache. Dienst und Oberfläche müssen denselben Konfigurationspfad nutzen. [Installeroptionen](INSTALL.de.md#optionen).

Passwörter im Originalterminal statt in Parametern eingeben. Auftragsargumente, Ausgaben, SQLite, Konfiguration und Sockets können vertraulich sein; Zugriff und Sicherungen schützen. Inventory-Plugins können Netzwerkzugriffe auslösen. Vorschau und Ziele prüfen; eine Vorschau garantiert keine folgenlose Ausführung. Docker-Stopp/Neustart und Ansible-Aufträge können Systeme verändern. SSH-Schlüssel und Projektrechte verantwortet der Betreiber.

## Update und Fehlerdiagnose

Jobs beenden und Oberflächen schließen, anschließend Konfiguration, Jobdateien und SQLite konsistent sichern. `ansible-tui-setup --check` prüft das signierte Release ohne Installation; `ansible-tui-setup` aktualisiert unter dem Installationskonto. `ansible-tui --version`, `ansible-tui validate` und Dienststatus getrennt prüfen. Das Update startet einen laufenden Dienst nicht neu. Bei Signaturfehlern unabhängig bereitgestellte Policy, Signierer und Sperrliste prüfen; bei Verbindungsfehlern Dienst und Konfigurationspfad, bei fehlenden Hosts Inventory und Rechte. Der [Rückweg](INSTALL.de.md#prüfung-update-und-rückweg) schaltet nur vorhandene Programme um, nicht die Jobdaten.

## Dokumentation und Ökosystem

[Installation](INSTALL.de.md) · [Betrieb](docs/BETRIEB.md) · [Alte Betriebsanleitung](docs/BETRIEB.txt) · [Oberfläche](descriptions/oberflaeche.md#deutsch) · [Release-Vertrauen](descriptions/installation.md#deutsch) · [API](API.de.txt) · [Entwicklung](descriptions/entwicklung.txt) · [Changelog](CHANGELOG.de.txt)

| Projekt | Aufgabe |
|---|---|
| [Ansible-Allgm](https://github.com/v4z00/Ansible-Allgm/blob/main/README.de.md) | Controller-Basis, Inventar und signierte Updates |
| [Ansible-Homelab](https://github.com/v4z00/Ansible-Homelab/blob/main/README.de.md) | Ergänzende Infrastrukturrollen für den Controller |
| [Ansible-TUI](README.de.md) | Terminaloberfläche, Katalog und Aufträge |
| [Ansible-SSS](https://github.com/v4z00/Ansible-SSS/blob/main/README.de.md) | Geheimnisteilung als eigenes Projekt oder Add-on |
| [Windows-Core-DC](https://github.com/v4z00/Windows-Core-DC/blob/main/README.de.md) | PowerShell-Werkzeuge für Domänencontroller |
| [V4Z00-Mail-Relay](https://github.com/v4z00/V4Z00-Mail-Relay/blob/main/README.de.md) | SMTP-Relay mit Postfix und Compose (WIP) |
