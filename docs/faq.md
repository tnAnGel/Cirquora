# Frequently asked questions

Short answers with a pointer to the page that has the detail. For symptoms and fixes see [troubleshooting](troubleshooting.md). Cirquora is pre-alpha and verified only on macOS.

## Contents

- [What it is](#what-it-is)
- [Exit IPs and rotation](#exit-ips-and-rotation)
- [Pools and limits](#pools-and-limits)
- [Backends: Arti and C Tor](#backends-arti-and-c-tor)
- [Security and privacy](#security-and-privacy)
- [Whole-system mode and statistics](#whole-system-mode-and-statistics)
- [Using it](#using-it)
- [Platforms and updates](#platforms-and-updates)

## What it is

**What does Cirquora do?** It runs a pool of local proxy endpoints (SOCKS5 or HTTP CONNECT on `127.0.0.1:PORT`) that send traffic through Tor, tries to give each endpoint a different exit IP, and lets you get a new IP for one endpoint with one click or command. See the [README](../README.md).

**Is this a VPN?** In the default proxy-pool mode, no: only programs you point at an endpoint use Tor, nothing else is touched and there is no kill switch. The experimental **whole-system mode** does send all TCP traffic of the computer through Tor with a kill switch, but it is verified only in a Linux container lab, never on macOS or Windows, and is not Tor Browser ([system-mode.md](system-mode.md), [security model](security.md)).

**Is it Tor Browser?** No. It has no browser fingerprint resistance; it is a proxy pool for programs. See [using with other software](using-with-other-software.md).

**Is it an official Tor Project product?** No. "Tor" is a trademark of the Tor Project, Inc.

## Exit IPs and rotation

**Are the exit IPs guaranteed to be unique?** No. Tor does not guarantee distinct exits. With **unique exit** on (the default) Cirquora measures each endpoint's exit IP and, if another serving endpoint shares it, rotates that endpoint (up to 8 attempts). If it cannot succeed the endpoint is marked **Degraded** and says so. See [user guide](user-guide.md#unique-exit-ips-and-rotation).

**How do I get a new IP?** **New IP** on a row, in the inspector, in the bulk Actions menu or the command palette; `cirquora rotate <name|id>`, `--group <g>` or `--all`; `POST /v1/proxies/{id}/rotate` on the [HTTP API](api.md). Only the chosen endpoints change. Existing connections keep their old circuit; new connections use the new one.

**Can an endpoint rotate on its own?** Yes: set an **IP rotation** interval (30 s to one week) on the endpoint or its group. **Sticky** endpoints never rotate by themselves and never yield in a uniqueness conflict.

**The IP my program sees differs from the one Cirquora shows.** The shown IP is the result of Cirquora's own probe through the endpoint's isolation key; Tor may use another circuit for your connections. See [troubleshooting](troubleshooting.md#the-ip-i-see-differs-from-the-one-cirquora-reports).

**Can I choose the exit country?** Yes, per endpoint or group (allow list, exclude list, **strict**). Arti uses one country per endpoint; C Tor supports lists natively. See [geo policy](configuration.md#geo-policy-and-geo-profiles).

**Where do country, city and ASN come from?** From MaxMind GeoLite2 databases that Cirquora downloads on first launch and keeps updated by itself, through Tor by default. Lookups are local; no lookup service is contacted. See [GeoIP database](configuration.md#geoip-database).

## Pools and limits

**How many endpoints can I run?** The default limit is 1000 (`limits.max_endpoints`, 1-10000). Every endpoint with traffic uses circuits on the public Tor network and exits in your chosen countries are finite, so use as few as you need. Measurements: [performance.md](performance.md).

**How do I create many endpoints?** Desktop: the arrow next to **New proxy** -> **New group of proxies...** (1-200 at once, ports assigned in order). Headless: write a [profile](configuration.md#profiles) and run `cirquora config import`. See [creating a pool](user-guide.md#creating-a-pool).

**How do I hand the whole pool to another program?** Proxies -> Actions -> **Export pool as list...** (URL or `host:port` lines, copy or save as a file). See [using with other software](using-with-other-software.md#getting-the-list).

## Backends: Arti and C Tor

**Arti or C Tor?** Arti is compiled in, needs nothing installed and is the default. C Tor drives a separately installed `tor` binary (0.4.7 or newer) and supports multi-country allow and exclude lists natively. Comparison: README [Arti vs C Tor](../README.md#arti-vs-c-tor).

**How do I use C Tor?** Install `tor` (`brew install tor`, your distribution's package), make it findable on `PATH` or set `CIRQUORA_TOR_BIN=/absolute/path/to/tor` (daemon flag `--tor-bin`), then `cirquora config set engine c_tor` (or Settings -> Tor Engine) and restart the engine. See [getting started](getting-started.md#choosing-a-backend) and [troubleshooting](troubleshooting.md#c-tor-tor-binary-not-found).

**Can I use bridges or obfs4?** Not in Cirquora today. **Onion services (.onion)?** Not enabled in this build.

## Security and privacy

**Does it log my traffic?** No. The activity log contains Cirquora events only, never destinations or content, and diagnostics exports are secret-free.

**Does it phone home?** There is no telemetry and no analytics. The network activity is Tor traffic, the exit probe (a plain HTTP request to an IP-echo service through Tor) and the GeoIP database download (through Tor by default). Once the updater is active (see [platforms and updates](#platforms-and-updates)) the desktop app also fetches a small update manifest over HTTPS, at start and daily unless you switch it off in Settings -> About; the daemon and CLI never do.

**Where are passwords stored?** Listener passwords are never written to the database, profiles or logs. They live in the OS keychain (service `dev.cirquora.app`), or for headless daemons in `CIRQUORA_SECRET_<REF>` environment variables. See [secrets](configuration.md#secrets).

**Can I reach the endpoints from another machine?** Only with the explicit **Allow external access** opt-in plus a username and password, and you should add a firewall rule. The default is loopback only.

**Is the HTTP API on?** No. It is off by default and exists only in daemons built with the `http-api` feature. See [api.md](api.md).

## Whole-system mode and statistics

**What is whole-system mode?** One button on Home that sends all TCP traffic of the computer through Tor, answers DNS through Tor and blocks UDP and IPv6, without setting up each program. It runs 8 to 22 Tor identities ("lanes") and needs a small privileged helper. Experimental. [Guide](system-mode.md).

**What is the IP exposure protection?** A kill switch in the operating system's firewall, on by default: if Tor stops working your applications get no network instead of your real connection. It is measured from the real rules, survives crashes, and turning it off needs a confirmation. [Details](system-mode.md#ip-exposure-protection-explained).

**My internet is gone.** Probably the protection: Tor is unusable, or the daemon stopped while connected. Press **Restore network** (or `cirquora system restore`, which works without the daemon). [Recovery](system-mode.md#recovery-getting-the-network-back).

**Can I use it with C Tor?** With the protection on, a connect with C Tor is refused because its relay list is incomplete; use Arti or accept a weaker permit for one connect ([relay-allowlist.md](relay-allowlist.md)).

**Is it safe to use on macOS or Windows?** Not yet. Those backends compile and pass fixture tests but have never run on a real system.

**What does Statistics record?** Exit IPs your endpoints and lanes used, traffic per hour and exit, identity changes and probe results, locally. Never destinations, ports or client addresses. You can turn it off, shorten retention, export and clear it ([statistics.md](statistics.md)).

## Using it

**Why `socks5h` and not `socks5`?** `socks5h` sends the hostname to the proxy so DNS is resolved at the exit relay. See [rules that matter](using-with-other-software.md#rules-that-matter).

**Does UDP work?** No. Endpoints proxy TCP only (SOCKS5 CONNECT; no UDP ASSOCIATE or BIND). In whole-system mode UDP (QUIC, VoIP, games) is blocked and IPv6 is blocked by default.

**What happens when I close the window?** In **Desktop** run mode all endpoints stop. In **Background** mode a daemon keeps them running; Settings -> General has **Stop background service**. **Close to tray** (off by default) hides the window instead of quitting. See [run modes](user-guide.md#run-modes-desktop-and-background).

**Can I script it?** Yes: the [CLI](cli.md) (`--json` on every command), and optionally the [HTTP API](api.md).

## Platforms and updates

**Which platforms work?** macOS (Apple Silicon) is fully verified for the proxy pool. On Linux the daemon and CLI ran in containers (arm64 and emulated x86_64) and the desktop app started under Xvfb; there is no real-desktop test. Windows was cross-compiled and never run. Whole-system mode: Linux container lab only; the macOS and Windows backends have never run on a real system. Reports welcome, see [CONTRIBUTING.md](../CONTRIBUTING.md).

**How are updates delivered?** Today you rebuild from source; no release has been published. The desktop app contains a signed updater (Settings -> About -> Updates: **Check now**, automatic check, Stable or Beta channel) that never installs without your confirmation and verifies a signature against a key built into the app. It stays inactive until the first signed release (it then says "Updates are not available in this build"), so treat it as **coming with 1.0**. The daemon and CLI never check for updates. Details: [configuration](configuration.md#updates-desktop-app), [installing.md](installing.md), [changelog](../CHANGELOG.md).
