// The three stages of pipeline.opt in C, written the same way: whole arrays between them (by default) or, with -DJOINED, by hand in one loop.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#define R restrict
typedef uint8_t u8; typedef int64_t I;
static inline int clip(int v) { return v < 0 ? 0 : v > 255 ? 255 : v; }
static inline void row_x(I w, const u8 *R s, u8 *R d) { for (I x = 2; x < w - 2; x++) d[x] = (u8)((s[x - 2] + s[x + 2] + 4 * (s[x - 1] + s[x + 1]) + 6 * s[x] + 8) >> 4); }
static inline void row_y(I w, const u8 *R a, const u8 *R b, const u8 *R c, const u8 *R d, const u8 *R e, u8 *R o) { for (I x = 2; x < w - 2; x++) o[x] = (u8)((a[x] + e[x] + 4 * (b[x] + d[x]) + 6 * c[x] + 8) >> 4); }
static inline void row_s(I w, const u8 *R s, const u8 *R b, u8 *R d) { for (I x = 2; x < w - 2; x++) d[x] = (u8)clip(2 * s[x] - b[x]); }
__attribute__((noinline)) static void kernel(I w, I h, const u8 *R src, u8 *R dst) {
#ifdef JOINED
  u8 *t = calloc(8 * w, 1), *b = calloc(w, 1);
#define T(y) (t + ((y) & 7) * w)
  for (I v = 0; v < h; v++) { row_x(w, src + v * w, T(v)); I y = v - 2; if (y >= 2) { row_y(w, T(y - 2), T(y - 1), T(y), T(y + 1), T(y + 2), b); row_s(w, src + y * w, b, dst + y * w); } }
#else
  u8 *t = calloc(w * h, 1), *b = calloc(w * h, 1);
  for (I y = 0; y < h; y++) row_x(w, src + y * w, t + y * w);
  for (I y = 2; y < h - 2; y++) row_y(w, t + (y - 2) * w, t + (y - 1) * w, t + y * w, t + (y + 1) * w, t + (y + 2) * w, b + y * w);
  for (I y = 2; y < h - 2; y++) row_s(w, src + y * w, b + y * w, dst + y * w);
#endif
  free(t); free(b);
}
static I now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000LL + t.tv_nsec; }
int main(void) {
  I w = 1920, h = 1080, best = INT64_MAX, sum = 0; u8 *s = calloc(w * h, 1), *d = calloc(w * h, 1); uint32_t z = 12345;
  for (I i = 0; i < w * h; i++) { z = z * 1664525 + 1013904223; s[i] = z >> 24; }
  for (int r = 0; r < 20; r++) { I t = now(); kernel(w, h, s, d); t = now() - t; if (t < best) best = t; }
  for (I i = 0; i < w * h; i++) sum = (I)((uint64_t)sum * 31 + d[i]);
  printf("%lld %lld\n", (long long)best, (long long)sum);
}
