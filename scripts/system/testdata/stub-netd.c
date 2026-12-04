/* TEST STUB of cirquora-netd (real ELF, so the update preflight accepts it). NOT the real helper: it only
   exercises the install/unit/update/uninstall machinery. --reapply-only: if the state file exists, install the
   kill-switch table (default drop output hook) like the real helper will. Otherwise: run until SIGTERM. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <signal.h>
#ifndef VER
#define VER "1"
#endif
static const char *RULES =
  "nft -f - <<'R'\n"
  "table inet cirquora\n"
  "delete table inet cirquora\n"
  "table inet cirquora {\n"
  "  chain out {\n"
  "    type filter hook output priority 0; policy drop;\n"
  "    oif lo accept\n"
  "    meta skuid cirquora-tor accept\n"
  "  }\n"
  "}\n"
  "R\n";
static void term(int s) { (void)s; _exit(0); }
int main(int argc, char **argv) {
  int reapply = 0, dry = 0;
  for (int i = 1; i < argc; i++) {
    if (!strcmp(argv[i], "--reapply-only")) reapply = 1;
    if (!strcmp(argv[i], "--dry-run")) dry = 1;
    if (!strcmp(argv[i], "--check-state")) { printf("stub: state ok\n"); return 0; }
  }
  if (reapply) {
    if (dry) return 0;
    /* like the real helper: FAIL CLOSED = non-zero exit when the re-arm failed */
    if (access("/var/lib/cirquora-netd/protection.json", F_OK) == 0) { int r = system(RULES); if (r) { fprintf(stderr, "re-arm of persisted protection failed: nft rc=%d\n", r); return 4; } }
    return 0;
  }
  signal(SIGTERM, term);
  fprintf(stderr, "stub cirquora-netd v" VER " running\n");
  for (;;) pause();
}
