/* Runs a command and appends its peak resident memory in KiB to stdout. Linux keeps a
   process's high-water mark across fork and exec, so the parent has to be tiny. */
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
int main(int argc, char **argv) {
  if (argc < 2) return 2;
  pid_t p = fork();
  if (p == 0) { execvp(argv[1], argv + 1); _exit(127); }
  int st; struct rusage u;
  if (p < 0 || wait4(p, &st, 0, &u) < 0 || !WIFEXITED(st) || WEXITSTATUS(st)) return 1;
  printf("%ld\n", u.ru_maxrss);
  return 0;
}
