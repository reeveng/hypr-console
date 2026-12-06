#define _GNU_SOURCE
#include <endian.h>
#include <fcntl.h>
#include <limits.h>
#include <math.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

/* The LADSPA 1.1 binary interface. The observer owns no audio devices. */
typedef void *Handle;
struct Hint {
    int descriptor;
    float lower, upper;
};
typedef struct Descriptor {
    unsigned long id;
    const char *label;
    int properties;
    const char *name, *maker, *license;
    unsigned long port_count;
    const int *ports;
    const char *const *names;
    const struct Hint *hints;
    void *data;
    Handle (*instantiate)(const struct Descriptor *, unsigned long);
    void (*connect)(Handle, unsigned long, float *);
    void (*activate)(Handle);
    void (*run)(Handle, unsigned long);
    void (*run_adding)(Handle, unsigned long);
    void (*set_adding_gain)(Handle, float);
    void (*deactivate)(Handle);
    void (*cleanup)(Handle);
} Descriptor;

enum Port { GAIN, THROUGH, NODE_LOW, NODE_HIGH, PORTS };
enum PortFlags { INPUT = 1, OUTPUT = 2, CONTROL = 4, AUDIO = 8 };
enum Properties { HARD_RT_CAPABLE = 4 };
enum HintFlags { INTEGER_BOUNDED = 0x23 };

_Static_assert(ATOMIC_LLONG_LOCK_FREE == 2, "meter publication must be lock-free");
_Static_assert(sizeof(float) == sizeof(uint32_t), "speaker gain is binary32");
_Static_assert(sizeof(unsigned long long) == 8, "meter records are eight bytes");

struct Meter {
    float *port[PORTS];
    unsigned long interval, remaining;
    uint32_t sequence;
    _Atomic unsigned long long *published;
    char path[PATH_MAX];
};

static Handle instantiate(const Descriptor *descriptor, unsigned long rate)
{
    (void)descriptor;
    struct Meter *meter = calloc(1, sizeof(*meter));
    if (meter != NULL) {
        meter->interval = rate / 10 + 1;
    }
    return meter;
}

static void connect_port(Handle handle, unsigned long number, float *data)
{
    struct Meter *meter = handle;
    if (number < PORTS) {
        meter->port[number] = data;
    }
}

static void release(struct Meter *meter)
{
    if (meter->published != NULL) {
        munmap(meter->published, sizeof(*meter->published));
        unlink(meter->path);
        meter->published = NULL;
    }
}

