// The few functions of the C library that ref.c uses, for WebAssembly without a C library.
// Only setup and output go through here; the timed kernels call none of it.
#pragma once
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#define WASI(n) __attribute__((import_module("wasi_snapshot_preview1"), import_name(#n)))
WASI(fd_write) int fd_write(int, const void *, int, int *);
WASI(clock_time_get) int clock_time_get(int, int64_t, int64_t *);
WASI(proc_exit) _Noreturn void proc_exit(int);
struct timespec { int64_t tv_sec, tv_nsec; };
#define CLOCK_MONOTONIC 1
static inline int clock_gettime(int c, struct timespec *t) { int64_t n; clock_time_get(c, 1, &n); t->tv_sec = n / 1000000000; t->tv_nsec = n % 1000000000; return 0; }
extern char __heap_base; static char *heap = &__heap_base;
// Memory of WebAssembly starts as zeros and nothing is freed.
static inline void *malloc(size_t n) { char *p = (char *)(((uintptr_t)heap + 31) & ~31u); heap = p + n; while ((uintptr_t)heap > __builtin_wasm_memory_size(0) * 65536) if (__builtin_wasm_memory_grow(0, 64) == (size_t)-1) __builtin_trap(); return p; }
static inline void *calloc(size_t n, size_t m) { return malloc(n * m); }
static inline int strcmp(const char *a, const char *b) { while (*a && *a == *b) a++, b++; return *a - *b; }
void *memcpy(void *d, const void *s, size_t n) { return __builtin_memcpy(d, s, n); }
void *memset(void *d, int c, size_t n) { return __builtin_memset(d, c, n); }
// Only "%ld" and "%lu", both of 64 bits.
static void printf(const char *f, ...) {
  char o[99]; int k = 0; va_list a; va_start(a, f);
  for (; *f; f++) {
    if (*f != '%') { o[k++] = *f; continue; }
    f += 2; int64_t v = va_arg(a, int64_t); uint64_t u = v; if (*f == 'd' && v < 0) { o[k++] = '-'; u = -u; }
    char d[20]; int n = 0; do d[n++] = '0' + u % 10; while (u /= 10); while (n) o[k++] = d[--n];
  }
  struct { char *p; int n; } io = {o, k}; int w; fd_write(1, &io, 1, &w);
}
// The cube root of a small prime, times 2^32, rounded down: what cbrtl gives on x86.
static uint32_t cube_root(int p) { uint64_t r = 0; for (int s = 35; s >= 0; s--) { uint64_t t = r | 1ull << s; double x = t / 4294967296.0; if (x * x * x <= p) r = t; } return (uint32_t)r; }
#define ROOT cube_root
int main(int, char **);
__attribute__((export_name("_start"))) void _start(void) { char *v[] = {"", KERNEL}; main(2, v); proc_exit(0); }
