/* clockmend C99 kernels. Yunus Emre Vurgun & Fable 5.2, MIT. */
#ifndef CLOCKMEND_CORE_H
#define CLOCKMEND_CORE_H
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif

enum { CM_OK = 0, CM_ERR_ARGUMENT = 1, CM_ERR_DATA = 2,
       CM_ERR_FLAT = 3, CM_ERR_NO_OVERLAP = 4, CM_ERR_NO_MATCH = 5,
       CM_ERR_CAPACITY = 6, CM_ERR_MEMORY = 7,
       /* The files match at many lags equally well: only a slow shared trend. */
       CM_ERR_NO_PEAK = 8 };

/* At and after start, use this segment. correction is added to the other
   clock, and drift is correction seconds per other-clock second. */
typedef struct { double start, origin, correction, drift; } cm_segment;
int cm_map_time(double time, const cm_segment *segments, size_t count, double *out);
/* Correlate x[i] with y[i + lag], omitting out-of-range pairs. */
int cm_correlation_lag(const double *x, const double *y, size_t n, int lag, double *out);
#ifdef __cplusplus
}
#endif
#endif
