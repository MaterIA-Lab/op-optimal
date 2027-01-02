// Some programs of once/ in C, also written directly in `main`: does clang's WebAssembly have the same problem?
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
static int64_t now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000LL + t.tv_nsec; }
static uint64_t bits(double x) { uint64_t u; memcpy(&u, &x, 8); return u; }
#define IS(name) __builtin_strcmp(KERNEL, name) == 0
#define DONE(f, x) t = now() - t; printf("%ld " f "\n", t, (int64_t)(x))
int main(int argc, char **argv) {
  (void)argc; (void)argv; int64_t t;
  if (IS("matmul")) {
    int n = 384; double *restrict a = malloc(n * n * 8), *restrict b = malloc(n * n * 8), *restrict c = malloc(n * n * 8);
    for (int i = 0; i < n * n; i++) { a[i] = (i % 7) * 0.25; b[i] = (i % 11) - 3.0; c[i] = 0; }
    t = now(); for (int i = 0; i < n; i++) for (int k = 0; k < n; k++) { double x = a[i * n + k]; for (int j = 0; j < n; j++) c[i * n + j] += x * b[k * n + j]; }
    DONE("%lu", bits(c[12345]));
  }
  if (IS("mandel")) {
    t = now(); int64_t total = 0;
    for (int py = 0; py < 400; py++) for (int px = 0; px < 600; px++) { double cx = px * 0.005 - 2.0, cy = py * 0.005 - 1.0, x = 0, y = 0; int k = 0; while (k < 200) { double xx = x * x, yy = y * y; if (xx + yy > 4.0) break; y = 2.0 * x * y + cy; x = xx - yy + cx; k++; } total += k; }
    DONE("%ld", total);
  }
  if (IS("mix")) {
    t = now(); uint32_t a = 1, b = 2, c = 3, d = 4, e = 5, f = 6, g = 7, h = 8;
    for (int i = 0; i < 3000000; i++) { uint32_t s1 = (e >> 6 | e << 26) ^ (e >> 11 | e << 21) ^ (e >> 25 | e << 7), t1 = h + s1 + ((e & f) ^ (~e & g)) + i, s0 = (a >> 2 | a << 30) ^ (a >> 13 | a << 19) ^ (a >> 22 | a << 10), t2 = s0 + ((a & b) ^ (a & c) ^ (b & c)); h = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2; }
    DONE("%lu", (uint64_t)(a ^ e));
  }
  if (IS("floyd")) {
    int n = 300; int32_t *d = malloc(n * n * 4); for (int i = 0; i < n; i++) for (int j = 0; j < n; j++) d[i * n + j] = (i * 7919 + j * 104729) % 1000 + 1;
    t = now(); for (int k = 0; k < n; k++) for (int i = 0; i < n; i++) { int32_t x = d[i * n + k]; for (int j = 0; j < n; j++) { int32_t y = x + d[k * n + j]; if (y < d[i * n + j]) d[i * n + j] = y; } }
    int64_t u = now() - t; uint64_t s = 0; for (int i = 0; i < n * n; i++) s = s * 31 + d[i]; printf("%ld %ld\n", u, (int64_t)s);
  }
  if (IS("jacobi")) {
    int n = 500; double *restrict a = malloc(n * n * 8), *restrict b = malloc(n * n * 8); for (int i = 0; i < n * n; i++) a[i] = (int64_t)i * 7919 % 1000;
    t = now(); for (int r = 0; r < 60; r++) { for (int i = 1; i < n - 1; i++) for (int j = 1; j < n - 1; j++) b[i * n + j] = 0.25 * (a[(i - 1) * n + j] + a[(i + 1) * n + j] + a[i * n + j - 1] + a[i * n + j + 1]); for (int i = 1; i < n - 1; i++) for (int j = 1; j < n - 1; j++) a[i * n + j] = b[i * n + j]; }
    DONE("%lu", bits(a[250 * n + 77]));
  }
  if (IS("lcs")) {
    int n = 5000; uint8_t *restrict x = malloc(n), *restrict y = malloc(n); int32_t *restrict row = malloc((n + 1) * 4); uint32_t z = 12345;
    for (int i = 0; i < n; i++) { z = z * 1664525 + 1013904223; x[i] = (z >> 24) & 7; z = z * 1664525 + 1013904223; y[i] = (z >> 24) & 7; }
    t = now(); for (int i = 0; i < n; i++) { int32_t diag = 0; uint8_t c = x[i]; for (int j = 0; j < n; j++) { int32_t up = row[j + 1], v = up > row[j] ? up : row[j]; if (y[j] == c) v = diag + 1; diag = up; row[j + 1] = v; } }
    DONE("%ld", row[n]);
  }
  return 0;
}
