# Security policy

## Supported versions

Cirquora is in beta. Security fixes go into the latest `0.9.x` release; older releases are not patched.

| Version | Supported |
|---|---|
| latest `0.9.x` | Yes |
| older | No |

## Reporting a vulnerability

Please **do not** open a public issue for security problems.

Report it privately, either way:

- GitHub: **Security** tab of the repository, then **Report a vulnerability**.
- Email: darkzeit00@gmail.com

Include the affected version, what an attacker can do, and steps to reproduce (a proof of concept helps). You will get an answer within a few days. Fixes are released first, details are published afterwards, and you are credited if you want to be.

## What counts

Cirquora is a desktop app plus a background daemon, and the optional whole-system mode installs a small privileged helper (`cirquora-netd`) that changes firewall rules, routes and DNS. The most interesting reports are about:

- the helper or the service accounts: privilege escalation, a way for an unprivileged process to change or remove the firewall rules;
- the kill switch: any way for traffic to leave the machine outside Tor while IP exposure protection is on;
- the local control interfaces (IPC socket, optional HTTP API) and the proxy listeners: authentication bypass, access from other users or other machines;
- secret handling and the update and release pipeline.

Out of scope: bugs in Tor, Arti, C Tor or the operating system (report those to their projects), attacks that already need a compromised account on the same machine, and the documented limits of the product (applications that ignore their proxy setting in proxy-pool mode, browser fingerprints, UDP). See [docs/security.md](docs/security.md) and [docs/system-mode.md](docs/system-mode.md#limits-what-it-does-not-protect).
