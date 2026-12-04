# User guide

This guide walks through the desktop app screen by screen and explains the ideas behind a pool of proxies with distinct exit IPs, and the experimental whole-system mode. The same operations exist in the [CLI](cli.md). Screenshots are taken against the UI's development backend (simulated data and a simulated helper) and labelled as such.

## Contents

- [Concepts in one minute](#concepts-in-one-minute)
- [Layout, shortcuts, command palette](#layout-shortcuts-command-palette)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [Creating a pool](#creating-a-pool)
- [Unique exit IPs and rotation](#unique-exit-ips-and-rotation)
- [Groups](#groups)
- [Locations and geo profiles](#locations-and-geo-profiles)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [Whole-system mode, protection and restore](#whole-system-mode-protection-and-restore)
- [Exporting the pool](#exporting-the-pool)
- [Run modes: desktop and background](#run-modes-desktop-and-background)

## Concepts in one minute

| Term | Meaning |
|---|---|
| **Proxy endpoint** | A local listener (`127.0.0.1:PORT`, SOCKS5 or HTTP CONNECT) that your software connects to. The UI calls it a "proxy". |
| **Tor client / engine** | One Tor implementation instance (Arti or C Tor) shared by all endpoints. You start and stop it on **Overview**. |
| **Circuit** | A path through three Tor relays, built by the engine. Not shown per endpoint. |
| **Stream** | One proxied TCP connection carried over a circuit. |
| **Exit relay** | The last relay of a circuit; it connects to the destination. |
| **Exit IP** | The address the destination sees. Cirquora measures it with a small probe; it is an observation, not a promise. |
| **Isolation key** | Per-endpoint value; streams with different keys never share a circuit. "New IP" gives an endpoint a new key. |

An endpoint can only serve traffic when the engine is **Ready**. Endpoint states: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping. "Serving" means Ready, Healthy or Degraded.

## Layout, shortcuts, command palette

A sidebar with nine screens (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), a status bar (engine state, running/total endpoints, problems, connections, throughput) and a title bar with the command palette, shortcut list, theme and language switchers. A yellow "Dev backend" tag in the title bar means the UI is running on simulated data.

| Shortcut (Cmd on macOS, Ctrl elsewhere) | Action |
|---|---|
| `Mod+1` ... `Mod+9` | Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings |
| `Mod+K` | Command palette (navigate, start/stop all, New IP, export pool, theme, language, engine actions) |
| `?` | List of shortcuts |
| `Mod+N` | New proxy |
| `Mod+B` | Collapse or expand the sidebar |

The interface is available in English and Russian (the language follows the OS at first start; change it in Settings -> General or the title bar). Theme: system, light or dark.

## Home

<img src="assets/screenshot-home.png" alt="Home" width="720">

*Screenshot of the development backend: simulated data and a simulated helper.*

The first screen. It answers one question: "is my traffic going through Tor, and how do I turn it on or off?".

- **What to connect.** Two cards: **Whole system** (all TCP traffic of this computer goes through Tor, DNS is resolved through Tor, UDP and IPv6 are blocked; needs the privileged helper) and **Proxy pool** (starts your local proxy endpoints; only programs you point at a proxy use Tor, nothing else changes). The choice is saved and reused by the button, the tray and `auto_connect`. It is locked while connected: disconnect to change it.
- **The button.** One big **Connect** / **Disconnect** button with the state under it: Disconnected, Connecting (with lanes up), Connected, Degraded (some lanes down), Blocked (see below), Failed. **Options** opens Settings -> Whole-system mode (lanes, protection and the other [settings](configuration.md#whole-system-mode-settings)); **Refresh circuits** gives the circuits a new identity (available while connected).
- **Three cards.** Running proxies (or active lanes), exit countries, median latency. All values are measured.
- **IP exposure protection.** A switch (On by default) with an explanation. **Off** asks for a confirmation and says what it exposes. It applies to whole-system mode only; proxy-pool mode never changes your network.
- **First Connect without the helper.** A dialog explains that a small privileged helper must be installed, asks the operating system for administrator rights ("Install helper and connect"), and does nothing until you agree. See [installing the helper](system-mode-install.md). With a development backend this is simulated.
- **Blocked banner.** When the network is blocked (protection on and Tor unusable, or rules left behind by a crash) the banner says so, with **Retry** and **Restore network**. See [recovery](#recovery-getting-the-network-back).

Closing the window never disconnects whole-system mode. Quitting while the protection is armed is refused once with a warning, because the kill switch stays in the system until you disconnect or restore.

## Lanes

<img src="assets/screenshot-lanes.png" alt="Lanes" width="720">

*Screenshot of the development backend: simulated lanes.*

The **Lanes** screen shows whole-system mode from the inside. A **lane** is a permanent Tor identity of this mode: its own circuits and, as far as Tor allows, its own exit IP. New TCP connections are spread over the live lanes (**sticky**: the same destination keeps its lane, or **round robin**). Five cards: live lanes of the total, exit countries, median latency, UDP packets blocked (Tor cannot carry UDP), and the protection state read from the firewall rules. The table has one row per lane: state (Healthy, Starting, Recovering, Failed, Stopped), exit IP, country, latency, active flows, bytes in and out, when the last probe succeeded, how long the exit IP has been held, the last error, and a **New IP** button for that lane. Filters: All, Live, Starting, Failed, Stopped, and a search over lane number, IP or country. **Refresh all** (and the per-lane **New IP**) gives lanes a new identity; **connections on a refreshed lane are closed** and must reconnect, and the app asks before it replaces every lane. A lane that shares its exit IP with another live lane is flagged duplicate: Tor chooses exits, so uniqueness is best effort here too. The screen is empty (with a hint) while whole-system mode is not connected. The same data is in `cirquora system lanes`.

## Overview

<img src="assets/screenshot-overview.png" alt="Overview" width="720">

*Screenshot of the development backend with sample data.*

Five tiles: engine state (with bootstrap percent), running endpoints out of total, endpoints with problems, active connections, throughput (down and up). Below: **Start engine / Stop engine** and **Refresh circuits** (new circuits for new connections; existing connections keep running), a short traffic chart, group health, and the latest important events with a link to Activity.

Stopping the engine stops every endpoint first.

## Proxies

<img src="assets/screenshot-proxies.png" alt="Proxies with inspector" width="720">

*Screenshot of the development backend with sample data.*

The main table (virtualized, so it stays responsive with large pools). Columns: status, name, group, country, local endpoint, exit IP, latency, uptime, row actions; the **Columns** menu adds protocol, connections, traffic and last check. A **dup** badge next to the exit IP means another serving endpoint currently has the same exit IP (measured); a check mark means unique.

- **Search** matches name, port or IP. Filters: status (all / running / problems / stopped), country, group.
- **Row actions**: start or stop, **New IP**, and a menu (restart, edit, copy endpoint, copy exit IP, delete).
- **Select** rows with the checkboxes or Space; the **Actions** menu works on the selection: start, stop, restart, **New IP for selected**, delete, **Export selected as list**; and on the whole pool: **Start all**, **Stop all**, **New IP for all running**, **Export pool as list**.
- **Inspector** (click a row): connection details, latency, uptime, active connections, traffic, exit country and IP, whether the exit IP is unique, when it last changed, the geo policy (own or inherited), protocol, group, binding, auto-start, unique-exit and rotation settings, recent events for this endpoint, and Stop / Restart / New IP / Edit / Delete.
- Keyboard: arrows to move, Space to select, Enter to edit.

Edit dialog fields: name, protocol, local port (with **Suggest free port**), group, listen address, exit countries (allow, exclude, strict), start automatically, unique exit IP, IP rotation, and **Allow external access** (see [Security model](security.md); requires credentials and an explicit acknowledgement).

## Creating a pool

**One by one.** Proxies -> **New proxy** (`Mod+N`; the main part of the split button creates one proxy, the arrow opens **New proxy...** and **New group of proxies...**). Use **Suggest free port** each time; ports are 1024-65535 and must be unique.

**A whole group at once.** Use the arrow next to **New proxy** (or the command palette) -> **New group of proxies...**, or switch the dialog to **Multiple**. Choose how many (1-200, within the endpoint limit), a name prefix, the first port (ports are assigned in order, skipping used ones), the protocol, exit and rotation settings, and optionally a group (none, existing, or new). Batch endpoints are always created on `127.0.0.1` (use a single proxy for external access). Creation runs one by one with progress and can be stopped; if something fails you are told how many were created and why, and can keep them or **Delete the created ones**.

**Many at once from a file.** Write a [profile](configuration.md#profiles) with N endpoints and import it: Settings -> Advanced -> **Import...**, or `cirquora config import pool.json`. A generator for 20 sequential ports:

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

Imports validate first and change nothing on error. Imported files never change security-relevant settings (engine, API, limits, run mode); entries that bind outside loopback or auto-start produce warnings.

Then **Start all** (Actions menu) or `cirquora start --all`. Endpoints become Healthy once their exit probe succeeds. With **unique exit IPs** on (the default), the pool converges to distinct exit IPs over the next seconds to about a minute; a pool of 20 took up to 73 s in the live test ([measurements](arti-backend-notes.md)).

Practical sizing: every endpoint is a real circuit load on the Tor network. Start with what you need, not with 1000. If you need more endpoints than the exits available for your country policy, uniqueness cannot hold (see below).

## Unique exit IPs and rotation

**Unique exit IP** (per endpoint, default on; default for new endpoints is in Settings -> Network). When on, Cirquora measures the endpoint's exit IP and, if another serving endpoint shares it, gives this endpoint a new isolation key and probes again (up to 8 attempts). If it cannot get a unique IP the endpoint stays up but becomes **Degraded** with the message "could not obtain a unique exit IP (pool larger than available exits for policy?)".

This is **best effort**. Tor does not guarantee distinct exits; see [README](../README.md#how-uniqueness-works-and-its-limits) for the limits.

**New IP.** Available on a row, in the inspector, in bulk actions, in the command palette, in the CLI (`cirquora rotate <name|id>|--group|--all`) and the HTTP API. It gives the endpoint a fresh identity, probes the exit, and if unique-exit is on repeats until the new IP differs from every other serving endpoint (and from the old one, best effort). It waits up to roughly a minute; endpoints that have not converged are reported as *pending* and continue in the background. Only the chosen endpoints change; the others keep their circuits. Existing connections through the rotated endpoint continue on the old circuit; **new** connections use the new one.

**IP rotation policy** (endpoint, or group default):

| Mode | Behaviour |
|---|---|
| On demand (default) | Changes only when you press New IP (or when Tor replaces an expired circuit by itself). |
| Every N seconds | Automatic New IP on a timer. Minimum 30 s, maximum one week. |
| Sticky | Keeps the current IP as long as possible: never rotated by Cirquora on its own, and never yields in a uniqueness conflict. Tor can still replace an expired circuit. A sticky endpoint cannot also have an interval. |

## Groups

A group shares defaults between endpoints: **geo policy**, **recovery settings**, **rotation policy**, and a suggested *unique exit* value used to pre-fill new endpoints. An endpoint's own setting overrides the group's (the UI marks overrides). Each group shows how many of its endpoints are running or have problems, with **Start all** and **Stop all** for the group. You can add existing endpoints to a group, move or remove them, rename or delete the group; deleting a group ungroups its endpoints (they keep their own settings and keep running but lose the group defaults).

Recovery settings: automatic recovery on or off, max attempts (1-100), initial backoff (at least 100 ms), maximum backoff (at least the initial). After max attempts the endpoint becomes **Failed** (circuit breaker). With **Auto-recover after failure** on (the default, also in the New/Edit proxy dialog and the group defaults) it is then restarted every 30-60 s without giving up, and the row shows "next attempt in N s"; with it off it stays Failed until you restart it. An endpoint you stopped yourself (one, a group, **Stop all**, the Tor client) is never restarted automatically. The details panel shows "Auto-recover: On". See [auto-recover](configuration.md#auto-recover).

## Locations and geo profiles

**Locations** lists exit countries with how many exit relays the engine currently reports and how many of your endpoints exit there. Availability comes from the engine; nothing is guessed. If the engine is not ready the screen says availability is unknown.

A **geo policy** has an allow list, an exclude list and a **strict** flag:

- Empty allow = any country (except those excluded).
- **Strict**: if no exit matches, the endpoint fails (error code `no_exit_for_policy`, CLI exit code 8) instead of relaxing. It never silently falls back.
- Non-strict: the engine may use another exit and logs a warning.

A **geo profile** is a saved, named policy. Create one from scratch or from selected countries, then **Apply** it to selected endpoints or as a group's default (it copies the policy; later edits to the profile do not change endpoints that already use it).

Backend differences matter here: Arti supports one country per stream (several allowed countries are emulated by choosing one, so one endpoint stays in one country) and emulates exclude lists; C Tor supports allow and exclude lists natively. See [README](../README.md#arti-vs-c-tor).

**Tip.** With a strict single-country policy the number of distinct exit IPs is limited by the exits available in that country. A live test with 10 endpoints in strict `DE` converged to 10 unique IPs (strict `DE`, one run). A pool larger than the number of exits in the chosen country cannot be unique; the extra endpoints stay degraded.

## Statistics

<img src="assets/screenshot-stats.png" alt="Statistics" width="720">

*Screenshot of the development backend: sample data, labelled "Demo data" in the app.*

A local, measured record of how you used Tor (details and the exact rules: [statistics.md](statistics.md)). Nothing leaves your computer, and destinations and client addresses are never recorded.

- **Range:** 24 hours, 7 days, 30 days, Year, All time.
- **Cards** (some with a small trend): traffic in and out, exit IPs found (distinct, measured by probes) with the relays and exit relays of the current consensus when the engine can tell, countries, networks (ASN), connections, identity changes (every time an endpoint or lane got a new exit), Tor client uptime, probe success, live exit IPs.
- **Charts** (SVG, with hover details and a **View as table** alternative for every chart): traffic over time (hour, day or week buckets), traffic by exit country and by network (ASN), top exit IPs, traffic by endpoint and lane, the latency distribution of probes, IP uniqueness (identity changes that ended unique versus a duplicate left), a heatmap of activity by weekday and hour in your local time, and exit IPs per period.
- **Exit IP table** (all exit IPs since collection started): sort by traffic, times used, time held or last seen; search by IP prefix, country, ASN or organization; copy an IP; export as JSON or CSV.
- **Settings and clearing** are a block at the bottom of the Statistics screen: collect statistics on or off, retention in days (7 to 3650), **Clear statistics**.

Traffic per exit IP is approximate: Tor does not say which exit each connection used, so an endpoint's bytes are attributed to the exit IP it had at its last successful probe. Totals are exact. The same data: `cirquora stats`, `cirquora stats exits`, `cirquora stats export`.

## Activity

A live, bounded event log of Cirquora events (engine, proxy, health, rotation, storage): level, component, message. Search, level filter (all, info and above, warnings and errors, errors only), component filter, pause and resume, jump to latest, copy an event. **Export diagnostics** produces a secret-free bundle (engine state, settings, recent events) for bug reports; read it before sharing. The log never contains your traffic, destinations or passwords. The number of retained rows is `limits.log_retention_rows`.

## Settings

Ten sections. Every field is documented in the [configuration reference](configuration.md).

| Section | Contents |
|---|---|
| General | Language, run mode, start minimized, notifications, close to tray (off by default; stored by the app, not in the settings database), stop background service |
| Appearance | Theme, collapsed sidebar (apply immediately) |
| Network | Default exit country, unique exit IPs by default, DNS through Tor (see the warning below), local binding info, **GeoIP database** (status, Check now, automatic update, download path, ASN and City) |
| Whole-system mode | Lanes (8-22), dispatch, lane rotation, IP exposure protection, LAN exemption, IPv6, exit countries, auto-connect, and **Restore network** ([settings reference](configuration.md#whole-system-mode-settings)) |
| Tor Engine | Arti, Tor (C) or Mock, engine state, what the chosen engine supports |
| Health Monitoring | Check interval, auto reconnect |
| Privacy & Security | Telemetry (permanently off), secrets, the security model and its limits |
| Integrations | Optional local HTTP API: on/off and port |
| Advanced | Resource limits, profile export (JSON or TOML) and import |
| About | Version, **Updates** (check now, automatic check, Stable or Beta channel; inactive until the first signed release, see [configuration](configuration.md#updates-desktop-app)), license, responsible use, not-official notice, GeoLite2 attribution |

Changes in most sections are staged: use **Save changes**, **Discard changes** or **Reset to defaults** in the footer. Appearance and language apply instantly.

### GeoIP database

Country, network and (optionally) city of each exit IP come from MaxMind GeoLite2 databases stored on your computer; nothing is looked up online. **You do not have to do anything:** on first launch the app downloads the database (the status bar shows "Downloading GeoIP database…" and Locations says the same), then checks for a newer one at every start and once a day, installs it in the background and tells you once with a small notice ("GeoIP database updated automatically", plus a system notification if notifications are on). Settings -> Network -> GeoIP database shows the build date, the last check and a **Check now** button. By default the download goes through Tor so GitHub never sees your IP address; **Direct** is an opt-in that does (the screen warns you). If a download fails the app says so with the reason, keeps the old database and retries by itself; exit countries come from the Tor engine meanwhile. GeoIP data are statistical and can be wrong, especially for cities.

## Whole-system mode, protection and restore

Whole-system mode (experimental) sends **all TCP traffic of this computer** through Tor without any per-program setup. Full guide: [system-mode.md](system-mode.md). The essentials:

1. **Install the helper once.** Everything that changes the network (firewall rules, TUN device, routes, resolver) is done by the small privileged helper `cirquora-netd`; the app and daemon run without administrator rights. The first Connect on **Home** offers to install it. Without it, Connect fails with `helper_missing` and nothing is changed. Helper packages are not part of any release yet, see [system-mode-install.md](system-mode-install.md).
2. **Connect** on **Home** (choose *Whole system*), or `cirquora system connect`. The rules are installed and measured first, then the tunnel starts, then the app waits for the lanes. States: *connected* (all lanes alive), *degraded* (some), *blocked* (none, the protection cuts the network).
3. **IP exposure protection** (default on) is a kill switch in the operating system's firewall. If Tor stops working, your applications have **no network** instead of silently using your real connection. That is the protection working, not a bug. The rules live in the kernel: they survive a crash of the app, the daemon or the helper, and a normal daemon shutdown while connected leaves the machine blocked until you connect again, disconnect or restore. With the protection **off**, a Tor failure exposes your real IP address; the app asks for confirmation every time.
4. **What still does not work.** UDP (QUIC, VoIP, games, NTP off the LAN) is blocked; IPv6 is blocked by default; services that block Tor exits block you; applications keep their fingerprints and logged-in accounts identify you whatever the IP; other devices and bridged virtual machines are not covered. See [the limits](system-mode.md#limits-what-it-does-not-protect).
5. **Platforms.** Verified by running only in a Linux container lab. The macOS and Windows backends exist but have **never been run on a real system**; do not rely on them.
6. **C Tor.** With the protection on, a connect with the C Tor engine is refused (`relay_list_incomplete`) because it cannot list every relay it dials; use Arti, or accept a weaker firewall permit for one connect on the command line ([why](relay-allowlist.md)).

### Recovery: getting the network back

In order of preference:

1. **Disconnect** on Home (reverse order, safe).
2. **Restore network**: the button in the blocked banner on Home, in Settings -> Whole-system mode and in the tray menu, or `cirquora system restore`. It removes every rule, route, TUN device and DNS override that Cirquora installed, asks for confirmation, is safe to repeat, and **works without the daemon** (the command then runs the standalone `cirquora-restore` code itself and needs administrator rights). Your real IP is exposed to all applications afterwards. `cirquora system restore --dry-run` prints what would be removed and changes nothing.
3. The standalone `cirquora-restore` tool, and the safe-mode notes `RESTORE.txt` that ship with it ([system-mode-install.md](system-mode-install.md#5-the-emergency-binary-cirquora-restore)).

Uninstalling the app and the helper also removes the rules, routes and drivers. Symptoms and fixes: [troubleshooting](troubleshooting.md#whole-system-mode).

## Exporting the pool

Proxies -> Actions -> **Export pool as list...** (or the command palette, or **Export selected as list...**). Choose **URL** (`socks5://127.0.0.1:10801`; HTTP CONNECT endpoints are listed as `http://127.0.0.1:10803`), **host:port** (`127.0.0.1:10801`) or **For apps**, then copy or **Save as file**. Lines are ordered by port. **For apps** shows ready-to-copy snippets for curl, Python requests, Node.js, Firefox, Chrome / Edge and proxychains, built from the endpoint with the lowest port (replace the port to use another one). Endpoints that need a username and password are listed without credentials; the dialog tells you how many, and the snippet carries a `USER:PASS` placeholder. Recipes for using the list are in [using-with-other-software.md](using-with-other-software.md).

## Run modes: desktop and background

| Mode | Where the manager runs | When you close the window |
|---|---|---|
| Desktop | Inside the app | Endpoints stop |
| Background | A `cirquora-daemon` started by the app | Endpoints keep running; Settings -> General has **Stop background service** |

Headless use is the daemon and CLI without the app. The change of run mode applies the next time the app starts. **Close to tray** hides the window instead of quitting; on Linux/GNOME the tray may not be visible, see [troubleshooting](troubleshooting.md#the-window-disappears-and-i-cannot-bring-it-back-linux-gnome).
