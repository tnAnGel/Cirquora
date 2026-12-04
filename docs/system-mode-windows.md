# Whole-system mode on Windows: backend design, verification status, acceptance checklist

Scope: `crates/cirquora-netd/src/windows.rs` and `src/windows/**`. Contract: `crates/cirquora-netd/BACKENDS.md`, [design notes](design-notes.md#whole-system-mode),
`docs/system-mode-threat-model.md`. **Nothing here has been run on Windows.** The first section says exactly what was and
was not verified; the last section is the checklist to run on a Windows 11 VM before the backend may be called supported.

## 1. Verification status (read this first)

| Item | Status | How |
|---|---|---|
| Pure planning layer (filter plan, route plan, GUID/SDDL constants, names, golden dry-run text) | **verified by running** (host unit tests) | `cargo test -p cirquora-netd` on macOS |
| Backend logic (order, idempotency, atomic replace, exact DNS restore, stateless restore, error paths, measurement rules `verify`/`status`) | **verified by running against an in-memory model** (`windows/fake.rs`), NOT against Windows | host unit tests |
| Session-file parser, Wintun pin logic | **verified by running** (synthetic fixtures) | host unit tests |
| FFI layer (`windows/ffi/*`: WFP, IP Helper, Wintun loader, SDDL, token) | **compile-verified only**: `cargo xwin clippy --all-targets -D warnings` and `build`/`test --no-run` for `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`, clean for the files owned here | cargo-xwin |
| Everything the FFI layer does at runtime (filters actually block, persist across reboot, LUID matching, ICMP/ND conditions, adapter creation, DNS restore, routes, signature check) | **UNVERIFIED. Verified by neither running nor emulation.** Only "reviewed by reasoning against the Microsoft documentation" | owner checklist, section 8 |
| Boot window before the Base Filtering Engine starts | **not implemented** (see 6) | |

C1 additions (service mode, data pipe, fail-closed boot, `OpCtx::record`): `cargo xwin clippy -p cirquora-netd --all-targets -- -D warnings` is CLEAN (no `-A` flags) and `cargo xwin test --no-run` links all test executables for both `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc` (the two earlier foreign findings are fixed). The data-pipe CHANNEL logic and its token/bounds are run on the host with in-memory streams; the named-pipe plumbing, the SCM service (`cirquora-netd.exe service run`) and Wintun are compile-verified only, NEVER run on Windows.

## 2. Architecture

```
NetBackend (contract)  ->  WindowsBackend (src/windows.rs; decisions, idempotency, order, dry-run text)
                                |  plan.rs   pure data: filter set, routes, DNS, names, GUIDs   (all hosts)
                                |  verify.rs pure measurement over snapshots                     (all hosts)
                                |  state.rs  session file (what prepare changed)                 (all hosts)
                                v
                            Native trait (native.rs)  -- the only seam to the OS
                                |-- NoNative   (non-Windows build: every call Unsupported)
                                |-- FakeNative (tests)
                                `-- ffi::RealNative (Windows only; all `unsafe`)
                                      wfp.rs    FwpmEngineOpen0, transactions, provider/sublayer/filter add, enumeration
                                      iphlp.rs  GetIfTable2, Get/CreateIpForwardEntry2, CreateUnicastIpAddressEntry,
                                                Set/GetIpInterfaceEntry, Get/SetInterfaceDnsSettings
                                      wintun.rs verified loader, adapter + ring-buffer session, packet I/O
```

No shell and no child processes: every effect is an API call. The contract's `OpCtx` only records commands. In dry-run the
backend calls `ctx.run` once per effect it would perform, using pseudo tools (`wfp`, `wintun`, `iphlp`, `state`), so the recorded log is the plan
(`cirquora-restore --dry-run --platform windows` prints it on any machine). In a real run nothing is executed as a command, so the report's `commands`
list is empty and the effects are summarised in `notes` (contract gap G2).

`unsafe`: only in `src/windows/ffi/**` (`#![allow(unsafe_code)]` in that module; the crate root `deny(unsafe_code)` on Windows applies everywhere else).
Each module starts with its safety model: RAII for the engine handle, transactions (abort on drop), engine-owned memory (`FwpmFreeMemory0`),
IP Helper tables (`FreeMibTable`), DNS settings, Wintun handles; values passed to the OS live in owned Vecs/Boxes that outlive the call.

## 3. Kill switch (WFP)

Fixed identifiers (never change them; `restore` finds objects by them):

* provider `{3760630E-14DD-41E3-9B86-4490690DA083}`, sublayer `{3A723FD7-E9F8-4DA0-B53B-104BBD1E17C6}` (weight `0xFFFF`),
  Wintun adapter GUID `{0ACCDABE-ED1F-4952-B6C7-57B9DE304AE5}`; every filter is named `cirquora:<group>:<layer>:<detail>`.
* Provider, sublayer and every filter carry the **persistent** flag: they live in the BFE configuration, survive the helper, the daemon, the app and reboot.
  The provider's `providerData` holds `{"v":1,"tun":"cirquora0","ipv6_route":false,"lan_exempt":true}` so `unblock`/`verify` need no state file.
* Layers: `ALE_AUTH_CONNECT_V4/V6` and `ALE_AUTH_RECV_ACCEPT_V4/V6`. Weights are the FWP_UINT8 filter weights inside our sublayer
  (higher is evaluated first, first match decides):

| w | group | action | match |
|---|---|---|---|
| 15 | loopback | permit | `FWPM_CONDITION_FLAGS` loopback, and remote 127.0.0.0/8 or ::1 (v4/v6, connect+recv) |
| 14 | link | permit | DHCPv4 UDP 68 -> **255.255.255.255**:67, DHCPv6 UDP 546 -> **ff02::1:2**:547 (remote address condition); ICMPv6 type 133-137 (ND) only when `ipv6 == Route` |
| 13 | relay | permit | connect: TCP, remote ip/32 (or /128), remote port, per relay (evaluated BEFORE the app permit) |
| 12 | own | permit | connect layers: `ALE_APP_ID` from `plan.identity.app_path` (`FwpmGetAppIdFromFileName0`). With `engine_egress = relays_only`: one filter per relay with app id AND tcp AND remote ip/port instead of the blanket app permit |
| 11 | tun | permit | connect+recv: `IP_LOCAL_INTERFACE` = adapter LUID. **Only in posture Armed**; v6 layers only when IPv6 is routed |
| 10 | dnsblock | BLOCK | connect: remote port 53 and 853, any protocol (above the LAN permit: a LAN router never gets a query; below the TUN permit: the in-tunnel resolver works) |
| 9 | lan | permit | connect+recv: remote in each `lan_ranges` entry (only when `lan_exempt`; v6 ranges skipped while IPv6 is blocked) |
| 8 | udpblock | BLOCK | all four layers: protocol UDP |
| 0 | blockall | BLOCK | all four layers, no condition |

* `arm_protection`: ONE transaction (`FwpmTransactionBegin0` ... `Commit0`): delete our old objects, add provider (+meta), sublayer, all filters.
  Application ids are resolved BEFORE the transaction opens (a missing file fails with nothing touched). A failure aborts the transaction (RAII), the previous rule set stays.
  Calling it again with an identical plan changes nothing (compared against the real enumeration, application id included) and reports `changed=false`.
* `block`/`unblock`: one transaction replacing only the `tun` group. `unblock` resolves the adapter LUID NOW (a Wintun LUID may differ after re-creation) and fails with `Order` if the adapter does not exist.
  `arm_protection` with `permit_tunnel=true` requires the adapter (LUID match) and otherwise fails with `Order` rather than pretending to be Armed.
* `update_relay_allowlist`: new exception routes first, then one transaction replacing the `relay` group, then obsolete exception routes removed (a relay that has a permit but no route, or the reverse, is never the unsafe case).
* `disarm`/`restore`: one transaction deleting every filter of the provider, then the sublayer and the provider. Stateless, tolerant of missing objects.
* Permits in our sublayer never override blocks of other sublayers (Windows Firewall, other vendors): intended, we only add restrictions.

### `verify` (measured, never inferred)

Reads the engine: opens it, enumerates ALL filters, keeps those whose provider key is ours, decodes their real conditions (v4/v6 masks, ports, protocol, app-id blob, LUID, ICMP range), and the adapter, address, route and DNS tables. Then:
`rules_present` (provider, sublayer, filters), `rules_active` (none disabled, default deny present), `default_deny` (block-all at all four layers, no conditions), `udp_blocked` (UDP block at all four),
`ipv6_blocked` (v6 block-all, no v6 tun/lan permit, policy Block), `posture` (Armed iff a tun permit exists whose LUID equals the CURRENT adapter LUID), `relay_rules`, `tun_up` (adapter up with the planned addresses),
`routes_ok` (both /1 halves on the TUN, on-link, every recorded exception route present), `dns_ok` (every up adapter with IPv4 resolves via `dns_server`).
`leaks`: a missing DNS block, non-persistent or disabled filter, any PERMIT whose conditions do not have the generated shape (including a LAN permit outside the private/link-local/multicast supersets, e.g. `0.0.0.0/0`, and a permit with no conditions),
a stale tun permit, a /1 route on another interface (another VPN), a resolver other than `dns_server`. `blocked_udp_packets` is `None` (the filter API has no packet counters; net events would be needed).

## 4. Tunnel: Wintun adapter, addresses, routes, DNS

* **Adapter**: created by the helper (SYSTEM) with `WintunCreateAdapter(name, "Cirquora", GUID {0ACCDABE...})`, name from the plan; only names starting with `cirquora` are ever created or removed (BACKENDS.md rule 5).
  A ring-buffer session (4 MiB) is started immediately: a Wintun interface is operationally up only while a session exists. Wintun ties the adapter to the creating handle: closing it (`teardown`) or the death of the helper process removes the adapter;
  the persistent kill switch stays (Blocking) and the next `prepare` creates the adapter again.
  An adapter that exists but is owned by another process cannot be removed through Wintun's handle API: `tun_create`/`tun_remove` then fail with an actionable error (stop the service).
* **Addresses/metric/MTU** (`iphlp.rs`): interface metric 5, automatic metric off, DAD transmits 0 (no tentative window), MTU from the plan, unicast address(es) via `CreateUnicastIpAddressEntry` (IPv6 address only for policy `Route`).
* **Routes** (IP Helper, active store only: gone at reboot by themselves): order = exception routes, then default halves (contract order TUN, addresses, exceptions, default, DNS).
  Exceptions: each relay /32 (/128 if routed) and each routed private LAN range via the ORIGINAL default gateway (lowest route+interface metric among up adapters, never the TUN). Default: `0.0.0.0/1` + `128.0.0.0/1` (+ `::/1`, `8000::/1` for `Route`) on-link on the TUN, metric 1.
  Link-local and multicast ranges are on-link already and never routed via a gateway. No gateway = `Backend` error (Tor's egress could loop into the TUN), the engine rolls back to Blocking.
  Windows has no per-process policy routing, hence host routes for relays. They are kept in sync by `update_relay_allowlist`.
* **DNS**: `SetInterfaceDnsSettings`/`GetInterfaceDnsSettings` (Windows 10 2004+/11). The ORIGINAL `NameServer` strings of every up IPv4 adapter are written to the session file BEFORE the first change (an empty string means automatic/DHCP and is restored as exactly that; a second `prepare` never overwrites a saved original with our own server). The TUN and all physical adapters then point at `dns_server`.
  IPv6 DNS settings are left alone: with policy Block everything v6 is dropped by the kill switch; with `Route` the operator must decide (see 6).
* **State** (`C:\ProgramData\Cirquora\netd`, created with the protected DACL `D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`): `windows-session.json` (what `prepare` changed, written before each class of change, atomic rename) and the contract's `tun.name` marker.
  An existing directory is left alone (the installer owns its ACL). A corrupt session file is an error, never silently ignored.
* **teardown**: DNS originals, then routes (recorded exceptions and every route on the adapter), then the adapter, then the session file; every step runs, errors are collected, and the session file is kept for a retry if anything failed. The kill switch is not touched.
* **restore** (stateless): DNS from the session file (if any), exception routes, routes on the adapter (found by its GUID, or by the name stored in the WFP provider), the adapter, the whole WFP provider, the session files. Errors are collected in the report, never abort; `already_clean` only when nothing existed and nothing failed.
  Without a session file the kill switch and the adapter are still removed; DNS overrides cannot be identified without it (reported by silence: `removed` simply lacks them; the operator must check `Get-DnsClientServerAddress`).

## 5. Wintun: where the DLL ships, how it is verified

* **Where**: `wintun.dll` next to `cirquora-netd.exe` (installed under `%ProgramFiles%\Cirquora\netd\`, writable only by SYSTEM/Administrators/TrustedInstaller; the installer sets the ACL). One DLL per architecture (amd64, arm64 builds), from the official release (https://www.wintun.net/), currently pinned to **0.14.1**.
* **Verification before load** (`ffi/wintun.rs`, `pin.rs`), in this order, all on one open handle:
  1. `symlink_metadata`: a plain file, at most 4 MiB, not a symlink.
  2. open with share mode `FILE_SHARE_READ` only: nobody can write, truncate, rename or delete the file between hashing and loading.
  3. SHA-256 of the bytes must equal the pin compiled into `pin.rs` for the target architecture. **The pin table is empty in this repository**: the backend therefore reports `can_tun=false` and refuses to create the adapter until the table is filled from the official DLLs (step in section 8). No environment-variable or config override exists.
  4. `WinVerifyTrust(WINTRUST_ACTION_GENERIC_VERIFY_V2)` accepts the Authenticode signature (no revocation or network retrieval: offline friendly; the exact bytes are already pinned by hash).
  5. `LoadLibraryExW` by absolute path with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`; every symbol is resolved with `GetProcAddress`; a missing export aborts. The pinned handle stays open for the process lifetime and the module is never unloaded.
* Why not the `wintun` crate: it loads a path with `LoadLibrary` and no verification; here the helper is SYSTEM.
* **Driver signing / installer implications**: per the Wintun project the driver is embedded in `wintun.dll` and installed when the first adapter is created, so no separate driver package is shipped (to be confirmed by item 7 of the checklist; driver signing/attestation status must be read from the official release and checked on Secure Boot machines). The installer must: ship the right DLL per architecture; ACL the install directory; install the service `cirquora-netd` with `start= auto` running as LocalSystem and `depend= BFE` (the persistent filters live in the Base Filtering Engine); create `C:\ProgramData\Cirquora\netd`; on uninstall run `cirquora-restore --yes` as a mandatory pre-step and refuse to finish on failure.
  Windows on Arm: the arm64 DLL is pinned separately (the pin table is keyed by architecture); whether Wintun needs an arm64 build of the helper is part of checklist item 0.

### 5b. Wintun pin procedure (once per Wintun release)

1. Download `wintun-<version>.zip` from https://www.wintun.net/ yourself and check the hash published there. Extract `amd64\wintun.dll` and `arm64\wintun.dll`; confirm the Authenticode signer is "WireGuard LLC".
2. For each DLL run `scripts/system/wintun-pin.sh <dll> [x86_64|aarch64]` (or `scripts\system\windows\wintun-pin.ps1 -Dll <dll>`). It checks the PE header (architecture), the size cap, prints the SHA-256 and the exact line to paste, changes nothing and needs no network.
3. Paste the lines into `WINTUN_PINS` in `crates/cirquora-netd/src/windows/pin.rs` (and update `WINTUN_VERSION`), rebuild. `wintun-pin.sh --check <dll> <arch>` exits 0 only when the DLL equals the compiled-in pin (use it as a release gate). Ship the same DLL with `wintun.dll.sha256`.
4. Until then the helper reports `can_tun=false` and never loads a DLL (verified by the unit tests: the shipped table refuses).

## 6. Known gaps and residuals (honest list)

* **G1 packet channel** -> DONE (C1, compile + host-fake only). `NetBackend::open_tun` returns the Wintun session's `TunPort` (`WindowsBackend::tun_port()`) as a `PacketPort`; the server announces it with `tun_handoff` (`transport: data_pipe`, pipe `\\.\pipe\cirquora-netd-data`, a 256-bit one-shot 30 s token) and serves `u16 LE length + raw IP packet` frames on a second pipe with the SAME DACL as the control pipe (`transport::windows::serve_data`). The first frame the client sends is the token; the server answers `OK`. Bounded: 256 packets queue towards the daemon and the NEWEST are dropped when it is slow (the Wintun ring is never stalled), the other direction applies backpressure; oversize/garbage frames end the session. Client: `NetdClient::tun_handoff()` -> `TunHandoff::into_pipe()` -> `PipeTun { read_packet, write_packet, mtu }` (same shape as the daemon's `TunDevice`; `cirquora-system` adds it next to `FdTun`). The channel logic (`datapipe.rs`) is generic over the stream and is tested on the host with in-memory streams and a loopback port (`datapipe::tests`, `tests/hardening.rs::handoff_over_the_data_pipe_end_to_end`); the real named-pipe plumbing and the Wintun session are compiled for both msvc targets and NEVER run.
* **G2** -> DONE: `OpCtx::record(kind, detail)`; the Windows backend records its WFP/Wintun/IP Helper effects in real runs too (`~ wfp ...`, `~ wintun ...`, `~ iphlp ...`). One site (`replace_group` inside the helper that re-asserts a single filter group) does not record yet.
* **G3** -> DONE: `backend_for_state(platform, dir)` / `WindowsBackend::with_default_native(dir)`; `cirquora-restore` now ALWAYS passes a state dir (explicit, else `netd.json`'s, else the default) to both the backend and the plan store.
* **G4** -> DONE: `lib.rs` is `#![deny(unsafe_code)]` crate-wide with `#[allow(unsafe_code)]` only on `transport::windows`, `windows::ffi`, `tunfd` (Linux TUNSETIFF) and `macos::utun_sys`.
* **SCM service** -> DONE (compile only): `cirquora-netd.exe service run [--config FILE]` (crate `windows-service` 0.8, `cfg(windows)`). Start order: StartPending -> config (a broken `netd.json` fails CLOSED: emergency filters installed) -> boot re-arm of the persisted plan (else the emergency default-deny) -> Running. A fail-closed boot ends the service with the service-specific exit code 4 (3 = refused state/downgrade, 5 = even the emergency filters failed) so `sc failure` actions retry it and nothing reports success. Stop/Shutdown cancels the helper only: the PERSISTENT WFP filters (owned by BFE) stay in place, nothing is removed. `install.ps1` registers `service run`, `depend= BFE`, `start= auto`, failure restart 2 s / 5 s / 30 s, `failureflag 1`. The fail-closed `--reapply-only` equivalent is the same console switch (`cirquora-netd.exe --reapply-only`, shared code with Linux/macOS) and the service start itself. NOT run on Windows; the SCM interplay (start timeouts, exit-code reporting, BFE ordering) is reasoned.
* **Wintun pin table**: still EMPTY on purpose. Procedure (section 5b below) and the build-time helpers `scripts/system/wintun-pin.sh` / `scripts/system/windows/wintun-pin.ps1`, which print the SHA-256 of a supplied DLL (and its PE architecture) in the exact line to paste.
* **Boot window (V14)**: persistent filters become active when the Base Filtering Engine starts, not at the first instant of boot. Boot-time filters (`FWPM_FILTER_FLAG_BOOTTIME`, a separate sublayer) would close that window; they are still NOT implemented because their interplay with persistent filters is not verifiable without a Windows VM. What C1 added is the ORDER: BFE (persistent filters) -> `cirquora-netd` service (`depend= BFE`, Automatic, not delayed) re-arms / emergency-blocks before it reports Running. Until boot-time filters are implemented and measured, the "first seconds of a boot" are outside protection.
* **Application id is a path**, not a hash or signature: anyone who can write the daemon's path (or replace the binary) gets the egress exemption. The helper enforces what the installer used to merely hope for: `NetdConfig::validate()` REFUSES to start (service start fails, exit 1, nothing served) when `ip_protection` is on and `engine_app_paths` is empty, and refuses any pinned engine path that is not under `C:\Program Files`, `C:\Program Files (x86)` or `C:\Windows` (the default DACLs there allow only SYSTEM / Administrators / TrustedInstaller to write; `C:\ProgramData` and every user profile are rejected), and `arm_protection`/`prepare`/boot re-arm compare the plan's `app_path` with that pin on every call. The path pin is a unit-tested rule (`config::tests::windows_engine_paths_must_be_protected`), NOT verified on Windows. A service-SID/user-id based exemption (`ALE_USER_ID`) is the stronger variant and is still **not implemented**: the engine must be an executable in a protected directory started by an unprivileged account/service; a process of the controller user cannot be pinned (the user-writable currentUser install of the desktop app is exactly what the validation rejects). the protected install location (the installer's elevation of a user-writable bundle) is FA2's area (installer scripts) and is not addressed here.
* **Hardening status, Windows (compile / unit / fake-native verified ONLY, never run):** the DNS block (weight 10 above the LAN permit 9, below the TUN permit 11) was already right and is now asserted in `tests/policy_checks.rs`; DHCP and relays-only egress as above; the protection-off token gate is protocol-level; on Windows the token is minted over the pipe by SYSTEM only (`PeerIdentity::Windows` SYSTEM SID), so `cirquora-netd.exe confirm` has to run as SYSTEM/elevated - the UAC-around-`confirm` integration is the installer/desktop shell's job and is not written; the fast liveness check is the generic `quick_posture` = `status` (WFP snapshot) once per second, the persistent filters live in the BFE and a foreign removal is healed by the same re-arm; `lan_scope = on_link` returns `Unsupported` (no connected-route measurement written). the restore state-dir check and TUN ownership are Linux-only mechanisms (state-dir markers, `ip tuntap`); the shared `cirquora-restore` validation applies, the Windows state dir ACL is `STATE_DIR_SDDL`.
* DHCP: the CONNECT-layer permits are bound to the limited-broadcast address / `ff02::1:2` (unicast renewals are not permitted, the client rebinds by broadcast); the inbound recv-layer permits still match only the local port. Whether the Windows DHCP client's own traffic is classified at ALE connect with that remote address (it normally bypasses ALE for the broadcast discover) is NOT verified: if the permit is unused nothing breaks, if the client needs another shape the DHCP lease would fail while protected - first thing to check in the VM checklist (item 3/5).
* ND/ICMPv6 permit uses the ICMP type carried in the local-port field of the ALE layers; ND may not be classified at ALE at all (then the permit is harmless and unused). Verify on a Route-policy VM.
* The TUN permit matches `IP_LOCAL_INTERFACE` (LUID) at the connect layer: documented as available; behaviour for traffic the stack source-selects through the TUN must be confirmed by the checklist.
* Hyper-V / WSL2 NAT, Internet Connection Sharing and bridged VMs bypass per-process ALE filters (threat model V16). Not handled.
* With `ipv6 == Route` the physical adapters' IPv6 DNS servers stay configured (queries to them are blocked by the DNS block). Link-local multicast name resolution (LLMNR/mDNS) is only blocked when `lan_exempt` is off.
* Other software that removes WFP objects by provider enumeration, or disables BFE, ends the protection; `verify` will show it, nothing re-arms until the next helper call (watchdog is the server's job).
* Server side (C1): the service runs as LocalSystem; the pipe DACL as specified; the periodic `status`/`verify` is the helper's reconcile loop (`reconcile_secs`, the installer writes 10): it re-arms a vanished kill switch in `Blocking` and re-runs `prepare` on drift. The daemon still has to pass the real engine path in `identity.app_path` (absolute, existing file, no `..`); `netd.json` can pin it (`engine_app_paths`; the installer does not know the daemon's path, so no pin is written by default).

## 7. Error mapping

`ERROR_ACCESS_DENIED`/`0x80070005` -> `Permission` (message: run elevated). BFE not running or unusable -> `Unsupported` from `capabilities`. Missing app file -> `Backend` ("application file not found"). Not elevated -> `capabilities` fails with `Permission`. Missing prerequisites for an operation (not armed, TUN absent) -> `Order`. Plan lacking `identity.app_path` or a foreign adapter name -> `Invalid`. Everything else -> `Backend{op, status}` with the hexadecimal Win32/FWP status. Not-found and already-exists statuses are treated as idempotent no-ops where the contract requires tolerance.

## 8. Acceptance checklist (Windows 11 VM; none of this has been run)

Use a disposable Windows 11 VM (x64 first, then Windows 11 on Arm), a snapshot before each phase, and a host-side capture of the VM's virtual NIC (Hyper-V: port mirroring or `pktmon` inside the VM; VMware/UTM: capture on the host bridge). Never run these on a work machine.

0. **Prepare**: build both target binaries; obtain `wintun-0.14.1.zip` from wintun.net yourself, check its published hash, extract `amd64\wintun.dll` and `arm64\wintun.dll`, compute SHA-256 of each, put them in `crates/cirquora-netd/src/windows/pin.rs` (`WINTUN_PINS`), rebuild. Install into `%ProgramFiles%\Cirquora\netd\` with the ACL of section 5.
1. **Dry-run parity**: `cirquora-restore --dry-run` (on the VM) prints the same plan as on macOS.
2. **Capabilities**: as a normal user: `Permission`. Elevated: `can_arm=true`; with the correct DLL `can_tun=true`; with a flipped byte in the DLL `can_tun=false` and the hash message; with a missing pin the "no pin" message.
3. **Arm (Blocking)**: `netsh wfp show filters file=f.xml`: provider/sublayer/filters present, all persistent, 4 block-all, names as in section 3. From the VM: `curl`/browser to the Internet fails; `ping 1.1.1.1` fails; loopback works; `ipconfig /renew` works; DHCP lease unaffected. Arm twice: `changed=false`, filter count constant, no gap in a continuous `ping -t` to the LAN gateway when `lan_exempt` is on.
4. **Persistence**: stop the service, kill it, reboot the VM: filters still present, Internet still blocked. Capture the first 60 s after boot and record when traffic first leaves (the boot window, G-boot).
5. **Leak suite** with the kill switch armed, tunnel absent: DNS to 8.8.8.8:53 and to the LAN router :53 (UDP and TCP), DoT :853, QUIC (UDP 443), NTP, `ping -6`, IPv6 literal fetch, mDNS/SSDP/NetBIOS with `lan_exempt` on and off, a second user and a service account (V17), a Hyper-V NAT guest/WSL2 (expected: gap). Capture shows zero packets from the VM except the permitted ones.
6. **Own-app exemption**: the daemon (the path in `identity.app_path`) reaches a relay on its ip:port; any other process does not; copy the daemon to another path: blocked; rename the original: blocked until the path matches.
7. **Prepare**: Wintun adapter `cirquora0` appears (Device Manager "Cirquora"), address, MTU, metric 5; `route print`: exception /32 routes via the real gateway, `0.0.0.0/1` and `128.0.0.0/1` on-link; `Get-DnsClientServerAddress`: every IPv4 adapter shows the in-tunnel resolver. Run `prepare` twice: `changed=false`.
8. **Unblock**: with the data channel wired (G1), a TCP connection from the VM reaches the Internet only through the TUN (capture: only relay ip:ports on the wire); DNS queries answered by the in-tunnel resolver; UDP and v6 still dropped.
9. **Confirm API facts**: tun permit works at the connect layer by LUID; recv layer behaviour; ICMPv6 ND with `Route`; `IcmpTypeRange` accepted by the engine (a rejection surfaces as an `FwpmFilterAdd0` error and a failed arm); weights behave as the table says (add a test block with a higher weight, expect it to win).
10. **Relay update**: replace the allowlist while connected: routes and permits change; the old relay stops working, the new one works, no gap for established relay connections.
11. **Teardown**: `block` then `teardown`: `Get-DnsClientServerAddress` equals the original, including adapters that were on DHCP (they must show automatic, check with `Get-DnsClient` / `ipconfig /all` "DHCP Enabled"); routes and the adapter are gone; the kill switch is untouched (Internet still blocked). Failure injection: make one adapter vanish mid-way, re-run `teardown`: converges.
12. **Disarm / restore**: `disarm` removes provider, sublayer and filters and the Internet returns. Re-arm, prepare, then kill the service (the adapter disappears with it, filters stay), then run `cirquora-restore --yes` with the service stopped: all removed, DNS back (session file present). Repeat with `windows-session.json` deleted: kill switch and adapter removed, DNS must be checked by hand. Run restore twice: `already_clean`.
13. **Crash/robustness**: kill the helper during `arm` (transaction: nothing or everything), during `prepare` (session file describes what was done; `restore` completes), power-cycle the VM while armed.
14. **Coexistence**: another VPN client (WireGuard/OpenVPN) adds /1 routes: `verify` reports `RouteBypass`; sleep/hibernate/resume; Wi-Fi <-> Ethernet switch (exception routes follow the new gateway only after the next `prepare`/`update_relay_allowlist`: record the observed behaviour).
15. **Uninstall**: the installer runs restore first; nothing of Cirquora remains (`netsh wfp show filters`, `Get-NetAdapter`, `route print`, `%ProgramData%\Cirquora`).

A platform is called supported only after items 3-5, 7-8 and 11-12 pass and the results are written into this document with the VM build number.
