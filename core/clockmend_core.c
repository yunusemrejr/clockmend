/* Allocation-free mapping and correlation kernels. */
#include "clockmend_core.h"
#include <math.h>
#include <stdint.h>

int cm_map_time(double time, const cm_segment *s, size_t n, double *out) {
    size_t i, selected = 0;
    double result;
    if (!s || !out || !n || !isfinite(time)) return CM_ERR_ARGUMENT;
    for (i = 0; i < n; ++i) {
        if (!isfinite(s[i].start) || !isfinite(s[i].origin) ||
            !isfinite(s[i].correction) || !isfinite(s[i].drift) ||
            s[i].drift <= -1.0 || (i && s[i].start <= s[i-1].start))
            return CM_ERR_ARGUMENT;
        if (time >= s[i].start) selected = i;
    }
    result = time + s[selected].correction + s[selected].drift * (time - s[selected].origin);
    if (!isfinite(result)) return CM_ERR_DATA;
    *out = result;
    return CM_OK;
}

int cm_correlation_lag(const double *x, const double *y, size_t n, int lag, double *out) {
    size_t i, startx = 0, starty = 0, m, k;
    double mx = 0, my = 0, vx = 0, vy = 0, cov = 0;
    int64_t l = lag;
    if (!x || !y || !out) return CM_ERR_ARGUMENT;
    if (l < 0) startx = (size_t)(-l); else starty = (size_t)l;
    if (startx >= n || starty >= n) return CM_ERR_NO_OVERLAP;
    m = n - (startx > starty ? startx : starty);
    if (m < 2) return CM_ERR_DATA;
    for (i = 0; i < m; ++i) {
        double a = x[startx+i], b = y[starty+i], dx, dy;
        if (!isfinite(a) || !isfinite(b)) return CM_ERR_DATA;
        k = i + 1; dx = a - mx; dy = b - my;
        mx += dx / (double)k; my += dy / (double)k;
        vx += dx * (a - mx); vy += dy * (b - my); cov += dx * (b - my);
    }
    if (!(vx > 0) || !(vy > 0) || !isfinite(vx) || !isfinite(vy) || !isfinite(cov)) return CM_ERR_FLAT;
    *out = fmax(-1.0, fmin(1.0, cov / sqrt(vx) / sqrt(vy)));
    return CM_OK;
}
