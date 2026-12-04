> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Statistics

Cirquora führt eine kleine lokale Aufzeichnung darüber, wie Sie Tor genutzt haben: welche Exit-IP-Adressen gefunden und genutzt wurden, wie viel Verkehr durch das Programm und über welchen Exit lief und wie oft sich Identitäten geändert haben. Sie wird auf dem Bildschirm **Statistics** der App und über `cirquora stats` ([CLI](cli.md#cirquora-stats)) angezeigt. Nichts verlässt jemals Ihren Rechner.

Diese Seite beschreibt die Funktion aus Sicht der Anwender.

## Was erfasst wird

Nur Fakten, die gemessen wurden:

- **Exit-IP-Adressen von Tor**, gefunden durch die periodischen Exit-Probes Ihrer Endpunkte, mit Land, Netz (ASN und Organisation) und Stadt aus der lokalen GeoIP-Datenbank. Pro Exit: erstes und letztes Mal gesehen, wie oft ein Endpunkt darauf gelandet ist, wie lange ein Endpunkt ihn gehalten hat, ihm zugeordnete Bytes ein/aus und Verbindungen.
- **Verkehr**: Bytes ein und aus und die Anzahl der Client-Verbindungen, pro Stunde, pro Endpunkt und pro Exit-IP.
- **Identitätswechsel**: jedes Mal, wenn sich der Exit eines Endpunkts geändert hat oder seine Identität rotiert wurde („New IP“, automatische Rotation, Ersetzen eines doppelten Exits, ein von einer Probe bemerkter natürlicher Circuit-Wechsel).
- **Probe-Ergebnisse**: Erfolge, Fehlschläge und Latenzstufen (bis 350 ms, bis 800 ms, langsamer).
- **Tor-Client**: wie oft er bereit wurde und für wie viele Sekunden er bereit war.
- **Duplikate**: wie viele Suchen nach eindeutigen Exits mit einem ungelösten doppelten Exit endeten.
- **Fakten zum Tor-Netzwerk**, nur wenn die Engine sie liefern kann: Relays und Exit-Relays im aktuellen Consensus. Andernfalls zeigt der Bildschirm „no data“.

## Was nie erfasst wird

- Ziele: keine Domains, URLs oder IP-Adressen der besuchten Websites und keine Ports.
- Clients: keine Adressen der Programme oder Geräte, die Ihren Proxy nutzen.
- Inhalt des Datenverkehrs.
- Alles über den Benutzer, den Rechner oder das Netzwerk außerhalb der Exit-Adressen von Tor.

Die Datenbank hat für nichts davon eine Spalte, und keine API nimmt es entgegen. Die Testsuite prüft die Datenbankdatei, die Exporte, die Berichte und das Aktivitätsprotokoll auf die Ziel- und Client-Adressen von echtem Testverkehr.

## Wie Verkehr einer Exit-IP zugeordnet wird

Tor teilt Cirquora nicht mit, welches Exit-Relay jede einzelne Verbindung genutzt hat. Cirquora ordnet die Bytes eines Endpunkts daher **der Exit-IP zu, die dieser Endpunkt bei seiner letzten erfolgreichen Probe hatte** (die Probe verwendet denselben Isolationsschlüssel wie der Verkehr des Endpunkts, misst also dieselben Circuits). Verstehen Sie den Verkehr pro IP als „näherungsweise dem zuletzt gemessenen Exit zugeordnet“:

- Unmittelbar bevor sich der Exit eines Endpunkts ändert, werden die bis dahin bewegten Bytes übergeben, sodass sie beim alten Exit bleiben.
- Circuits können sich zwischen zwei Probes ändern; die Bytes dieser Lücke gehen an den zuletzt gemessenen Exit.
- Bytes eines Endpunkts, der noch keinen gemessenen Exit hat (zum Beispiel direkt nach einem Start, vor der ersten Probe), werden in den Summen und in einem eigenen Zähler *unattributed* (nicht zugeordnet) gezählt. Die Summen pro IP entsprechen daher der Gesamtsumme minus genau diesem Betrag; nichts wird geraten.
- Die Summen sind exakt: Sie entsprechen den Zählern der Endpunkte. Die wenigen Bytes der lokalen Liveness-Prüfung des Daemons an einem Endpunkt sind in den Byte-Summen enthalten (etwa fünf Bytes pro Prüfung), nicht aber in der Verbindungszahl, die nur Client-Verbindungen zählt.

„Exit IPs found“ ist die Anzahl der **von Probes beobachteten verschiedenen Exit-IPs**. Die Anzahl der Relays und Exit-Relays im aktuellen Consensus wird daneben als Hintergrundinformation angezeigt, wenn die Engine sie liefert.

## Bedienelemente

Am unteren Rand des Bildschirms **Statistics** (oder mit `cirquora config set`):

| Einstellung | Standard | Bedeutung |
|---|---|---|
| `stats.enabled` | an | Statistiken lokal erfassen. Das Ausschalten beendet die Aufzeichnung sofort; vorhandene Daten bleiben, bis Sie sie löschen. |
| `stats.retention_days` | 365 | Wie lange Daten aufbewahrt werden (7 bis 3650 Tage). Ältere Zeilen werden automatisch gelöscht (beim Start, einmal täglich und sofort, wenn Sie den Zeitraum verkürzen). |

- **Export** (JSON oder CSV): die Tabelle der Exit-IPs, `cirquora stats export --format csv --out exits.csv`. CSV-Zellen, die als Tabellenkalkulationsformeln interpretiert werden könnten, werden entschärft.
- **Clear statistics**: löscht alles (`cirquora stats reset --yes`). Die Größe der Datenbank ist durch den Aufbewahrungszeitraum und durch feste Obergrenzen für Zeilen begrenzt, unabhängig vom Verkehr.

## Für Integratoren

Statistiken sind aggregiert (stündliche und tägliche Zeilen), keine Ereignisse. Der Daemon schreibt sie in Stapeln, ohne den Verkehrspfad zu berühren.

- IPC-Befehle (siehe `crates/cirquora-ipc/src/proto.rs`): `stats_report {range, exit_sort, limit, tz_offset_minutes}`, `stats_overview`, `stats_exit_ips {sort, limit, offset, search}` (antwortet `{rows, total}`), `stats_export {format}` (antwortet `{format, text}`; der Daemon verweigert Exporte über 48 MiB), `stats_reset`. Ereignis-Topic `stats`: `stats_updated`, höchstens einmal pro 5 s und nur, wenn etwas aufgezeichnet wurde.
- Befehle der Desktop-App: `stats_report`, `stats_overview`, `stats_exit_ips` (nur Zeilen), `stats_export` (Text), `stats_reset`; Ereignis `cirquora://stats-updated`.
- HTTP-API (schreibgeschützt): `GET /v1/stats/overview`, `GET /v1/stats/report?range=` ([API](../../api.md#statistics), englisch).
- Zeiträume: day (stündliche Buckets), week (6 Stunden), month (täglich), year (wöchentlich), all (Kalendermonate). Die Heatmap verwendet den UTC-Versatz des Betrachters (`tz_offset_minutes`; UTC über HTTP).
- Quellen von Ereignissen sind Endpunkt-IDs und, für den System-Modus, `lane:N`; alle laufen über den einzigen Recorder des Daemons (`Manager::stats_recorder()`).
