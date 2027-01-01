// Three ways to do work behind a rare condition, by hand. ns per 1,000 elements.
#include <immintrin.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <math.h>
#include <time.h>
#define NI __attribute__((noipa))
#define NV __attribute__((noipa, optimize("no-tree-vectorize")))
enum { N = 1000 };
static int32_t a[N], b[N], d[N]; static double fa[N], fb[N], fd[N];
static int64_t now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000LL + t.tv_nsec; }
#define WORK(x) ({ int32_t x_ = x; int32_t y = (x_ * 31u + 7u) ^ (x_ >> 3); int32_t z = (y * 17u + x_) ^ (y >> 5); int32_t w = (z * 13u + y) ^ (z >> 7); int32_t v = (w * 11u + z) ^ (w >> 2); (int32_t)((v * 7u + w) ^ (v >> 9)); })
#define K(c) _mm256_set1_epi32(c)
#define M(x, c) _mm256_mullo_epi32(x, K(c))
#define A(x, y) _mm256_add_epi32(x, y)
#define XS(x, y, s) _mm256_xor_si256(x, _mm256_srai_epi32(y, s))
static inline __m256i work(__m256i x) { __m256i y = XS(A(M(x, 31), K(7)), x, 3), z = XS(A(M(y, 17), x), y, 5), w = XS(A(M(z, 13), y), z, 7), v = XS(A(M(w, 11), z), w, 2); return XS(A(M(v, 7), w), v, 9); }
NV void i_scalar(int k) { for (int i = 0; i < N; i++) if (a[i] < k) d[i] = WORK(b[i]); }
NI void i_all(int k) { for (int i = 0; i < N; i += 8) { __m256i m = _mm256_cmpgt_epi32(K(k), _mm256_loadu_si256((void *)&a[i])); _mm256_storeu_si256((void *)&d[i], _mm256_blendv_epi8(_mm256_loadu_si256((void *)&d[i]), work(_mm256_loadu_si256((void *)&b[i])), m)); } }
NI void i_test(int k) { for (int i = 0; i < N; i += 8) { __m256i m = _mm256_cmpgt_epi32(K(k), _mm256_loadu_si256((void *)&a[i])); if (_mm256_testz_si256(m, m)) continue; _mm256_storeu_si256((void *)&d[i], _mm256_blendv_epi8(_mm256_loadu_si256((void *)&d[i]), work(_mm256_loadu_si256((void *)&b[i])), m)); } }
NV void i_scan(int k) { for (int i = 0; i < N; i += 8) { __m256i m = _mm256_cmpgt_epi32(K(k), _mm256_loadu_si256((void *)&a[i])); if (_mm256_testz_si256(m, m)) continue; for (int j = i; j < i + 8; j++) if (a[j] < k) d[j] = WORK(b[j]); } }
NV void i_bits(int k) { for (int i = 0; i < N; i += 8) { __m256i m = _mm256_cmpgt_epi32(K(k), _mm256_loadu_si256((void *)&a[i])); for (unsigned q = _mm256_movemask_ps(_mm256_castsi256_ps(m)); q; q &= q - 1) { int j = i + __builtin_ctz(q); d[j] = WORK(b[j]); } } }
#define FW(b) ({ double x = sqrt(b + 1.0), y = sqrt(x / (b + 2.0)); sqrt(y / (x + 3.0)); })
static inline __m256d fwork(__m256d b) { __m256d x = _mm256_sqrt_pd(b + 1.0), y = _mm256_sqrt_pd(x / (b + 2.0)); return _mm256_sqrt_pd(y / (x + 3.0)); }
NV void f_scalar(int k) { for (int i = 0; i < N; i++) if (fa[i] < k) fd[i] = FW(fb[i]); }
#define FM __m256d m = _mm256_cmp_pd(_mm256_loadu_pd(&fa[i]), _mm256_set1_pd(k), _CMP_LT_OQ);
#define FS _mm256_storeu_pd(&fd[i], _mm256_blendv_pd(_mm256_loadu_pd(&fd[i]), fwork(_mm256_loadu_pd(&fb[i])), m));
NI void f_all(int k) { for (int i = 0; i < N; i += 4) { FM FS } }
NI void f_test(int k) { for (int i = 0; i < N; i += 4) { FM if (_mm256_testz_si256((__m256i)m, (__m256i)m)) continue; FS } }
NV void f_scan(int k) { for (int i = 0; i < N; i += 4) { FM if (_mm256_testz_si256((__m256i)m, (__m256i)m)) continue; for (int j = i; j < i + 4; j++) if (fa[j] < k) fd[j] = FW(fb[j]); } }
NV void f_bits(int k) { for (int i = 0; i < N; i += 4) { FM for (unsigned q = _mm256_movemask_pd(m); q; q &= q - 1) { int j = i + __builtin_ctz(q); fd[j] = FW(fb[j]); } } }
int main(void) {
  uint64_t x = 88172645463325252ull; void (*fs[])(int) = { i_scalar, i_all, i_test, i_scan, i_bits, f_scalar, f_all, f_test, f_scan, f_bits }; int pc[] = { 0, 1, 3, 5, 10, 20, 30, 50, 70, 90, 100 };
  for (int z = 0; z < N; z++) { x ^= x << 13; x ^= x >> 7; x ^= x << 17; fa[z] = a[z] = x % 100; fb[z] = b[z] = (x >> 32) % 100; }
  printf("%4s", "%"); for (int f = 0; f < 10; f++) printf(" %8s", (char *[]){ "i_scalar", "i_all", "i_test", "i_scan", "i_bits", "f_scalar", "f_all", "f_test", "f_scan", "f_bits" }[f]); puts("");
  for (int p = 0; p < 11; p++) { printf("%4d", pc[p]); for (int f = 0; f < 10; f++) { int64_t best = INT64_MAX; for (int r = 0; r < 200; r++) { int64_t t = now(); for (int q = 0; q < 30; q++) fs[f](pc[p]); t = now() - t; if (t < best) best = t; } printf(" %8.0f", best / 30.0); } puts(""); }
}
