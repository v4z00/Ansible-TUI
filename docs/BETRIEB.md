🇬🇧 [English](OPERATIONS.md) | 🇩🇪 [Deutsch](BETRIEB.md)

# Ansible TUI betreiben

[README](../README.de.md) · [Installation](../INSTALL.de.md) · [Ausführliche bisherige Betriebsanleitung](BETRIEB.txt) · [Oberfläche](../descriptions/oberflaeche.md#deutsch) · [API](../API.de.txt)

## Inhaltsverzeichnis

- [Navigation](#navigation)
- [Befehle und Vorschau](#befehle-und-vorschau)
- [Inventory und Docker](#inventory-und-docker)
- [Sitzungen und Logs](#sitzungen-und-logs)
- [Einstellungen und Diagnose](#einstellungen-und-diagnose)
- [Tasten- und Einstellungsreferenz](#tasten--und-einstellungsreferenz)

## Navigation

Mindestens 60 Spalten und 20 Zeilen verwenden, empfohlen 100×30. **1** Übersicht, **2** Ansible, **3** Hosts, **4** Docker, **5** Sitzungen, **6** Verlauf, **7** Hilfe und **9** Einstellungen öffnen. **Ctrl+K** oder **:** listet Aktionen, **Ctrl+G** zeigt auch in Dialogen die Tastenhilfe.

Tab und Shift+Tab wechseln zwischen Navigation, Reitern, Liste und Aktionen. Pfeile wählen, Enter öffnet, ein Klick wählt und ein Doppelklick öffnet. Home, End, Bild auf und Bild ab bewegen lange Listen. Buchstaben springen zum Präfix, wiederholte Buchstaben zum nächsten Treffer. **/** filtert, Esc setzt zurück. Bei schmalem Terminal liegen weitere Aktionen unter **Mehr**.

Grün steht für Erfolg oder erreichbare Hosts, Gelb für laufende, wartende oder unklare Zustände, Rot für Fehler. Die Seitenleiste zählt geladene Aufträge und Fehler. Neue Abschlüsse erscheinen acht Sekunden; im Verlauf bleibt der ursprüngliche Exitcode erhalten.

## Befehle und Vorschau

Beispielsweise **Ansible → Befehle → base** öffnen, sofern dieser Befehl im angebundenen Katalog existiert. Das Zielfeld lädt das Inventory; Hosts oder Gruppen suchen, mit Leertaste markieren und übernehmen. Entweder Limit oder alle Ziele wählen. **Ctrl+P** zeigt die Vorschau; im Bestätigungsdialog ist zunächst Zurück gewählt. Der Auftrag startet erst nach einer getrennten Aktion.

Eine Zielvorgabe kann aus einer einzelnen statischen Playbook-Gruppe der registrierten Voraussetzungen stammen, sofern sie im aufgelösten Inventory existiert. Controller-Localhost-Plays werden dabei ausgeschlossen; mehrdeutige oder dynamische Gruppen ergeben keine Vorgabe. Vorschlag ändern, löschen oder in den Einstellungen deaktivieren.

**Ctrl+T** bietet dokumentierte Vorlagen, **Ctrl+U** leert den Wert; Vorlagen gelten erst nach Auswahl. Passwörter im Originalterminal eingeben. Ein falscher Quell-Hash sperrt das generierte Formular, der Terminalablauf bleibt möglich. **Ctrl+D** öffnet die Beschreibung, **Ctrl+N/P** wechselt die Katalogkategorie. Der Dienst importiert den lokalen Markdown-/JSON-Katalog ungefähr jede Minute ohne Playbooks auszuführen.

## Inventory und Docker

**Ctrl+R** unter Hosts oder das Öffnen der Zielauswahl lädt das Inventory. Ansible-Plugins können konfigurierte APIs kontaktieren. Das Leeren des Caches in Einstellungen verlangt Bestätigung und entfernt nur Inventory und Docker-Zuordnung im Speicher; erneutes Laden erfolgt bewusst.

Docker nutzt standardmäßig die Gruppe `docker_deployment_hosts` und deren Kinder. Host mit **[**, **]**, **Ctrl+O** oder der durchsuchbaren Auswahl wechseln. Reiter zeigen Anzahl, ausstehende Abfragen und Fehler; bei Fehlern bleibt der letzte erfolgreiche Stand mit Zeitstempel sichtbar.

Der Dienst fragt bekannte Hosts über nichtinteraktives SSH normalerweise alle 15 Sekunden und mit höchstens vier parallelen Anfragen ab. Alle Clients teilen den Cache. Gruppe, Intervall (5–86400 Sekunden) und Parallelität (1–16) sind einstellbar. **Ctrl+L** öffnet Logs, **Ctrl+E** eine Shell, **Ctrl+D** Details, **Ctrl+V** Ressourcen und **Ctrl+W** Compose. **Ctrl+S/X/Y** zeigen Vorschauen für Start, Stopp und Neustart. Compose nutzt nano und ein privates Vorherbild; nach Änderungen den passenden Deployment-Befehl ausführen.

Bei unterstützten Docker-Deployments kann die TUI die abschließende reine Enter-Zusammenfassung bestätigen und echte Eingaben in den Vordergrund holen. Dies sind getrennte Schalter; Löschentscheidungen bleiben beim Bediener. Automatische Behandlung gilt für registrierte Docker-Deployment-Befehle mit unterstützter linearer Strategie unter Ansible Core 2.19 oder 2.20. Andere Rückfragen im Auftragsterminal beantworten.

## Sitzungen und Logs

Mit tmux bietet die Vorschau Vorder- und Hintergrundstart. Unter **5** einen Job wählen; Enter öffnet das Terminal, **Ctrl+X** fordert Abbruch an. Im tmux-Job **Ctrl+B**, loslassen, dann **w** zur Fensterwahl; **Ctrl+B**, loslassen, dann **d** trennt. **Ctrl+Q** schließt die Verwaltungsansicht und trennt ihre Clients; aktive tmux-Jobs laufen weiter. Ein Host- oder tmux-Neustart kann Jobs dennoch beenden.

`ansible-tui watch` verbindet lesend; `ansible-tui tmux` listet konfigurierte und Standard-Sockets. Ohne aktive Jobs, Clients, UI oder unbekannte Fenster kann der Dienst seine private Sitzung beenden und bei Bedarf neu erstellen. Ohne tmux laufen Jobs direkt im aktuellen Terminal.

Unter Sitzungen aktiviert **Ctrl+P** private Ausgabeprotokolle, **Ctrl+O** liest sie. Rotation: fünf Dateien zu höchstens 10 MiB. Ausgaben können Geheimnisse enthalten. **Ctrl+A** quittiert einen abgeschlossenen Fehler unter Erhalt des technischen Zustands, Exitcodes und Zeitstempels. **Ctrl+L** leert das Ausgabelog eines abgeschlossenen Jobs, **Ctrl+W** schließt dessen Pane. Im Verlauf leert **Ctrl+L** strukturierte Ereignisse. Die Aktionen zeigen Vorschauen und entfernen keine Logs auf Zielhosts. Der Verlauf hält höchstens 10.000 Ereignisse, die Jobliste die letzten 500 plus ältere aktive oder unklare Jobs.

Bei **Unklar** den Job wählen und **Ctrl+U** oder unter **Ctrl+K** „Sperren freigeben“ wählen. Zuerst prüfen, dass abgekoppelte lokale Prozesse und Arbeiten auf Zielhosts beendet sind. Die angezeigte Job-ID exakt eingeben und mit Tab/Enter oder Klick bestätigen. Der Dienst prüft die freie Ausführungssperre und dass der Job nie startete oder seine lokale Prozessgruppe verschwunden ist. Zeitablauf allein genügt nicht. `job.recovered` wird protokolliert, der Job als unterbrochen mit unbekanntem Exitcode markiert; Prozesse werden weder beendet noch Jobs wiederholt. Der Dialog zeigt den Abgleich. Bei älteren Jobs ohne Ausführungssperre bestätigt die ID zusätzlich die eigene Prüfung von Runner, Kindprozessen und Zielarbeiten. Die private tmux-Sitzung muss erreichbar sein: zuerst `ansible-tui` öffnen. Eine laufende, umbenannte oder doppelte Pane hält die Sperre.

## Einstellungen und Diagnose

Unter **9** Einstellungen speichern. `preferences.json` ist lokal mit Modus 0600 geschützt und übersteht Updates; gespeicherte UI-Werte haben Vorrang vor anfänglichen Konfigurationswerten. Nach Wechsel des tmux-Modus die Oberfläche erneut öffnen. Der Dienst nutzt gegebenenfalls die virtuelle Projektumgebung und das lokale Binärverzeichnis des Kontos.

```sh
ansible-tui validate
ansible-tui api '{"method":"status"}'
ansible-tui --lang de ui
```

Die Validierung liest den Katalog lokal; der API-Aufruf fragt den laufenden Dienst. Der letzte Befehl öffnet die Oberfläche im aktuellen Terminal mit deutschen Katalogeinträgen. Die historische Anleitung für Version 0.2.3 bleibt unter [BETRIEB.txt](BETRIEB.txt) als Archiv erhalten; ihre Angaben können veraltet sein.

## Tasten- und Einstellungsreferenz

Tastenkürzel gelten für die aktive Ansicht beziehungsweise den Dialog; **Ctrl+G** zeigt die kontextbezogene Hilfe. Schaltflächen und Listeneinträge sind auch anklickbar.

| Kontext | Tasten und Aktion |
|---|---|
| Allgemein | **1–7**, **9** wechseln Ansichten; **Ctrl+Q** schließt die Verwaltung; **Ctrl+K** oder **:** öffnet Aktionen; **Ctrl+G** oder **?** zeigt Tastenhilfe. **Ctrl+R** aktualisiert. |
| Navigation und Listen | **Tab/Shift+Tab** wechseln den Fokus; Pfeile navigieren; **Enter** öffnet; **Pos1/Ende/Bild auf/Bild ab** bewegen Listen. **/** filtert; **Esc** leert oder geht zurück. Buchstaben springen zum Präfix, wiederholte Buchstaben zum nächsten Treffer. |
| Ansible | **Ctrl+D** Beschreibung; **Ctrl+T** bestehender Terminalablauf; **Ctrl+N/P** oder **Ctrl+Rechts/Links** wechseln die Kategorie. |
| Hosts | **Enter** öffnet SSH; **Ctrl+D** Docker für den Host; **Ctrl+T** einen Tunnel; **Ctrl+R** lädt Inventory. |
| Docker | **[ / ]**, **Ctrl+N/P** oder **Ctrl+Rechts/Links** wechseln Hosts; **Ctrl+O** wählt einen Host. **Ctrl+L/E/D/V/W** öffnen Logs, Shell, Details, Ressourcen und Compose. **Ctrl+S/X/Y** zeigen Vorschauen für Start, Stopp und Neustart. |
| Sitzungen | **Enter** öffnet das Jobterminal; **Ctrl+X** fordert Abbruch an; **Ctrl+P/O** aktivieren/lesen das Ausgabeprotokoll; **Ctrl+T** listet tmux-Sitzungen; **Ctrl+A** quittiert Fehler; **Ctrl+L** leert abgeschlossene Ausgabelogs; **Ctrl+W** schließt eine abgeschlossene Pane; **Ctrl+U** öffnet für geeignete unklare Jobs die Wiederherstellung. |
| Verlauf | **Ctrl+L** zeigt die Vorschau zum Leeren strukturierter Ereignisse. |
| Formulare und Auswahl | **Ctrl+P** zeigt die Vorschau; **Ctrl+T** bietet dokumentierte Vorlagen; **Ctrl+U** leert Eingaben. Tab/Shift+Tab wechseln Felder und Schaltflächen; Leertaste schaltet eine Auswahl, Pfeile bewegen und Enter öffnet oder übernimmt. In der Inventory-Auswahl lädt **Ctrl+R** das Inventory; **/** filtert, Esc beendet zuerst den Filter. Textfelder unterstützen Pfeile, Pos1/Ende, Rücktaste und Entf. |

Unter **9** lassen sich automatische Zielvorschläge, Docker-Statusabfragen, die automatische Bestätigung der unterstützten reinen Enter-Zusammenfassung, das Hervorholen von Docker-Eingaben, Docker-Gruppe, Abfrageintervall und Parallelität einstellen; Docker, tmux und direktes SSH sind getrennt schaltbar. Gespeicherte Einstellungen haben Vorrang vor den anfänglichen `config.json`-Werten. Docker-Änderungen und Leeren des Inventory-Caches stoppen keine laufenden Jobs und verändern keine Inventory-Dateien. Nach Wechsel der Docker-Gruppe das Inventory neu laden. Nach Änderung des tmux-Modus die Oberfläche erneut öffnen.

`ansible-tui init --project PFAD` erstellt für ein vorhandenes Projekt eine neue Konfiguration und überschreibt keine bestehende; optional setzen `--inventory PFAD`, `--docker` und `--tmux` Anfangswerte. `ansible-tui session` erstellt ausdrücklich den privaten tmux-Unterbau, `open` öffnet die Verwaltung und `ui` nutzt das aktuelle Terminal. Für Dienst und Clients `--config PFAD` oder `ANSIBLE_TUI_CONFIG` einheitlich verwenden; `MJH_CONFIG` ist ein Rückfallwert. `--lang en|de` oder `CONTROLLER_LANG` steuert die Katalogsprache. `ansible-tui --help` und `ansible-tui init --help` zeigen die Optionen der installierten Version.
