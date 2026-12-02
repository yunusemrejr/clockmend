/* clockmend estimation API. Yunus Emre Vurgun & Fable 5.2, MIT. */
#ifndef CLOCKMEND_ML_H
#define CLOCKMEND_ML_H
#include <stddef.h>
#include "../core/clockmend_core.h"
#ifdef __cplusplus
extern "C" {
#endif

/* Capacities the caller must provide: windows per pair and mapping segments. */
enum { CM_MAX_WINDOWS = 24, CM_MAX_SEGMENTS = 8 };

/* Times are seconds; values and times have count elements and stay caller-owned. */
typedef struct { const char *name; const double *time; const double *value; size_t count; } cm_series;
typedef struct { size_t reference, other; } cm_pair;
/* time is the window centre on the reference clock; used is 0 for a window
   that contains a clock jump and therefore took no part in any fit. */
typedef struct { double time, offset, peak; int used; } cm_window;
/* offset and drift_per_day describe the pair in its first segment. */
typedef struct { size_t reference, other; double offset, drift_per_day, scatter, peak; } cm_pair_result;
typedef struct { double max_offset; double min_peak; double ambiguity_margin; } cm_options;
/* One stretch of constant drift between two clock jumps. Reference-clock
   times; offset is added to the other clock at start_reference. step is the
   change of that offset caused by the jump that begins the segment (0 for the
   first). The drift interval is reported even when it contains zero; the
   mapping then uses no drift. */
typedef struct {
    double start_reference, end_reference, offset, drift_per_day;
    double drift_low, drift_high, scatter, step;
    int drift_significant, timezone_like, step_timezone_like;
    size_t windows;
} cm_segment_info;
/* The headline fields describe the first segment, except has_jump, jump_time
   and jump_size, which describe the largest jump (time on the other clock). */
typedef struct {
    double origin, offset, drift_per_day, drift_low, drift_high, scatter, peak;
    double jump_time, jump_size; int has_jump, drift_significant, timezone_like, disagreement;
    size_t pair_count, window_count, segment_count, jump_count;
    cm_segment_info segment_info[CM_MAX_SEGMENTS];
} cm_result;
/* Default maximum correction 7200 s; minimum correlation 0.6. */
void cm_default_options(cm_options *out);
/* Explicit pairs override automatic pairing; same names take precedence.
   Buffers remain caller-owned; window_capacity must be at least
   CM_MAX_WINDOWS and segment_capacity at least CM_MAX_SEGMENTS. Outputs are
   valid only on CM_OK. */
int cm_estimate(const cm_series *reference, size_t reference_count,
                const cm_series *other, size_t other_count,
                const cm_pair *pairs, size_t pair_count, const cm_options *options,
                cm_pair_result *pair_output, size_t pair_capacity,
                cm_window *windows, size_t window_capacity,
                cm_segment *segments, size_t segment_capacity, cm_result *result);
#ifdef __cplusplus
}
#endif
#endif