static void activate(Handle handle)
{
    struct Meter *meter = handle;
    release(meter);
    const char *runtime = getenv("XDG_RUNTIME_DIR");
    const float *lo = meter->port[NODE_LOW], *hi = meter->port[NODE_HIGH];
    if (runtime == NULL || runtime[0] != '/' || lo == NULL || hi == NULL ||
        !(*lo >= 0 && *lo <= UINT16_MAX && *hi >= 0 && *hi <= UINT16_MAX)) {
        return;
    }
    uint32_t id = ((uint32_t)*hi << 16) | (uint32_t)*lo;
    int length = snprintf(meter->path, sizeof(meter->path),
                          "%s/console-playback-gain/meter-%u-XXXXXX", runtime, id);
    if (length < 0 || (size_t)length >= sizeof(meter->path)) {
        return;
    }
    int fd = mkostemp(meter->path, O_CLOEXEC);
    if (fd < 0) {
        return;
    }
    void *mapping = MAP_FAILED;
    if (ftruncate(fd, sizeof(*meter->published)) == 0) {
        mapping = mmap(NULL, sizeof(*meter->published), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    }
    close(fd);
    if (mapping == MAP_FAILED) {
        unlink(meter->path);
        return;
    }
    meter->remaining = 0;
    meter->sequence = 0;
    meter->published = mapping;
    atomic_init(meter->published, 0);
}

/* The audio callback only passes through gain samples and publishes a scalar. */
static void run(Handle handle, unsigned long frames)
{
    struct Meter *meter = handle;
    const float *gain = meter->port[GAIN];
    float *through = meter->port[THROUGH];
    if (gain == NULL || frames == 0) {
        return;
    }
    if (through != NULL && through != gain) {
        memmove(through, gain, frames * sizeof(float));
    }
    if (meter->published == NULL) {
        return;
    }
    if (frames < meter->remaining) {
        meter->remaining -= frames;
        return;
    }
    meter->remaining = meter->interval;
    uint32_t bits;
    memcpy(&bits, &gain[frames - 1], sizeof(bits));
    uint64_t sample = ((uint64_t)++meter->sequence << 32) | bits;
    atomic_store_explicit(meter->published, htole64(sample), memory_order_relaxed);
}

static void cleanup(Handle handle)
{
    struct Meter *meter = handle;
    release(meter);
    free(meter);
}

static void deactivate(Handle handle)
{
    release(handle);
}

static const int ports[] = {INPUT | AUDIO, OUTPUT | AUDIO, INPUT | CONTROL, INPUT | CONTROL};
static const char *const names[] = {"Gain", "Through", "Node low", "Node high"};
static const struct Hint hints[] = {
    {0, 0, 0}, {0, 0, 0}, {INTEGER_BOUNDED, 0, UINT16_MAX}, {INTEGER_BOUNDED, 0, UINT16_MAX}
};

static const Descriptor descriptor = {
    .id = 767413, .label = "console_gain_meter", .properties = HARD_RT_CAPABLE,
    .name = "Console Playback Gain", .maker = "Console", .license = "AGPL-3.0-or-later",
    .port_count = PORTS, .ports = ports, .names = names, .hints = hints,
    .instantiate = instantiate, .connect = connect_port, .activate = activate,
    .run = run, .deactivate = deactivate, .cleanup = cleanup
};

enum PeakPort { PEAK_LIMIT, PEAK_BOUND, PEAK_GAIN, PEAK_PORTS };

struct PeakSmoother {
    float *port[PEAK_PORTS];
    float attack, release, target, gain;
    unsigned long hold_frames, remaining;
};

static Handle peak_instantiate(const Descriptor *plugin, unsigned long rate)
{
    (void)plugin;
    struct PeakSmoother *peak = calloc(1, sizeof(*peak));
    if (peak != NULL) {
        peak->attack = 1.0f / (1.0f + 0.0025f * rate);
        peak->release = 1.0f / (1.0f + 0.12f * rate);
        peak->hold_frames = rate / 20;
    }
    return peak;
}

static void peak_connect(Handle handle, unsigned long number, float *data)
{
    struct PeakSmoother *peak = handle;
    if (number < PEAK_PORTS) {
        peak->port[number] = data;
    }
}

static void peak_activate(Handle handle)
{
    struct PeakSmoother *peak = handle;
    peak->gain = 1.0f;
    peak->target = 1.0f;
    peak->remaining = 0;
}

/* The graph delays the audio and its exact gain bound by the same 15.625 ms.
 * This envelope reacts before that audio arrives and holds gain across bass
 * cycles. The graph still caps it with the delayed bound for every sample. */
static void peak_run(Handle handle, unsigned long frames)
{
    struct PeakSmoother *peak = handle;
    const float *limit = peak->port[PEAK_LIMIT];
    const float *bound = peak->port[PEAK_BOUND];
    float *gain = peak->port[PEAK_GAIN];
    if (limit == NULL || bound == NULL || gain == NULL) {
        return;
    }
    for (unsigned long i = 0; i < frames; ++i) {
        if (limit[i] <= peak->target) {
            peak->target = limit[i];
            peak->remaining = peak->hold_frames;
        } else if (peak->remaining > 0) {
            --peak->remaining;
        } else {
            peak->target += (1.0f - peak->target) * peak->release;
        }
        peak->gain += (peak->target - peak->gain) * peak->attack;
        gain[i] = peak->gain < bound[i] ? peak->gain : bound[i];
    }
}

static const int peak_ports[] = {INPUT | AUDIO, INPUT | AUDIO, OUTPUT | AUDIO};
static const char *const peak_names[] = {"Limit", "Bound", "Gain"};
static const struct Hint peak_hints[] = {{0, 0, 0}, {0, 0, 0}, {0, 0, 0}};

static const Descriptor peak_descriptor = {
    .id = 767414, .label = "console_peak_gain", .properties = HARD_RT_CAPABLE,
    .name = "Console Peak Gain", .maker = "Console", .license = "AGPL-3.0-or-later",
    .port_count = PEAK_PORTS, .ports = peak_ports, .names = peak_names, .hints = peak_hints,
    .instantiate = peak_instantiate, .connect = peak_connect, .activate = peak_activate,
    .run = peak_run, .cleanup = free
};

enum ProgrammePort {
    PROGRAMME_MAGNITUDE, PROGRAMME_DELAYED_PEAK, PROGRAMME_GAIN, PROGRAMME_TARGET,
    PROGRAMME_CEILING, PROGRAMME_MAX_BOOST, PROGRAMME_NOISE, PROGRAMME_FULL_BOOST,
    PROGRAMME_PORTS
};

enum {
    PROGRAMME_WINDOWS_PER_SECOND = 5,
    PROGRAMME_HISTORY_WINDOWS = 10 * PROGRAMME_WINDOWS_PER_SECOND,
};

struct ProgrammeLevel {
    float *port[PROGRAMME_PORTS];
    unsigned long window, frames, peak_hold_frames, peak_remaining;
    double power, history[PROGRAMME_HISTORY_WINDOWS], total_power;
    unsigned int windows, next_window;
    float response, gain, wanted, recent_peak, peak_release;
};

static Handle programme_instantiate(const Descriptor *plugin, unsigned long rate)
{
    (void)plugin;
    struct ProgrammeLevel *level = calloc(1, sizeof(*level));
    if (level != NULL) {
        level->window = rate / PROGRAMME_WINDOWS_PER_SECOND;
        level->peak_hold_frames = rate / 20;
        level->peak_release = 1.0f / (1.0f + 0.12f * rate);
        level->response = 1.0f / (1.0f + 0.055f * rate);
        /* Reserve headroom while measuring the first audible window. */
        level->gain = level->wanted = 0.5f;
    }
    return level;
}

static void programme_connect(Handle handle, unsigned long number, float *data)
{
    struct ProgrammeLevel *level = handle;
    if (number < PROGRAMME_PORTS) {
        level->port[number] = data;
    }
}

/* Use ten seconds of audible power to set the programme reference. Fade in
 * the available boost as the history fills, and keep it through silence. */
static void programme_measure(struct ProgrammeLevel *level)
{
    double power = level->power / level->window;
    level->power = 0.0;
    level->frames = 0;
    if (power == 0.0) {
        return;
    }

    float noise = *level->port[PROGRAMME_NOISE];
    double rms = sqrt(power);
    if (rms >= noise) {
        level->total_power += power - level->history[level->next_window];
        level->history[level->next_window] = power;
        level->next_window = (level->next_window + 1) % PROGRAMME_HISTORY_WINDOWS;
        if (level->windows < PROGRAMME_HISTORY_WINDOWS) {
            ++level->windows;
        }
    }

    float full_boost = *level->port[PROGRAMME_FULL_BOOST];
    double allowance = fmin(1.0, fmax(0.0, (rms - noise) / (full_boost - noise)));
    double max_gain = 1.0 + allowance * (*level->port[PROGRAMME_MAX_BOOST] - 1.0);
    double readiness = (double)level->windows / PROGRAMME_HISTORY_WINDOWS;
    double allowable_gain = pow(max_gain, readiness);
    /* A much louder window can override quiet history, with 3 dB of
     * short-term headroom for dynamics. */
    double reference = level->windows > 0
        ? fmax(level->total_power / level->windows, power * 0.5)
        : power;
    level->wanted = fmin(allowable_gain, *level->port[PROGRAMME_TARGET] / sqrt(reference));
}

/* The undelayed input warns about sudden peaks before their audio arrives.
 * Hold across waveform cycles and release slowly to avoid reshaping bass. */
static float programme_peak(struct ProgrammeLevel *level, float magnitude, float delayed_peak)
{
    if (magnitude >= level->recent_peak) {
        level->recent_peak = magnitude;
        level->peak_remaining = level->peak_hold_frames;
    } else if (level->peak_remaining > 0) {
        --level->peak_remaining;
    } else {
        level->recent_peak += (magnitude - level->recent_peak) * level->peak_release;
    }
    return fmaxf(level->recent_peak, delayed_peak);
}

static void programme_run(Handle handle, unsigned long frames)
{
    struct ProgrammeLevel *level = handle;
    const float *magnitude = level->port[PROGRAMME_MAGNITUDE];
    const float *delayed_peak = level->port[PROGRAMME_DELAYED_PEAK];
    float *gain = level->port[PROGRAMME_GAIN];
    if (magnitude == NULL || delayed_peak == NULL || gain == NULL) {
        return;
    }

    float ceiling = fminf(*level->port[PROGRAMME_CEILING],
                          *level->port[PROGRAMME_TARGET] * 2.0f * sqrtf(2.0f));
    for (unsigned long i = 0; i < frames; ++i) {
        double sample = magnitude[i];
        level->power += sample * sample;
        if (++level->frames == level->window) {
            programme_measure(level);
        }
        level->gain += level->response * (level->wanted - level->gain);
        float bound = programme_peak(level, magnitude[i], delayed_peak[i]);
        gain[i] = bound * level->gain > ceiling
            ? ceiling / bound
            : level->gain;
    }
}

static const int programme_ports[] = {
    INPUT | AUDIO, INPUT | AUDIO, OUTPUT | AUDIO, INPUT | CONTROL,
    INPUT | CONTROL, INPUT | CONTROL, INPUT | CONTROL, INPUT | CONTROL
};
static const char *const programme_names[] = {
    "Magnitude", "Delayed peak", "Gain", "Target", "Ceiling",
    "Maximum boost", "Noise floor", "Full boost level"
};
static const struct Hint programme_hints[PROGRAMME_PORTS] = {0};

static const Descriptor programme_descriptor = {
    .id = 767415, .label = "console_programme_gain", .properties = HARD_RT_CAPABLE,
    .name = "Console Programme Gain", .maker = "Console", .license = "AGPL-3.0-or-later",
    .port_count = PROGRAMME_PORTS, .ports = programme_ports, .names = programme_names,
    .hints = programme_hints, .instantiate = programme_instantiate,
    .connect = programme_connect, .run = programme_run, .cleanup = free
};

__attribute__((visibility("default")))
const Descriptor *ladspa_descriptor(unsigned long index)
{
    switch (index) {
    case 0: return &descriptor;
    case 1: return &peak_descriptor;
    case 2: return &programme_descriptor;
    default: return NULL;
    }
}
