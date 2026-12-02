#include "clockmend_ml.h"
#include <algorithm>
#include <cctype>
#include <cmath>
#include <limits>
#include <new>
#include <utility>
#include <vector>

namespace {
/* Minimum separation avoids retaining similarly plausible automatic pairings. */
constexpr double kAmbiguityMargin = 0.05;
/* A local search remains affordable while accommodating moderate drift. */
constexpr double kLocalRadiusSeconds = 120.0;
constexpr double kLocalRadiusFraction = 0.001;
/* Require a jump larger than both timing noise and a two-second floor. */
constexpr double kJumpFloorSeconds = 2.0;
constexpr double kJumpScatterFactor = 4.0;
/* Bound work per correlation and sample-rate estimate. */
constexpr size_t kMaxSamples = 4096;
/* The first pass of a wide search scans at most this many lags, so a window
   searched over the whole permitted range stays affordable. */
constexpr double kMaxFirstPassLags = 1024.0;
/* A correlation with too few intervals is unreliable. */
constexpr double kMinCorrelationIntervals = 16.0;
/* Differences are taken over at least this many steps of the slower file: over
   a shorter span a coarsely sampled file only repeats its interpolation. */
constexpr double kDifferenceSamples = 4.0;
/* Refine lags at four times the previous resolution. */
constexpr double kResolutionFactor = 4.0;
/* Twenty thirds-steps narrow the peak far below a sample step. */
constexpr int kRefinementIterations = 20;
/* The normal approximation provides a 95% slope interval. */
constexpr double kNormal95 = 1.96;
/* Scale median absolute deviation to normal-distribution scatter. */
constexpr double kMadScale = 1.4826;
/* Windows per pair: 24 lets a jump sit three windows from either end of the
   record even at 20 % or 83 % of its length, and lets eight segments of
   three windows each exist. */
constexpr size_t kMaxWindows = CM_MAX_WINDOWS;
/* A window must hold this many intervals of the slower sampling step. */
constexpr double kWindowIntervals = 32.0;
/* A slope and its interval need three windows; no jump is accepted within the
   first or last three windows of a stretch. */
constexpr size_t kMinSideWindows = 3;
/* Eight stretches of three windows fill the 24 windows. */
constexpr size_t kMaxSegments = CM_MAX_SEGMENTS;
/* Passes that re-fit both sides of a jump with the windows next to it left
   out, then place the jump again. */
constexpr int kSplitPasses = 2;
/* Candidate jump times scanned per pass, between the two windows that may hold it. */
constexpr size_t kSplitGrid = 32;
/* Clean windows on each side of a jump that the split search compares. */
constexpr double kSplitContextWindows = 2.0;
/* Convert between seconds per second and seconds per day. */
constexpr double kSecondsPerDay = 86400.0;
/* Search two hours by default, and require a convincing match. */
constexpr double kDefaultMaxOffset = 7200.0;
constexpr double kDefaultMinPeak = 0.6;
/* Half-hour zones are flagged within a two-second tolerance. */
constexpr double kTimezoneStep = 1800.0;
constexpr double kTimezoneTolerance = 2.0;
/* Sentinel lies outside the valid correlation range. */
constexpr double kInvalidCorrelation = -2.0;
/* A real match stands this far above the typical correlation at other lags;
   a slow trend shared by two files lifts every lag alike. */
constexpr double kMinDistinctness = 0.3;
/* Lags sampled across the permitted range to measure that typical level, as
   an upper quartile so that a broad shared structure shows up. */
constexpr size_t kBaselineLags = 129;
constexpr double kBaselineQuantile = 0.75;
/* Lags closer than this many sample steps to the peak are not far from it. */
constexpr double kExclusionSamples = 4.0;
/* With fewer usable lags the level cannot be judged and the peak is accepted. */
constexpr size_t kMinBaselineLags = 8;
/* Pairs agreeing within one second agree for every practical purpose. */
constexpr double kDisagreementFloorSeconds = 1.0;
/* Two plateau values closer than this count as equal. */
constexpr double kTieTolerance = 1e-12;

struct Peak { double offset = 0, corr = kInvalidCorrelation; };
/* A line offset(t) = intercept + slope * (t - origin) on the reference clock. */
struct Fit {
    double origin = 0, intercept = 0, slope = 0, low = 0, high = 0, scatter = 0;
    size_t count = 0;
    bool significant = false;
};
struct Point { double time, offset; };
struct Window { double lo, hi, offset, peak; };
struct PairData { size_t reference, other; double lo, hi, peak; std::vector<Window> windows; };
struct Split { size_t index = 0; double ratio = 0; };

double line(const Fit &f, double t) { return f.intercept + f.slope * (t - f.origin); }
/* Offset slope per reference second to drift per other-clock second. */
double other_rate(double slope) { return slope / (1.0 - slope); }

bool valid(const cm_series &s) {
    if (!s.time || !s.value || s.count < 2) return false;
    for (size_t i = 0; i < s.count; ++i)
        if (!std::isfinite(s.time[i]) || !std::isfinite(s.value[i]) ||
            (i && !(s.time[i] > s.time[i - 1]))) return false;
    return true;
}
bool same_name(const char *a, const char *b) {
    if (!a || !b) return false;
    while (*a && *b) {
        if (std::tolower(static_cast<unsigned char>(*a)) != std::tolower(static_cast<unsigned char>(*b))) return false;
        ++a; ++b;
    }
    return *a == 0 && *b == 0;
}
double median(std::vector<double> v) {
    if (v.empty()) return 0;
    std::sort(v.begin(), v.end());
    size_t n = v.size();
    return n % 2 ? v[n / 2] : (v[n / 2 - 1] + v[n / 2]) * 0.5;
}
/* interp for ascending query times: starts from the previous position. */
class Cursor {
public:
    explicit Cursor(const cm_series &s) : s_(s) {}
    double at(double t) {
        const double *begin = s_.time, *end = s_.time + s_.count;
        if (t <= begin[0]) return s_.value[0];
        if (t >= end[-1]) return s_.value[s_.count - 1];
        const double *p = begin + i_;
        if (!(i_ > 0 && p[-1] < t && t <= *p)) {
            if (t > *p) { p = (p + 4 < end && p[4] >= t) ? std::lower_bound(p, p + 5, t) : std::lower_bound(p, end, t); }
            else p = std::lower_bound(begin, p + 1, t);
            i_ = static_cast<size_t>(p - begin);
        }
        double f = (t - p[-1]) / (p[0] - p[-1]);
        return s_.value[i_ - 1] + f * (s_.value[i_] - s_.value[i_ - 1]);
    }
private:
    const cm_series &s_;
    size_t i_ = 1;
};
double sample_step(const cm_series &s) {
    std::vector<double> d;
    const size_t stride = std::max<size_t>(1, (s.count - 1) / kMaxSamples);
    for (size_t i = 1; i < s.count; i += stride) d.push_back(s.time[i] - s.time[i - 1]);
    return median(d);
}

/* Correlation of first differences of a(t) and b(t - offset_at(t)) over
   [lo, hi] on a grid of about step seconds. First differences remove the level. */
template <class OffsetAt>
double correlation_along(const cm_series &a, const cm_series &b, double lo, double hi, double step, OffsetAt offset_at) {
    lo = std::max(lo, std::max(a.time[0], b.time[0] + offset_at(lo)));
    hi = std::min(hi, std::min(a.time[a.count - 1], b.time[b.count - 1] + offset_at(hi)));
    if (!(hi - lo >= step * kMinCorrelationIntervals)) return kInvalidCorrelation;
    size_t n = static_cast<size_t>(std::min(static_cast<double>(kMaxSamples), std::floor((hi - lo) / step)));
    double actual = (hi - lo) / static_cast<double>(n);
    Cursor ca(a), cb(b);
    double ax = ca.at(lo), bx = cb.at(lo - offset_at(lo)), mx = 0, my = 0, vx = 0, vy = 0, c = 0;
    for (size_t i = 1; i <= n; ++i) {
        double t = lo + actual * static_cast<double>(i);
        double an = ca.at(t), bn = cb.at(t - offset_at(t)), x = an - ax, y = bn - bx;
        ax = an; bx = bn;
        double dx = x - mx, dy = y - my;
        mx += dx / static_cast<double>(i); my += dy / static_cast<double>(i);
        vx += dx * (x - mx); vy += dy * (y - my); c += dx * (y - my);
    }
    if (!(vx > 0) || !(vy > 0) || !std::isfinite(vx) || !std::isfinite(vy) || !std::isfinite(c)) return kInvalidCorrelation;
    return std::max(-1.0, std::min(1.0, c / std::sqrt(vx) / std::sqrt(vy)));
}
/* Positive offset is added to the other clock. */
double correlation(const cm_series &a, const cm_series &b, double offset, double lo, double hi, double step) {
    return correlation_along(a, b, lo, hi, step, [offset](double) { return offset; });
}

/* First pass of a search: both files resampled once to a grid of g seconds, so
   each lag is a shift of that grid and costs one pass over at most 4096
   products. Lags are left + m * g. */
Peak coarse_scan(const cm_series &a, const cm_series &b, double lo, double hi, double left, double right, double g) {
    Peak best;
    const size_t lags = static_cast<size_t>(std::floor((right - left) / g)) + 1;
    const double cells = std::min(static_cast<double>(kMaxSamples), std::floor((hi - lo) / g));
    if (!(cells >= kMinCorrelationIntervals)) return best;
    const size_t n = static_cast<size_t>(cells);
    /* da[i] is the change of a over cell i; db[k + lags - 1] the change of b over cell k. */
    const double nan = std::numeric_limits<double>::quiet_NaN();
    std::vector<double> da(n + 1, nan), db(n + lags, nan);
    Cursor ca(a), cb(b);
    double previous = nan;
    for (size_t i = 0; i <= n; ++i) {
        double t = lo + g * static_cast<double>(i);
        double v = (t >= a.time[0] && t <= a.time[a.count - 1]) ? ca.at(t) : nan;
        da[i] = v - previous; previous = v;
    }
    previous = nan;
    for (size_t j = 0; j < n + lags; ++j) {
        double t = (lo - left) + g * (static_cast<double>(j) - static_cast<double>(lags - 1));
        double v = (t >= b.time[0] && t <= b.time[b.count - 1]) ? cb.at(t) : nan;
        db[j] = v - previous; previous = v;
    }
    double ka = 0, kb = 0; size_t na = 0, nb = 0;
    for (double v : da) if (std::isfinite(v)) { ka += v; ++na; }
    for (double v : db) if (std::isfinite(v)) { kb += v; ++nb; }
    if (!na || !nb) return best;
    ka /= static_cast<double>(na); kb /= static_cast<double>(nb);
    for (size_t m = 0; m < lags; ++m) {
        double sx = 0, sy = 0, sxx = 0, syy = 0, sxy = 0; size_t count = 0;
        for (size_t i = 1; i <= n; ++i) {
            double x = da[i], y = db[i - m + lags - 1];
            if (!std::isfinite(x) || !std::isfinite(y)) continue;
            x -= ka; y -= kb;
            sx += x; sy += y; sxx += x * x; syy += y * y; sxy += x * y; ++count;
        }
        if (count < kMinCorrelationIntervals) continue;
        double c = static_cast<double>(count), vx = sxx - sx * sx / c, vy = syy - sy * sy / c, cov = sxy - sx * sy / c;
        if (!(vx > 0) || !(vy > 0)) continue;
        double r = std::max(-1.0, std::min(1.0, cov / std::sqrt(vx) / std::sqrt(vy)));
        if (r > best.corr) best = {left + static_cast<double>(m) * g, r};
    }
    return best;
}

/* Multi-resolution search for the offset in [center - radius, center + radius]
   (limited to the permitted range): scan coarsely, refine at four times finer
   steps down to the finer file's sample step, then place the peak between
   samples. With refine false only the coarse scan runs. */
Peak search(const cm_series &a, const cm_series &b, double lo, double hi, double maxoff, double center, double radius, bool refine = true) {
    Peak best;
    double fine = std::min(sample_step(a), sample_step(b));
    double grid = std::max(kDifferenceSamples * std::max(sample_step(a), sample_step(b)), (hi - lo) / static_cast<double>(kMaxSamples));
    double left = std::max(-maxoff, center - radius), right = std::min(maxoff, center + radius);
    double step = std::max(grid, (right - left) / kMaxFirstPassLags);
    if (!(fine > 0) || !std::isfinite(step) || !(left <= right)) return best;
    best = coarse_scan(a, b, lo, hi, left, right, step);
    if (!refine || !(best.corr > kInvalidCorrelation)) return best;
    /* The final lag is placed on the finest useful grid: one step of the slower file. */
    grid = std::max(std::max(sample_step(a), sample_step(b)), (hi - lo) / static_cast<double>(kMaxSamples));
    best.corr = correlation(a, b, best.offset, lo, hi, grid);
    while (step > fine) {
        double old = step; step = std::max(fine, step / kResolutionFactor);
        left = std::max(-maxoff, best.offset - old); right = std::min(maxoff, best.offset + old);
        best.corr = kInvalidCorrelation;
        for (double x = left; x <= right; ) {
            double c = correlation(a, b, x, lo, hi, grid);
            if (c > best.corr) best = {x, c};
            double next = x + step; if (!(next > x)) break; x = next;
        }
    }
    if (best.corr > kInvalidCorrelation && best.offset - step >= -maxoff && best.offset + step <= maxoff) {
        double l = correlation(a, b, best.offset - step, lo, hi, grid);
        double r = correlation(a, b, best.offset + step, lo, hi, grid);
        double den = l - 2 * best.corr + r;
        if (l > kInvalidCorrelation && r > kInvalidCorrelation && den < 0) {
            double delta = 0.5 * (l - r) / den;
            if (std::fabs(delta) <= 1) best.offset += delta * step;
        }
    }
    if (best.corr > kInvalidCorrelation) {
        double left_refine = std::max(-maxoff, best.offset - step);
        double right_refine = std::min(maxoff, best.offset + step);
        for (int k = 0; k < kRefinementIterations; ++k) {
            double x1 = left_refine + (right_refine - left_refine) / 3.0;
            double x2 = right_refine - (right_refine - left_refine) / 3.0;
            double c1 = correlation(a, b, x1, lo, hi, grid);
            double c2 = correlation(a, b, x2, lo, hi, grid);
            if (c1 > best.corr) best = {x1, c1};
            if (c2 > best.corr) best = {x2, c2};
            if (c1 < c2) left_refine = x1; else right_refine = x2;
        }
    }
    return best;
}

/* True when the peak stands clearly above the correlation at lags far from
   it. Two files that only share a slow trend correlate about equally well at
   every lag; a shared movement correlates at one lag only. */
bool distinct_peak(const cm_series &a, const cm_series &b, double lo, double hi, double maxoff, const Peak &peak) {
    double grid = std::max(kDifferenceSamples * std::max(sample_step(a), sample_step(b)), (hi - lo) / static_cast<double>(kMaxSamples));
    double exclusion = std::max(std::min(kLocalRadiusSeconds, maxoff / 4.0), kExclusionSamples * std::max(sample_step(a), sample_step(b)));
    std::vector<double> level;
    for (size_t i = 0; i < kBaselineLags; ++i) {
        double lag = -maxoff + 2.0 * maxoff * static_cast<double>(i) / static_cast<double>(kBaselineLags - 1);
        if (std::fabs(lag - peak.offset) < exclusion) continue;
        double c = correlation(a, b, lag, lo, hi, grid);
        if (c > kInvalidCorrelation) level.push_back(c);
    }
    if (level.size() < kMinBaselineLags) return true;
    std::sort(level.begin(), level.end());
    double typical = level[static_cast<size_t>(kBaselineQuantile * static_cast<double>(level.size() - 1))];
    return peak.corr - typical >= kMinDistinctness;
}

/* Theil-Sen line through the points. With fewer than three points, or when
   the slope interval contains zero, the slope is zero and the intercept is
   the median offset. */
Fit fit_line(const std::vector<Point> &p, double origin) {
    Fit f; f.origin = origin; f.count = p.size();
    if (p.empty()) return f;
    std::vector<double> offsets, residuals;
    for (const Point &q : p) offsets.push_back(q.offset);
    f.intercept = median(offsets);
    for (double o : offsets) residuals.push_back(std::fabs(o - f.intercept));
    f.scatter = kMadScale * median(residuals);
    if (p.size() < kMinSideWindows) return f;
    std::vector<double> slopes;
    for (size_t i = 0; i < p.size(); ++i)
        for (size_t j = i + 1; j < p.size(); ++j)
            if (p[j].time > p[i].time) slopes.push_back((p[j].offset - p[i].offset) / (p[j].time - p[i].time));
    if (slopes.empty()) return f;
    std::sort(slopes.begin(), slopes.end());
    double n = static_cast<double>(p.size());
    double z = kNormal95 * std::sqrt(n * (n - 1) * (2 * n + 5) / 18.0);
    double m = static_cast<double>(slopes.size());
    size_t l = static_cast<size_t>(std::max(0.0, std::floor((m - z) / 2.0)));
    size_t h = static_cast<size_t>(std::min(m - 1, std::ceil((m + z) / 2.0)));
    f.low = slopes[l]; f.high = slopes[h];
    f.significant = f.low > 0 || f.high < 0;
    if (!f.significant) return f;
    f.slope = median(slopes);
    std::vector<double> intercepts;
    for (const Point &q : p) intercepts.push_back(q.offset - f.slope * (q.time - origin));
    f.intercept = median(intercepts);
    residuals.clear();
    for (const Point &q : p) residuals.push_back(std::fabs(q.offset - line(f, q.time)));
    f.scatter = kMadScale * median(residuals);
    return f;
}
Fit fit_range(const std::vector<Window> &w, size_t begin, size_t end, double origin) {
    std::vector<Point> p;
    for (size_t i = begin; i < end; ++i) p.push_back({0.5 * (w[i].lo + w[i].hi), w[i].offset});
    return fit_line(p, origin);
}

/* Best place to cut windows [begin, end) in two, by a cumulative sum of the
   offsets after a robust trend (median of window-to-window slopes) is removed.
   ratio is the jump size over its significance threshold; above 1 it counts. */
Split detect_split(const std::vector<Window> &w, size_t begin, size_t end) {
    Split best;
    if (end - begin < 2 * kMinSideWindows) return best;
    std::vector<double> slopes, resid;
    for (size_t i = begin; i + 1 < end; ++i) {
        double dt = 0.5 * (w[i + 1].lo + w[i + 1].hi) - 0.5 * (w[i].lo + w[i].hi);
        if (dt > 0) slopes.push_back((w[i + 1].offset - w[i].offset) / dt);
    }
    double trend = median(slopes), mean = 0;
    double t0 = 0.5 * (w[begin].lo + w[begin].hi);
    for (size_t i = begin; i < end; ++i) {
        resid.push_back(w[i].offset - trend * (0.5 * (w[i].lo + w[i].hi) - t0));
        mean += resid.back();
    }
    mean /= static_cast<double>(resid.size());
    double sum = 0, peak = -1;
    size_t at = 0;
    for (size_t k = 1; k < resid.size(); ++k) {
        sum += resid[k - 1] - mean;
        if (k >= kMinSideWindows && resid.size() - k >= kMinSideWindows && std::fabs(sum) > peak) { peak = std::fabs(sum); at = begin + k; }
    }
    if (!at) return best;
    Fit left = fit_range(w, begin, at, t0), right = fit_range(w, at, end, t0);
    double tm = 0.5 * (0.5 * (w[at - 1].lo + w[at - 1].hi) + 0.5 * (w[at].lo + w[at].hi));
    double jump = line(right, tm) - line(left, tm);
    double threshold = std::max(kJumpFloorSeconds, kJumpScatterFactor * (left.scatter + right.scatter));
    best.index = at; best.ratio = std::fabs(jump) / threshold;
    return best;
}
/* Indices of the first window after each clock jump, largest jump first
   found, at most kMaxSegments - 1 of them. Returned as stretch boundaries
   0 = b[0] < ... < b[last] = window count. */
std::vector<size_t> find_splits(const std::vector<Window> &w) {
    std::vector<size_t> bounds{0, w.size()};
    while (bounds.size() - 1 < kMaxSegments) {
        Split best; size_t at = 0;
        for (size_t s = 0; s + 1 < bounds.size(); ++s) {
            Split c = detect_split(w, bounds[s], bounds[s + 1]);
            if (c.ratio > best.ratio) { best = c; at = s + 1; }
        }
        if (!(best.ratio > 1.0)) break;
        bounds.insert(bounds.begin() + static_cast<std::ptrdiff_t>(at), best.index);
    }
    return bounds;
}

/* The points of the windows that lie wholly inside [low, high]. */
std::vector<Point> points_between(const std::vector<Window> &w, double low, double high) {
    std::vector<Point> p;
    for (const Window &x : w)
        if (x.lo >= low && x.hi <= high) p.push_back({0.5 * (x.lo + x.hi), x.offset});
    return p;
}
/* Fit each stretch with the windows that lie wholly inside [low[s], high[s]]. */
std::vector<Fit> fit_stretches(const std::vector<Window> &w, const std::vector<double> &low,
                               const std::vector<double> &high, const std::vector<double> &origin) {
    std::vector<Fit> fits;
    for (size_t s = 0; s < low.size(); ++s) fits.push_back(fit_line(points_between(w, low[s], high[s]), origin[s]));
    return fits;
}
/* Drift of one stretch from the windows of all pairs together. Each pair's own
   level is taken out first, so a real delay between two different signals does
   not count as drift; what remains is the movement of the clocks. */
Fit pooled_drift(const std::vector<PairData> &pairs, double low, double high, double origin) {
    std::vector<Point> pooled;
    for (const PairData &d : pairs) {
        std::vector<Point> p = points_between(d.windows, low, high);
        std::vector<double> level;
        for (const Point &q : p) level.push_back(q.offset);
        const double m = median(level);
        for (const Point &q : p) pooled.push_back({q.time, q.offset - m});
    }
    return fit_line(pooled, origin);
}
/* Offset at origin of the line with the given slope through the points (the
   median of what each window implies), and the scatter of the windows around it. */
struct Level { double offset = 0, scatter = 0; bool any = false; };
Level level_at(const std::vector<Point> &p, double slope, double origin) {
    Level l;
    if (p.empty()) return l;
    std::vector<double> at, residual;
    for (const Point &q : p) at.push_back(q.offset - slope * (q.time - origin));
    l.offset = median(at); l.any = true;
    for (double v : at) residual.push_back(std::fabs(v - l.offset));
    l.scatter = kMadScale * median(residual);
    return l;
}

/* Time at which the other clock's mapping changes, between zone_lo and
   zone_hi: the one that makes the movements of both files match best on both
   sides, that is, leaves the least scatter between them. */
double refine_split(const cm_series &a, const cm_series &b, double span_lo, double span_hi, double zone_lo,
                    double zone_hi, double fine, double slow_step, const Fit &left, const Fit &right) {
    double step = std::max(std::max(fine, slow_step), (span_hi - span_lo) / static_cast<double>(kMaxSamples));
    double lo = zone_lo, hi = zone_hi, scan = (hi - lo) / static_cast<double>(kSplitGrid), middle = 0.5 * (lo + hi);
    if (!(scan > 0)) return middle;
    for (;;) {
        double best = kInvalidCorrelation, first = middle, last = middle;
        for (size_t j = 0; lo + static_cast<double>(j) * scan <= hi; ++j) {
            double s = lo + static_cast<double>(j) * scan;
            double c = correlation_along(a, b, span_lo, span_hi, step, [&](double t) { return t < s ? line(left, t) : line(right, t); });
            if (c > best + kTieTolerance) { best = c; first = last = s; }
            else if (c >= best - kTieTolerance) last = s;
        }
        middle = 0.5 * (first + last);
        if (!(scan > fine)) break;
        lo = std::max(zone_lo, middle - scan); hi = std::min(zone_hi, middle + scan);
        scan = std::max(fine, scan / kResolutionFactor);
    }
    return middle;
}

/* Reference-clock times of the clock jumps, placed from the coarse window
   boundaries and then refined against the data. */
std::vector<double> place_splits(const cm_series &a, const cm_series &b, const std::vector<Window> &w,
                                 const std::vector<size_t> &bounds, double origin) {
    const size_t stretches = bounds.size() - 1;
    std::vector<double> at(stretches - 1);
    double fine = std::min(sample_step(a), sample_step(b)), slow = std::max(sample_step(a), sample_step(b));
    for (size_t k = 1; k < stretches; ++k) at[k - 1] = 0.5 * (w[bounds[k] - 1].hi + w[bounds[k]].lo);
    for (int pass = 0; pass < kSplitPasses; ++pass) {
        /* The first pass leaves out the two windows around each cut; later passes only
           the window that holds the cut. */
        std::vector<double> low(stretches, -std::numeric_limits<double>::max()), high(stretches, std::numeric_limits<double>::max());
        for (size_t k = 1; k < stretches; ++k) {
            low[k] = pass == 0 ? w[bounds[k]].hi : at[k - 1];
            high[k - 1] = pass == 0 ? w[bounds[k] - 1].lo : at[k - 1];
        }
        std::vector<Fit> fits = fit_stretches(w, low, high, std::vector<double>(stretches, origin));
        std::vector<double> next = at;
        for (size_t k = 1; k < stretches; ++k) {
            if (!fits[k - 1].count || !fits[k].count) continue;
            double zone_lo = w[bounds[k] - 1].lo, zone_hi = w[bounds[k]].hi;
            double width = w[bounds[k]].hi - w[bounds[k]].lo;
            double span_lo = std::max(zone_lo - kSplitContextWindows * width, k > 1 ? w[bounds[k - 1]].hi : zone_lo - kSplitContextWindows * width);
            double span_hi = std::min(zone_hi + kSplitContextWindows * width, k + 1 < stretches ? w[bounds[k + 1] - 1].lo : zone_hi + kSplitContextWindows * width);
            next[k - 1] = refine_split(a, b, span_lo, span_hi, zone_lo, zone_hi, fine, slow, fits[k - 1], fits[k]);
        }
        at = next;
    }
    return at;
}

double weighted_median(std::vector<std::pair<double, double>> v) {
    std::sort(v.begin(), v.end());
    double total = 0, cur = 0;
    for (const auto &p : v) total += p.second;
    for (const auto &p : v) { cur += p.second; if (cur >= total / 2) return p.first; }
    return v.back().first;
}
bool near_zone_multiple(double seconds) {
    double steps = std::round(seconds / kTimezoneStep);
    return steps != 0 && std::fabs(seconds - steps * kTimezoneStep) <= kTimezoneTolerance;
}

enum class PairStatus { Ok, NoOverlap, NoMatch, Flat };

/* Windowed offsets of one pair on the reference clock. */
PairStatus analyse_pair(const cm_series &x, const cm_series &y, const cm_options &o, PairData &out) {
    double lo = std::max(x.time[0], y.time[0]), hi = std::min(x.time[x.count - 1], y.time[y.count - 1]);
    if (!(hi > lo)) return PairStatus::NoOverlap;
    Peak global = search(x, y, lo, hi, o.max_offset, 0, o.max_offset);
    out = {0, 0, lo, hi, global.corr, {}};
    double slow = std::max(sample_step(x), sample_step(y));
    size_t count = std::min<size_t>(kMaxWindows, static_cast<size_t>(std::max(1.0, std::floor((hi - lo) / (kWindowIntervals * slow)))));
    if (count < kMinSideWindows) return PairStatus::NoMatch;
    for (size_t k = 0; k < count; ++k) {
        double wl = lo + (hi - lo) * static_cast<double>(k) / static_cast<double>(count);
        double wh = lo + (hi - lo) * static_cast<double>(k + 1) / static_cast<double>(count);
        Peak local = search(x, y, wl, wh, o.max_offset, global.offset, std::max(kLocalRadiusSeconds, (hi - lo) * kLocalRadiusFraction));
        if (local.corr < o.min_peak) local = search(x, y, wl, wh, o.max_offset, 0, o.max_offset);
        if (local.corr >= o.min_peak) {
            out.windows.push_back({wl, wh, local.offset, local.corr});
            out.peak = std::max(out.peak, local.corr);
        }
    }
    if (out.windows.size() < kMinSideWindows) return PairStatus::NoMatch;
    const Window *best = &out.windows[0];
    for (const Window &w : out.windows) if (w.peak > best->peak) best = &w;
    Peak at{best->offset, best->peak};
    return distinct_peak(x, y, best->lo, best->hi, o.max_offset, at) ? PairStatus::Ok : PairStatus::Flat;
}

struct Candidate { size_t reference = 0; double lo = 0, hi = 0; Peak coarse; };

/* Coarse screen over the whole overlap and over each half, so that one clock
   jump cannot hide a shared signal from automatic pairing. */
Candidate screen(const cm_series &x, const cm_series &y, size_t index, double maxoff) {
    double lo = std::max(x.time[0], y.time[0]), hi = std::min(x.time[x.count - 1], y.time[y.count - 1]);
    double mid = 0.5 * (lo + hi), edges[3][2] = {{lo, hi}, {lo, mid}, {mid, hi}};
    Candidate best; best.reference = index;
    for (const auto &e : edges) {
        Peak p = search(x, y, e[0], e[1], maxoff, 0, maxoff, false);
        if (p.corr > best.coarse.corr) { best.coarse = p; best.lo = e[0]; best.hi = e[1]; }
    }
    return best;
}

int estimate_impl(const cm_series *a, size_t na, const cm_series *b, size_t nb, const cm_pair *given, size_t ng,
                  const cm_options &o, cm_pair_result *po, size_t pc, cm_window *wo, size_t wc,
                  cm_segment *so, size_t sc, cm_result *out) {
    if (!a || !b || !po || !wo || !so || !out || !na || !nb || (ng && !given) ||
        !std::isfinite(o.max_offset) || o.max_offset <= 0 || !std::isfinite(o.min_peak) || o.min_peak < 0 || o.min_peak > 1 ||
        !std::isfinite(o.ambiguity_margin) || o.ambiguity_margin < 0 || o.ambiguity_margin > 1) return CM_ERR_ARGUMENT;
    for (size_t i = 0; i < na; ++i) if (!valid(a[i])) return CM_ERR_DATA;
    for (size_t i = 0; i < nb; ++i) if (!valid(b[i])) return CM_ERR_DATA;
    bool flat = false;
    std::vector<cm_pair> selected;
    if (ng) {
        for (size_t i = 0; i < ng; ++i) {
            if (given[i].reference >= na || given[i].other >= nb) return CM_ERR_ARGUMENT;
            selected.push_back(given[i]);
        }
    } else {
        for (size_t j = 0; j < nb; ++j) {
            bool named = false;
            for (size_t i = 0; i < na; ++i) if (same_name(a[i].name, b[j].name)) { selected.push_back({i, j}); named = true; break; }
            if (named) continue;
            std::vector<Candidate> candidates;
            for (size_t i = 0; i < na; ++i) {
                if (!(std::min(a[i].time[a[i].count - 1], b[j].time[b[j].count - 1]) > std::max(a[i].time[0], b[j].time[0]))) continue;
                Candidate c = screen(a[i], b[j], i, o.max_offset);
                if (c.coarse.corr > kInvalidCorrelation) candidates.push_back(c);
            }
            /* Only the two most promising candidates are searched in full. */
            std::sort(candidates.begin(), candidates.end(), [](const Candidate &p, const Candidate &q) { return p.coarse.corr > q.coarse.corr; });
            Peak first, runner_up; size_t idx = 0; double first_lo = 0, first_hi = 0;
            for (size_t c = 0; c < std::min<size_t>(2, candidates.size()); ++c) {
                const Candidate &k = candidates[c];
                Peak p = search(a[k.reference], b[j], k.lo, k.hi, o.max_offset, 0, o.max_offset);
                if (p.corr > first.corr) { runner_up = first; first = p; idx = k.reference; first_lo = k.lo; first_hi = k.hi; }
                else if (p.corr > runner_up.corr) runner_up = p;
            }
            if (!(first.corr >= o.min_peak)) continue;
            if (!distinct_peak(a[idx], b[j], first_lo, first_hi, o.max_offset, first)) { flat = true; continue; }
            if (first.corr - runner_up.corr >= o.ambiguity_margin) selected.push_back({idx, j});
        }
    }
    if (selected.empty()) return flat ? CM_ERR_NO_PEAK : CM_ERR_NO_MATCH;

    std::vector<PairData> pairs;
    bool overlap = false;
    for (const cm_pair &p : selected) {
        PairData d{};
        PairStatus st = analyse_pair(a[p.reference], b[p.other], o, d);
        if (st != PairStatus::NoOverlap) overlap = true;
        if (st == PairStatus::Flat) flat = true;
        if (st != PairStatus::Ok) continue;
        d.reference = p.reference; d.other = p.other;
        pairs.push_back(d);
    }
    if (pairs.empty()) return flat ? CM_ERR_NO_PEAK : (overlap ? CM_ERR_NO_MATCH : CM_ERR_NO_OVERLAP);

    size_t best = 0;
    for (size_t i = 1; i < pairs.size(); ++i) if (pairs[i].peak > pairs[best].peak) best = i;
    const PairData &lead = pairs[best];
    const double origin = lead.lo;
    std::vector<size_t> bounds = find_splits(lead.windows);
    std::vector<double> cuts = bounds.size() > 2 ? place_splits(a[lead.reference], b[lead.other], lead.windows, bounds, origin) : std::vector<double>();

    /* Fit every stretch for every pair; drop a cut that proves too small once the
       windows around it are left out. */
    std::vector<double> low, high, start;
    std::vector<std::vector<Fit>> fits;
    for (;;) {
        const size_t stretches = cuts.size() + 1;
        low.assign(stretches, -std::numeric_limits<double>::max()); high.assign(stretches, std::numeric_limits<double>::max());
        start.assign(stretches, origin);
        for (size_t k = 1; k < stretches; ++k) { low[k] = cuts[k - 1]; high[k - 1] = cuts[k - 1]; start[k] = cuts[k - 1]; }
        fits.clear();
        for (const PairData &p : pairs) fits.push_back(fit_stretches(p.windows, low, high, start));
        size_t weak = 0;
        for (size_t k = 1; k < stretches; ++k) {
            const Fit &l = fits[best][k - 1], &r = fits[best][k];
            double jump = line(r, cuts[k - 1]) - line(l, cuts[k - 1]);
            if (!l.count || !r.count || std::fabs(jump) <= std::max(kJumpFloorSeconds, kJumpScatterFactor * (l.scatter + r.scatter))) { weak = k; break; }
        }
        if (!weak) break;
        cuts.erase(cuts.begin() + static_cast<std::ptrdiff_t>(weak - 1));
    }
    const size_t stretches = cuts.size() + 1;
    if (pairs.size() > pc || lead.windows.size() > wc || stretches > sc || wc < kMaxWindows || sc < kMaxSegments) return CM_ERR_CAPACITY;

    cm_result r{};
    r.origin = origin; r.peak = lead.peak; r.segment_count = stretches; r.jump_count = stretches - 1;
    std::vector<double> offset(stretches), slope(stretches);
    double largest = 0;
    for (size_t k = 0; k < stretches; ++k) {
        const Fit drift = pooled_drift(pairs, low[k], high[k], start[k]);
        slope[k] = drift.significant ? drift.slope : 0.0;
        if (!(slope[k] < 1.0)) return CM_ERR_DATA;
        std::vector<Level> levels;
        std::vector<std::pair<double, double>> offsets;
        for (size_t i = 0; i < pairs.size(); ++i) {
            levels.push_back(level_at(points_between(pairs[i].windows, low[k], high[k]), slope[k], start[k]));
            if (levels.back().any) offsets.push_back({levels.back().offset, pairs[i].peak});
        }
        if (offsets.empty()) offsets.push_back({line(fits[best][k], start[k]), lead.peak});
        offset[k] = weighted_median(offsets);
        const Level &lf = levels[best];
        for (size_t i = 0; i < pairs.size(); ++i)
            if (levels[i].any && std::fabs(levels[i].offset - offset[k]) > std::max(kDisagreementFloorSeconds, std::max(levels[i].scatter, lf.scatter))) r.disagreement = 1;
        cm_segment_info &s = r.segment_info[k];
        s.start_reference = k ? cuts[k - 1] : origin;
        s.end_reference = k + 1 < stretches ? cuts[k] : lead.hi;
        s.offset = offset[k];
        s.drift_per_day = kSecondsPerDay * other_rate(slope[k]);
        s.drift_low = kSecondsPerDay * other_rate(drift.low); s.drift_high = kSecondsPerDay * other_rate(drift.high);
        s.scatter = lf.scatter; s.drift_significant = drift.significant ? 1 : 0; s.windows = fits[best][k].count;
        s.timezone_like = near_zone_multiple(offset[k]) ? 1 : 0;
        if (k) {
            /* Change of the correction at the jump, both stretches evaluated there. */
            double before = offset[k - 1] + slope[k - 1] * (cuts[k - 1] - start[k - 1]);
            s.step = offset[k] - before;
            s.step_timezone_like = near_zone_multiple(s.step) ? 1 : 0;
        }
        so[k] = {k ? cuts[k - 1] - offset[k] : -std::numeric_limits<double>::max(), start[k] - offset[k], offset[k], other_rate(slope[k])};
        if (k && !(so[k].start > so[k - 1].start)) return CM_ERR_DATA;
        if (k && std::fabs(s.step) > std::fabs(largest)) {
            largest = s.step; r.has_jump = 1; r.jump_time = so[k].start; r.jump_size = s.step;
        }
    }
    const cm_segment_info &first = r.segment_info[0];
    r.offset = first.offset; r.drift_per_day = first.drift_per_day; r.drift_low = first.drift_low; r.drift_high = first.drift_high;
    r.drift_significant = first.drift_significant; r.scatter = first.scatter; r.timezone_like = first.timezone_like;
    r.pair_count = pairs.size(); r.window_count = lead.windows.size();

    for (size_t i = 0; i < pairs.size(); ++i) {
        size_t k = 0;
        while (k + 1 < stretches && !fits[i][k].count) ++k;
        const Fit &f = fits[i][k];
        po[i] = {pairs[i].reference, pairs[i].other, line(f, origin), kSecondsPerDay * other_rate(f.slope), f.scatter, pairs[i].peak};
    }
    for (size_t i = 0; i < lead.windows.size(); ++i) {
        const Window &w = lead.windows[i];
        int used = 0;
        for (size_t k = 0; k < stretches; ++k) if (w.lo >= low[k] && w.hi <= high[k]) used = 1;
        wo[i] = {0.5 * (w.lo + w.hi), w.offset, w.peak, used};
    }
    *out = r;
    return CM_OK;
}
}
extern "C" void cm_default_options(cm_options *out) { if (out) *out = {kDefaultMaxOffset, kDefaultMinPeak, kAmbiguityMargin}; }
extern "C" int cm_estimate(const cm_series *a, size_t na, const cm_series *b, size_t nb, const cm_pair *p, size_t np,
                           const cm_options *opt, cm_pair_result *po, size_t pc, cm_window *wo, size_t wc,
                           cm_segment *so, size_t sc, cm_result *out) {
    try {
        cm_options o; cm_default_options(&o);
        if (opt) o = *opt;
        return estimate_impl(a, na, b, nb, p, np, o, po, pc, wo, wc, so, sc, out);
    } catch (const std::bad_alloc &) { return CM_ERR_MEMORY; } catch (...) { return CM_ERR_DATA; }
}
