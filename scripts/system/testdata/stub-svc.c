/* TEST STUB of cirquora-gateway / cirquora-daemon (real ELF): runs until SIGTERM and logs its effective uid, so the
   container test can prove WHICH account the units run the services as. NOT the real binaries. */
#include <stdio.h>
#include <signal.h>
#include <string.h>
#include <unistd.h>
static void term(int s) { (void)s; _exit(0); }
int main(int argc, char **argv) {
  for (int i = 1; i < argc; i++) if (!strcmp(argv[i], "--check")) { printf("stub ok\n"); return 0; }
  signal(SIGTERM, term);
  fprintf(stderr, "stub %s running as uid=%d gid=%d\n", argv[0], (int)geteuid(), (int)getegid());
  for (;;) pause();
}
