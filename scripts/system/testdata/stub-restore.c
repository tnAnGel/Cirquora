/* TEST STUB of cirquora-restore: removes the nft table and the persisted plan. Fails when /tmp/cq-fail-restore exists. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int argc, char **argv) {
  int dry = 0;
  for (int i = 1; i < argc; i++) if (!strcmp(argv[i], "--dry-run")) dry = 1;
  if (dry) { puts("DRY RUN: + nft delete table inet cirquora"); return 0; }
  if (access("/tmp/cq-fail-restore", F_OK) == 0) { fputs("ERROR: simulated restore failure\n", stderr); return 1; }
  system("nft list table inet cirquora >/dev/null 2>&1 && nft delete table inet cirquora && echo removed table");
  system("rm -f /var/lib/cirquora-netd/protection.json");
  puts("restore done");
  return 0;
}
