#include "../ml/clockmend_ml.h"
#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <vector>

static const double kTwoPi = 6.283185307179586;
static double noise(uint32_t &state) {
    state = state * 1664525u + 1013904223u;
    return static_cast<double>(state >> 8) / 16777216.0 - 0.5;
}

/* The planted clock: correction = reference - other. It drifts at drift[s]
   seconds per reference second inside stretch s and changes by cut_step[s]
   at each cut. */
struct Clock {
    double offset;
    std::vector<double> cut_at, cut_step, drift;
    double correction(double t) const {
        double c = offset, last = 0;
        for (size_t s = 0; s < cut_at.size(); ++s) {
            if (t < cut_at[s]) return c + drift[s] * (t - last);
            c += drift[s] * (cut_at[s] - last) + cut_step[s];
            last = cut_at[s];
        }
        return c + drift.back() * (t - last);
    }
    double other(double t) const { return t - correction(t); }
    double reference(double u) const { double t = u; for (int i = 0; i < 6; ++i) t = u + correction(t); return t; }
};
static std::vector<double> ar_series(size_t n, double a, uint32_t seed) {
    std::vector<double> v(n); uint32_t s = seed;
    for (size_t i = 0; i < n; ++i) v[i] = (i ? a * v[i - 1] : 0.0) + noise(s);
    return v;
}
/* One shared signal sampled every 30 s on two clocks; returns the estimate status. */
static int run_clock(const Clock &clock, size_t count, double max_offset, uint32_t seed, cm_result &result,
                     std::vector<double> &rt, std::vector<double> &ot, std::vector<cm_segment> &segments) {
    rt.resize(count); ot.resize(count);
    std::vector<double> v = ar_series(count, 0.9, seed);
    for (size_t i = 0; i < count; ++i) { rt[i] = 30.0 * static_cast<double>(i); ot[i] = clock.other(rt[i]); }
    cm_series ref{"flow", rt.data(), v.data(), count}, oth{"flow", ot.data(), v.data(), count};
    cm_options options; cm_default_options(&options); options.max_offset = max_offset;
    cm_pair_result pairs[1]; cm_window windows[CM_MAX_WINDOWS]; segments.assign(CM_MAX_SEGMENTS, cm_segment{});
    return cm_estimate(&ref, 1, &oth, 1, nullptr, 0, &options, pairs, 1, windows, CM_MAX_WINDOWS, segments.data(), CM_MAX_SEGMENTS, &result);
}
/* Mapping error one minute before and after a jump, on real samples. */
static double mapping_error(const Clock &clock, const std::vector<double> &rt, const std::vector<double> &ot,
                            const std::vector<cm_segment> &segments, size_t segment_count, double cut) {
    double worst = 0;
    for (double at : {cut - 60.0, cut + 60.0}) {
        size_t i = static_cast<size_t>(std::llround(at / 30.0));
        double mapped = 0;
        assert(cm_map_time(ot[i], segments.data(), segment_count, &mapped) == CM_OK);
        (void)clock;
        worst = std::fmax(worst, std::fabs(mapped - rt[i]));
    }
    return worst;
}
int main() {
    const size_t n = 2401;
    std::vector<double> t(n), u(n), x(n), y(n), unrelated(n);
    uint32_t seed = 42, other_seed = 789;
    for (size_t i = 0; i < n; ++i) {
        t[i] = static_cast<double>(i);
        u[i] = t[i] - 40.0;
        x[i] = noise(seed);
        y[i] = x[i];
        unrelated[i] = noise(other_seed);
    }
    cm_series a{"reference", t.data(), x.data(), n};
    cm_series b{"other", u.data(), y.data(), n};
    cm_options options; cm_default_options(&options); options.max_offset = 80;
    cm_pair_result pairs[1]; cm_window windows[CM_MAX_WINDOWS]; cm_segment segments[CM_MAX_SEGMENTS]; cm_result result{};
    int status = cm_estimate(&a, 1, &b, 1, nullptr, 0, &options, pairs, 1, windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS, &result);
    assert(status == CM_OK);
    std::printf("constant offset: planted 40.000 s, recovered %.6f s (tolerance 0.5 s)\n", result.offset);
    assert(std::fabs(result.offset - 40.0) < 0.5);
    b.value = unrelated.data();
    status = cm_estimate(&a, 1, &b, 1, nullptr, 0, &options, pairs, 1, windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS, &result);
    assert(status == CM_ERR_NO_MATCH);
    std::puts("unrelated recordings: no common movement found");
    {
        const size_t count = 34561;
        std::vector<double> rt(count), ot(count), v(count);
        uint32_t state = 1924;
        for (size_t i=0; i<count; ++i) {
            rt[i]=static_cast<double>(i)*5.0;
            ot[i]=(rt[i]-192.4)/(1.0+2.0/86400.0);
            v[i]=(i ? 0.9*v[i-1] : 0.0)+noise(state);
        }
        cm_series ref{"flow",rt.data(),v.data(),count};
        cm_series oth{"flow",ot.data(),v.data(),count};
        options.max_offset=240;
        status=cm_estimate(&ref,1,&oth,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result);
        std::printf("drift status %d\n",status); std::fflush(stdout);
        assert(status==CM_OK);
        std::printf("drift: planted 2.000000 s/day, recovered %.6f s/day\n",result.drift_per_day);
        std::fflush(stdout);
        assert(std::fabs(result.drift_per_day-2.0)<0.2);
        for (size_t i: {size_t(0),count/2,count-1}) {
            double mapped=0;
            assert(cm_map_time(ot[i],segments,result.segment_count,&mapped)==CM_OK);
            std::printf("mapping sample %zu residual %.6f s\n",i,mapped-rt[i]);
            assert(std::fabs(mapped-rt[i])<0.5);
        }
    }
    {
        const size_t nr=2401, no=12001;
        std::vector<double> rt(nr), rv(nr), ot(no), ov(no);
        uint32_t state=815, errors=901;
        for (size_t i=0;i<nr;++i) { rt[i]=5.0*i; rv[i]=(i ? 0.9*rv[i-1] : 0.0)+noise(state); }
        for (size_t i=0;i<no;++i) {
            ot[i]=static_cast<double>(i)-40;
            size_t index=std::min(i/5,nr-2);
            double fraction=(static_cast<double>(i)-5.0*index)/5.0;
            ov[i]=rv[index]*(1-fraction)+rv[index+1]*fraction+0.005*noise(errors);
        }
        cm_series ref{"flow",rt.data(),rv.data(),nr};
        cm_series oth{"flow",ot.data(),ov.data(),no};
        options.max_offset=80;
        status=cm_estimate(&ref,1,&oth,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result);
        std::printf("different rates status %d\n",status); std::fflush(stdout);
        assert(status==CM_OK);
        std::printf("1 s/5 s noisy offset: planted 40.000 s, recovered %.6f s\n",result.offset);
        std::fflush(stdout);
        assert(std::fabs(result.offset-40)<0.5);
    }
    {
        const size_t count=5761;
        std::vector<double> rt(count), ot(count), v(count);
        uint32_t state=7129;
        for (size_t i=0;i<count;++i) {
            rt[i]=30.0*i;
            ot[i]=rt[i]+(i>=count/2 ? 3600.0 : 0.0);
            v[i]=(i ? 0.9*v[i-1] : 0.0)+noise(state);
        }
        cm_series ref{"flow",rt.data(),v.data(),count};
        cm_series oth{"flow",ot.data(),v.data(),count};
        options.max_offset=4000;
        status=cm_estimate(&ref,1,&oth,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result);
        std::printf("hour step: status %d, detected %d, time %.3f, size %.3f\n",status,result.has_jump,result.jump_time,result.jump_size);
        std::fflush(stdout);
        assert(status==CM_OK && result.has_jump);
        assert(std::fabs(result.jump_time-90000.0)<120.0);
        assert(std::fabs(result.jump_size+3600.0)<2.0);
        for (size_t i : {count/2-2, count/2+2}) {
            double mapped=0;
            assert(cm_map_time(ot[i],segments,result.segment_count,&mapped)==CM_OK);
            std::printf("jump mapping residual: %.6f s\n", mapped-rt[i]);
            assert(std::fabs(mapped-rt[i])<1.0);
        }
    }
    {
        std::vector<double> s1(n), s2(n), s3(n), other_noise(n);
        uint32_t q1=12,q2=234,q3=351,q4=654;
        for (size_t i=0;i<n;++i) { s1[i]=noise(q1); s2[i]=noise(q2); s3[i]=noise(q3); other_noise[i]=noise(q4); }
        cm_series refs[]={{"r1",t.data(),s1.data(),n},{"r2",t.data(),s2.data(),n},{"r3",t.data(),s3.data(),n}};
        cm_series others[]={{"a",u.data(),s2.data(),n},{"b",u.data(),s1.data(),n},{"c",u.data(),s3.data(),n},{"unrelated",u.data(),other_noise.data(),n}};
        cm_pair_result found[4]; options.max_offset=80;
        status=cm_estimate(refs,3,others,4,nullptr,0,&options,found,4,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result);
        assert(status==CM_OK && result.pair_count==3);
        assert(found[0].reference==1 && found[0].other==0 && found[1].reference==0 && found[1].other==1 && found[2].reference==2 && found[2].other==2);
        std::printf("automatic pairs: planted 3, recovered %zu, unrelated rejected\n",result.pair_count);
    }
    {
        const size_t count=16001;
        std::vector<double> rt(count), ot(count), v(count); uint32_t state=1925;
        for(size_t i=0;i<count;++i) {rt[i]=5.0*i; ot[i]=rt[i]-10800; v[i]=noise(state);}
        cm_series ref{"same",rt.data(),v.data(),count}, oth{"same",ot.data(),v.data(),count};
        options.max_offset=11000;
        status=cm_estimate(&ref,1,&oth,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result);
        std::printf("timezone: status %d planted 10800 s recovered %.6f s flag %d\n",status,result.offset,result.timezone_like); std::fflush(stdout);
        assert(status==CM_OK && result.timezone_like && std::fabs(result.offset-10800)<0.5);
    }
    for (double fraction : {0.20, 0.50, 0.83}) {
        const size_t count = 5761;
        double cut = 30.0 * std::floor(fraction * 30.0 * (count - 1) / 30.0);
        double step = fraction < 0.3 ? -45.0 : (fraction < 0.6 ? 20.0 : -90.0);
        Clock clock{100.0, {cut}, {step}, {0.0, 0.0}};
        std::vector<double> rt, ot; std::vector<cm_segment> segs; cm_result res{};
        int st = run_clock(clock, count, 400.0, 31 + static_cast<uint32_t>(fraction * 100), res, rt, ot, segs);
        assert(st == CM_OK && res.has_jump && res.jump_count == 1);
        double planted_time = cut - clock.correction(cut + 1.0);
        std::printf("jump at %.0f %%: time planted %.1f s on the other clock, found %.1f s; size planted %.1f s, found %.3f s\n",
                    fraction * 100, planted_time, res.jump_time, step, res.jump_size);
        assert(std::fabs(res.jump_time - planted_time) < 120.0);
        assert(std::fabs(res.jump_size - step) < 2.0);
        double err = mapping_error(clock, rt, ot, segs, res.segment_count, cut);
        std::printf("  mapping one minute either side of the jump: worst error %.4f s\n", err);
        assert(err < 1.0);
    }
    {
        /* Two jumps and a different drift in each of the three stretches. */
        const size_t count = 5761;
        double day = 86400.0;
        Clock clock{100.0, {51840.0, 112320.0}, {-50.0, 20.0}, {3.0 / day, -1.0 / day, 2.0 / day}};
        std::vector<double> rt, ot; std::vector<cm_segment> segs; cm_result res{};
        int st = run_clock(clock, count, 400.0, 77, res, rt, ot, segs);
        assert(st == CM_OK && res.jump_count == 2 && res.segment_count == 3);
        for (size_t k = 0; k < 3; ++k) {
            const cm_segment_info &s = res.segment_info[k];
            double planted_drift = clock.drift[k] * day;
            std::printf("stretch %zu: drift planted %.3f s/day, found %.3f s/day (interval %.3f to %.3f)\n", k + 1, planted_drift, s.drift_per_day, s.drift_low, s.drift_high);
            assert(s.drift_significant && std::fabs(s.drift_per_day - planted_drift) < 0.2);
            if (k) {
                double planted_time = clock.cut_at[k - 1] - clock.correction(clock.cut_at[k - 1] + 1.0);
                std::printf("  jump %zu: planted %.1f s on the other clock, found %.1f s; size planted %.1f s, found %.3f s\n",
                            k, planted_time, segs[k].start, clock.cut_step[k - 1], s.step);
                assert(std::fabs(segs[k].start - planted_time) < 120.0 && std::fabs(s.step - clock.cut_step[k - 1]) < 2.0);
                double err = mapping_error(clock, rt, ot, segs, res.segment_count, clock.cut_at[k - 1]);
                std::printf("  mapping one minute either side: worst error %.4f s\n", err);
                assert(err < 1.0);
            }
        }
    }
    {
        /* Drift that differs before and after one jump must not be pooled. */
        const size_t count = 5761;
        double day = 86400.0;
        Clock clock{60.0, {86400.0}, {-30.0}, {4.0 / day, -2.0 / day}};
        std::vector<double> rt, ot; std::vector<cm_segment> segs; cm_result res{};
        assert(run_clock(clock, count, 400.0, 91, res, rt, ot, segs) == CM_OK && res.jump_count == 1);
        std::printf("drift before and after one jump: planted 4.000 and -2.000 s/day, found %.3f and %.3f s/day\n",
                    res.segment_info[0].drift_per_day, res.segment_info[1].drift_per_day);
        assert(std::fabs(res.segment_info[0].drift_per_day - 4.0) < 0.2 && std::fabs(res.segment_info[1].drift_per_day + 2.0) < 0.2);
    }
    {
        /* A small offset is not a time zone; a whole hour is. */
        Clock clock{0.4, {}, {}, {0.0}};
        std::vector<double> rt, ot; std::vector<cm_segment> segs; cm_result res{};
        assert(run_clock(clock, 2881, 30.0, 5, res, rt, ot, segs) == CM_OK);
        std::printf("offset 0.4 s: time-zone flag %d (planted 0)\n", res.timezone_like);
        assert(res.timezone_like == 0 && res.jump_count == 0);
    }
    {
        /* Two files that share only a slow rising trend: refused, not matched on the trend. */
        const size_t count = 5761;
        std::vector<double> rt(count), ot(count), v1(count), v2(count); uint32_t q1 = 11, q2 = 12;
        for (size_t i = 0; i < count; ++i) {
            double x = static_cast<double>(i) / (count - 1);
            rt[i] = 30.0 * static_cast<double>(i); ot[i] = rt[i] - 50.0;
            v1[i] = 10.0 * x + 2.0 * std::sin(kTwoPi * x) + 0.0001 * noise(q1);
            v2[i] = 7.0 * x + 1.5 * std::sin(kTwoPi * x) + 0.0001 * noise(q2);
        }
        cm_series ref{"temperature", rt.data(), v1.data(), count}, oth{"temp_b", ot.data(), v2.data(), count};
        cm_options o; cm_default_options(&o); o.max_offset = 3600;
        cm_pair_result pr[1]; cm_window w[CM_MAX_WINDOWS]; cm_segment sg[CM_MAX_SEGMENTS]; cm_result res{};
        cm_pair given{0, 0};
        int st = cm_estimate(&ref, 1, &oth, 1, &given, 1, &o, pr, 1, w, CM_MAX_WINDOWS, sg, CM_MAX_SEGMENTS, &res);
        std::printf("slow shared trend only (named pair): status %d (planted: refused with %d)\n", st, CM_ERR_NO_PEAK);
        std::fflush(stdout);
        assert(st == CM_ERR_NO_PEAK);
        st = cm_estimate(&ref, 1, &oth, 1, nullptr, 0, &o, pr, 1, w, CM_MAX_WINDOWS, sg, CM_MAX_SEGMENTS, &res);
        std::printf("slow shared trend only (automatic pairing): status %d\n", st);
        assert(st == CM_ERR_NO_PEAK || st == CM_ERR_NO_MATCH);
    }
    for (int with_jump = 0; with_jump < 2; ++with_jump) {
        /* The demo of the brief: a historian (5 s, 20 tags) and a PLC (1 s, 8 tags, 3 of them
           the same physical signals under other names) over two days; the PLC clock is
           192.4 s behind, loses 2.0 s per day and is set 40 s forward half-way. */
        const size_t seconds = 172800, hist_n = seconds / 5 + 1, plc_n = seconds + 1, shared = 3;
        const double day = 86400.0;
        Clock clock{192.4, {}, {}, {2.0 / day}};
        if (with_jump) clock = Clock{192.4, {86400.0}, {-40.0}, {2.0 / day, 2.0 / day}};
        std::vector<std::vector<double>> base, hv, pv; std::vector<double> ht(hist_n), pt(plc_n);
        for (size_t m = 0; m < shared; ++m) base.push_back(ar_series(plc_n, 0.9 - 0.04 * static_cast<double>(m), 500 + static_cast<uint32_t>(m)));
        for (size_t i = 0; i < hist_n; ++i) ht[i] = 5.0 * static_cast<double>(i);
        for (size_t j = 0; j < plc_n; ++j) pt[j] = clock.other(static_cast<double>(j));
        const char *hist_names[20] = {"FT101_flow","TT102_temp","PT103_press","H04","H05","H06","H07","H08","H09","H10","H11","H12","H13","H14","H15","H16","H17","H18","H19","H20"};
        const char *plc_names[8] = {"PLC_FLOW_A","PLC_TEMP_B","PLC_PRESS_C","P4","P5","P6","P7","P8"};
        uint32_t own = 9001;
        for (size_t k = 0; k < 20; ++k) {
            std::vector<double> v;
            if (k < shared) { v.resize(hist_n); for (size_t i = 0; i < hist_n; ++i) v[i] = base[k][5 * i] + 0.003 * noise(own); }
            else v = ar_series(hist_n, 0.8 + 0.01 * static_cast<double>(k), 1000 + static_cast<uint32_t>(k));
            hv.push_back(v);
        }
        for (size_t k = 0; k < 8; ++k) {
            std::vector<double> v;
            if (k < shared) { v.resize(plc_n); for (size_t j = 0; j < plc_n; ++j) v[j] = base[k][j] + 0.003 * noise(own); }
            else v = ar_series(plc_n, 0.85 + 0.01 * static_cast<double>(k), 2000 + static_cast<uint32_t>(k));
            pv.push_back(v);
        }
        std::vector<cm_series> refs, others;
        for (size_t k = 0; k < 20; ++k) refs.push_back({hist_names[k], ht.data(), hv[k].data(), hist_n});
        for (size_t k = 0; k < 8; ++k) others.push_back({plc_names[k], pt.data(), pv[k].data(), plc_n});
        cm_options o; cm_default_options(&o);
        cm_pair_result found[8]; cm_window w[CM_MAX_WINDOWS]; cm_segment sg[CM_MAX_SEGMENTS]; cm_result res{};
        int st = cm_estimate(refs.data(), 20, others.data(), 8, nullptr, 0, &o, found, 8, w, CM_MAX_WINDOWS, sg, CM_MAX_SEGMENTS, &res);
        std::printf("demo scenario %s: status %d, pairs planted 3, found %zu\n", with_jump ? "with a clock set half-way" : "offset and drift only", st, res.pair_count); std::fflush(stdout);
        assert(st == CM_OK && res.pair_count == 3);
        for (size_t i = 0; i < 3; ++i) assert(found[i].reference == found[i].other);
        std::printf("  offset at the start: planted %.3f s, found %.3f s\n", clock.correction(res.origin), res.offset);
        assert(std::fabs(res.offset - clock.correction(res.origin)) < 0.5);
        assert(res.jump_count == static_cast<size_t>(with_jump));
        /* Each window offset scatters by about 0.4 s here (5 s historian against 1 s PLC). The three
           pairs together give 0.2 s/day over the two days; with a clock set half-way each stretch
           has one day of record, so the tolerance is 1.0 s/day. */
        const double drift_tolerance = with_jump ? 1.0 : 0.2;
        for (size_t k = 0; k <= static_cast<size_t>(with_jump); ++k) {
            std::printf("  stretch %zu drift: planted 2.000 s/day, found %.3f s/day\n", k + 1, res.segment_info[k].drift_per_day);
            assert(std::fabs(res.segment_info[k].drift_per_day - 2.0) < drift_tolerance);
        }
        double planted_time = 86400.0 - clock.correction(86401.0);
        if (with_jump) std::printf("  clock set: planted %.1f s on the PLC clock, found %.1f s; size planted -40.000 s, found %.3f s\n", planted_time, res.jump_time, res.jump_size);
        assert(!with_jump || (std::fabs(res.jump_time - planted_time) < 120.0 && std::fabs(res.jump_size + 40.0) < 2.0));
        double worst = 0;
        for (size_t j = 0; j < plc_n; j += 997) {
            double mapped = 0;
            assert(cm_map_time(pt[j], sg, res.segment_count, &mapped) == CM_OK);
            if (std::fabs(pt[j] - clock.correction(static_cast<double>(j)) - static_cast<double>(j)) > 1e9) continue;
            worst = std::fmax(worst, std::fabs(mapped - static_cast<double>(j)));
        }
        std::printf("  worst residual of 174 corrected PLC timestamps: %.4f s\n", worst);
        assert(worst < (with_jump ? 1.5 : 0.5));
    }
    {
        cm_series invalid=a;
        invalid.count=0;
        assert(cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result)==CM_ERR_DATA);
        invalid.count=1;
        assert(cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result)==CM_ERR_DATA);
        std::vector<double> values=x, times=t;
        invalid=a; invalid.value=values.data(); invalid.time=times.data();
        values[5]=NAN;
        assert(cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result)==CM_ERR_DATA);
        values[5]=INFINITY;
        assert(cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result)==CM_ERR_DATA);
        values=x; times[5]=times[4];
        assert(cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result)==CM_ERR_DATA);
        times=t; for (double &v: values) v=1.0;
        assert(cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result)==CM_ERR_NO_MATCH);
        for (double &v: times) v+=100000.0;
        int no_overlap=cm_estimate(&invalid,1,&a,1,nullptr,0,&options,pairs,1,windows,CM_MAX_WINDOWS,segments,CM_MAX_SEGMENTS,&result);
        assert(no_overlap==CM_ERR_NO_OVERLAP || no_overlap==CM_ERR_NO_MATCH);
        std::puts("hostile inputs: defined status, no crash");
    }
    std::puts("kernel tests passed");
}
