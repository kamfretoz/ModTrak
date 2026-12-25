#include <algorithm>
#include <cstdint>
#include <cstring>
#include <new>
#include <vector>

#if defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-parameter"
#endif
#include "ymfm_opl.h"
#include "ymfm_opm.h"
#include "ymfm_opn.h"
#include "ymfm_fm.ipp"
#if defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic pop
#endif

namespace {

constexpr uint32_t OPL3_MASTER_CLOCK = 14318181;

inline int16_t clamp_i16(double value) {
    if (value >= 32767.0) {
        return 32767;
    }
    if (value <= -32768.0) {
        return -32768;
    }
    return static_cast<int16_t>(value);
}

struct ModTrakOpl3 final : public ymfm::ymf262 {
    using ymfm::ymf262::ymf262;
    void sample_channels(int16_t *out, int count) {
        output_data temp;
        const int n = std::min(count, 18);
        for (int ch = 0; ch < n; ++ch) {
            m_fm.output(temp.clear(), 0, 32767, 1u << ch);
            out[ch] = clamp_i16(static_cast<double>(temp.data[0] + temp.data[1]));
        }
    }
};

struct YmfmOpl3State final : public ymfm::ymfm_interface {
    ModTrakOpl3 chip;
    uint32_t sample_rate;
    double step;
    double phase;
    bool primed;
    ymfm::ymf262::output_data prev;
    ymfm::ymf262::output_data curr;

    explicit YmfmOpl3State(uint32_t rate)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          step(1.0),
          phase(0.0),
          primed(false),
          prev{},
          curr{} {
        reset(sample_rate);
    }

    void reset(uint32_t rate) {
        sample_rate = rate > 0 ? rate : 44100;
        const uint32_t native_rate = chip.sample_rate(OPL3_MASTER_CLOCK);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        chip.reset();
    }
};

struct ModTrakYm2151 final : public ymfm::ym2151 {
    using ymfm::ym2151::ym2151;
    void sample_channels(int16_t *out, int count) {
        output_data temp;
        const int n = std::min(count, 8);
        for (int ch = 0; ch < n; ++ch) {
            m_fm.output(temp.clear(), 0, 32767, 1u << ch);
            out[ch] = clamp_i16(static_cast<double>(temp.data[0] + temp.data[1]) * 0.5);
        }
    }
};

struct YmfmYm2151State final : public ymfm::ymfm_interface {
    ModTrakYm2151 chip;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    ymfm::ym2151::output_data prev;
    ymfm::ym2151::output_data curr;

    YmfmYm2151State(uint32_t rate, uint32_t clock)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clock > 0 ? clock : 3579545),
          step(1.0),
          phase(0.0),
          primed(false),
          prev{},
          curr{} {
        reset(sample_rate, clock_hz);
    }

    void reset(uint32_t rate, uint32_t clock) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clock > 0 ? clock : 3579545;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        chip.reset();
    }
};

struct ModTrakYm2608 final : public ymfm::ym2608 {
    using ymfm::ym2608::ym2608;
    void sample_channels(int16_t *out, int count) {
        fm_engine::output_data temp;
        const int n = std::min(count, 6);
        for (int ch = 0; ch < n; ++ch) {
            m_fm.output(temp.clear(), 1, 32767, 1u << ch);
            out[ch] = clamp_i16(static_cast<double>(temp.data[0] + temp.data[1]) * 0.5);
        }
    }
};

struct YmfmYm2608State final : public ymfm::ymfm_interface {
    static constexpr size_t MAX_ROM_BYTES = 16 * 1024 * 1024;
    ModTrakYm2608 chip;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    ymfm::ym2608::output_data prev;
    ymfm::ym2608::output_data curr;
    std::vector<uint8_t> adpcm_a_rom;
    std::vector<uint8_t> adpcm_b_rom;

    YmfmYm2608State(uint32_t rate, uint32_t clock)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clock > 0 ? clock : 7987200),
          step(1.0),
          phase(0.0),
          primed(false),
          prev{},
          curr{},
          adpcm_a_rom{},
          adpcm_b_rom{} {
        reset(sample_rate, clock_hz);
    }

    uint8_t ymfm_external_read(ymfm::access_class type, uint32_t address) override {
        const auto &rom = (type == ymfm::ACCESS_ADPCM_A) ? adpcm_a_rom : adpcm_b_rom;
        if (type != ymfm::ACCESS_ADPCM_A && type != ymfm::ACCESS_ADPCM_B) {
            return 0;
        }
        return address < rom.size() ? rom[address] : 0;
    }

    void write_rom(uint8_t which, uint32_t total_size, uint32_t offset, const uint8_t *data, size_t len) {
        auto &rom = (which == 0) ? adpcm_a_rom : adpcm_b_rom;
        const size_t wanted = std::min(
            static_cast<size_t>(std::max<uint64_t>(total_size, static_cast<uint64_t>(offset) + len)),
            MAX_ROM_BYTES);
        if (wanted > rom.size()) {
            rom.resize(wanted, 0);
        }
        if (data && offset < rom.size()) {
            const size_t copy_len = std::min(len, rom.size() - offset);
            std::memcpy(rom.data() + offset, data, copy_len);
        }
    }

    void reset(uint32_t rate, uint32_t clock) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clock > 0 ? clock : 7987200;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        chip.reset();
    }
};

}  // namespace

extern "C" {

YmfmOpl3State *modtrak_ymfm_opl3_create(uint32_t sample_rate) {
    try {
        return new (std::nothrow) YmfmOpl3State(sample_rate);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_opl3_destroy(YmfmOpl3State *state) {
    delete state;
}

void modtrak_ymfm_opl3_reset(YmfmOpl3State *state, uint32_t sample_rate) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate);
    } catch (...) {
    }
}

void modtrak_ymfm_opl3_write(YmfmOpl3State *state, uint16_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        if (reg < 0x100) {
            state->chip.write_address(static_cast<uint8_t>(reg & 0xff));
        } else {
            state->chip.write_address_hi(static_cast<uint8_t>(reg & 0xff));
        }
        state->chip.write_data(val);
    } catch (...) {
    }
}

void modtrak_ymfm_opl3_generate(YmfmOpl3State *state, int16_t *out_l, int16_t *out_r) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate(&state->prev);
            state->chip.generate(&state->curr);
            state->phase = 0.0;
            state->primed = true;
        }
        const double l = static_cast<double>(state->prev.data[0])
            + (static_cast<double>(state->curr.data[0]) - static_cast<double>(state->prev.data[0]))
                * state->phase;
        const double r = static_cast<double>(state->prev.data[1])
            + (static_cast<double>(state->curr.data[1]) - static_cast<double>(state->prev.data[1]))
                * state->phase;
        *out_l = clamp_i16(l);
        *out_r = clamp_i16(r);

        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            state->chip.generate(&state->curr);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
    }
}

}  // extern "C"

namespace {

struct ModTrakYm2612 final : public ymfm::ym2612 {
    using ymfm::ym2612::ym2612;

    void generate_with_channels(output_data *out, int16_t chan_out[6], uint8_t mute_mask) {
        m_fm.clock(fm_engine::ALL_CHANNELS);
        out->clear();
        output_data temp;
        int const last_fm_channel = m_dac_enable ? 5 : 6;
        for (int chan = 0; chan < last_fm_channel; chan++) {
            m_fm.output(temp.clear(), 5, 256, 1u << chan);
            bool const muted = (mute_mask & (1u << chan)) != 0;
            if (muted) {
                chan_out[chan] = 0;
            } else {
                chan_out[chan] = clamp_i16(static_cast<double>(temp.data[0] + temp.data[1]) * 16.0);
                out->data[0] += dac_discontinuity(temp.data[0]);
                out->data[1] += dac_discontinuity(temp.data[1]);
            }
        }
        if (m_dac_enable) {
            int32_t const dacval = dac_discontinuity(int16_t(m_dac_data << 7) >> 7);
            bool const muted = (mute_mask & (1u << 5)) != 0;
            if (muted) {
                chan_out[5] = 0;
            } else {
                chan_out[5] = clamp_i16(static_cast<double>(dacval) * 32.0);
                out->data[0] += m_fm.regs().ch_output_0(0x102) ? dacval : dac_discontinuity(0);
                out->data[1] += m_fm.regs().ch_output_1(0x102) ? dacval : dac_discontinuity(0);
            }
        }
        out->data[0] = (out->data[0] * 128) * 64 / (6 * 65);
        out->data[1] = (out->data[1] * 128) * 64 / (6 * 65);
    }
};

struct YmfmYm2612State final : public ymfm::ymfm_interface {
    ModTrakYm2612 chip;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    uint8_t mute_mask;
    ModTrakYm2612::output_data prev;
    ModTrakYm2612::output_data curr;
    int16_t prev_ch[6];
    int16_t curr_ch[6];

    YmfmYm2612State(uint32_t rate, uint32_t clk)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clk > 0 ? clk : 7670454),
          step(1.0),
          phase(0.0),
          primed(false),
          mute_mask(0),
          prev{},
          curr{},
          prev_ch{},
          curr_ch{} {
        reset(sample_rate, clock_hz);
    }

    void reset(uint32_t rate, uint32_t clk) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clk > 0 ? clk : 7670454;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        std::fill(std::begin(prev_ch), std::end(prev_ch), int16_t{0});
        std::fill(std::begin(curr_ch), std::end(curr_ch), int16_t{0});
        chip.reset();
    }
};

struct ModTrakYm2413 final : public ymfm::ym2413 {
    using ymfm::ym2413::ym2413;

    void generate_with_channels(output_data *out, int16_t chan_out[9], uint16_t mute_mask) {
        m_fm.clock(fm_engine::ALL_CHANNELS);
        out->clear();
        output_data temp;
        for (int chan = 0; chan < 9; chan++) {
            m_fm.output(temp.clear(), 5, 256, 1u << chan);
            bool const muted = (mute_mask & (1u << chan)) != 0;
            if (muted) {
                chan_out[chan] = 0;
            } else {
                chan_out[chan] = clamp_i16(static_cast<double>(temp.data[0] + temp.data[1]) * 16.0);
                out->data[0] += temp.data[0];
                out->data[1] += temp.data[1];
            }
        }
        out->data[0] = (out->data[0] * 128) / 9;
        out->data[1] = (out->data[1] * 128) / 9;
    }
};

struct YmfmYm2413State final : public ymfm::ymfm_interface {
    ModTrakYm2413 chip;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    uint16_t mute_mask;
    ModTrakYm2413::output_data prev;
    ModTrakYm2413::output_data curr;
    int16_t prev_ch[9];
    int16_t curr_ch[9];

    YmfmYm2413State(uint32_t rate, uint32_t clk)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clk > 0 ? clk : 3579545),
          step(1.0),
          phase(0.0),
          primed(false),
          mute_mask(0),
          prev{},
          curr{},
          prev_ch{},
          curr_ch{} {
        reset(sample_rate, clock_hz);
    }

    void reset(uint32_t rate, uint32_t clk) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clk > 0 ? clk : 3579545;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        std::fill(std::begin(prev_ch), std::end(prev_ch), int16_t{0});
        std::fill(std::begin(curr_ch), std::end(curr_ch), int16_t{0});
        chip.reset();
    }
};

}  // namespace

extern "C" {

YmfmYm2612State *modtrak_ymfm_ym2612_create(uint32_t sample_rate, uint32_t clock_hz) {
    try {
        return new (std::nothrow) YmfmYm2612State(sample_rate, clock_hz);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym2612_destroy(YmfmYm2612State *state) {
    delete state;
}

void modtrak_ymfm_ym2612_reset(YmfmYm2612State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2612_write(YmfmYm2612State *state, uint8_t port, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        if (port == 0) {
            state->chip.write_address(reg);
            state->chip.write_data(val);
        } else {
            state->chip.write_address_hi(reg);
            state->chip.write_data_hi(val);
        }
    } catch (...) {
    }
}

void modtrak_ymfm_ym2612_set_mute_mask(YmfmYm2612State *state, uint8_t mute_mask) {
    if (state) {
        state->mute_mask = mute_mask & 0x3f;
    }
}

void modtrak_ymfm_ym2612_generate(
    YmfmYm2612State *state,
    int16_t *out_l,
    int16_t *out_r,
    int16_t *out_ch6
) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate_with_channels(&state->prev, state->prev_ch, state->mute_mask);
            state->chip.generate_with_channels(&state->curr, state->curr_ch, state->mute_mask);
            state->phase = 0.0;
            state->primed = true;
        }
        const double l = static_cast<double>(state->prev.data[0])
            + (static_cast<double>(state->curr.data[0]) - static_cast<double>(state->prev.data[0]))
                * state->phase;
        const double r = static_cast<double>(state->prev.data[1])
            + (static_cast<double>(state->curr.data[1]) - static_cast<double>(state->prev.data[1]))
                * state->phase;
        *out_l = clamp_i16(l);
        *out_r = clamp_i16(r);
        if (out_ch6) {
            for (int c = 0; c < 6; c++) {
                const double ch = static_cast<double>(state->prev_ch[c])
                    + (static_cast<double>(state->curr_ch[c]) - static_cast<double>(state->prev_ch[c]))
                        * state->phase;
                out_ch6[c] = clamp_i16(ch);
            }
        }
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            std::copy(std::begin(state->curr_ch), std::end(state->curr_ch), std::begin(state->prev_ch));
            state->chip.generate_with_channels(&state->curr, state->curr_ch, state->mute_mask);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
        if (out_ch6) {
            std::fill(out_ch6, out_ch6 + 6, int16_t{0});
        }
    }
}

YmfmYm2413State *modtrak_ymfm_ym2413_create(uint32_t sample_rate, uint32_t clock_hz) {
    try {
        return new (std::nothrow) YmfmYm2413State(sample_rate, clock_hz);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym2413_destroy(YmfmYm2413State *state) {
    delete state;
}

void modtrak_ymfm_ym2413_reset(YmfmYm2413State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2413_write(YmfmYm2413State *state, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        state->chip.write_address(reg);
        state->chip.write_data(val);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2413_set_mute_mask(YmfmYm2413State *state, uint16_t mute_mask) {
    if (state) {
        state->mute_mask = mute_mask & 0x01ff;
    }
}

void modtrak_ymfm_ym2413_generate(
    YmfmYm2413State *state,
    int16_t *out_l,
    int16_t *out_r,
    int16_t *out_ch9
) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate_with_channels(&state->prev, state->prev_ch, state->mute_mask);
            state->chip.generate_with_channels(&state->curr, state->curr_ch, state->mute_mask);
            state->phase = 0.0;
            state->primed = true;
        }
        const double l = static_cast<double>(state->prev.data[0])
            + (static_cast<double>(state->curr.data[0]) - static_cast<double>(state->prev.data[0]))
                * state->phase;
        const double r = static_cast<double>(state->prev.data[1])
            + (static_cast<double>(state->curr.data[1]) - static_cast<double>(state->prev.data[1]))
                * state->phase;
        *out_l = clamp_i16(l);
        *out_r = clamp_i16(r);
        if (out_ch9) {
            for (int c = 0; c < 9; c++) {
                const double ch = static_cast<double>(state->prev_ch[c])
                    + (static_cast<double>(state->curr_ch[c]) - static_cast<double>(state->prev_ch[c]))
                        * state->phase;
                out_ch9[c] = clamp_i16(ch);
            }
        }
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            std::copy(std::begin(state->curr_ch), std::end(state->curr_ch), std::begin(state->prev_ch));
            state->chip.generate_with_channels(&state->curr, state->curr_ch, state->mute_mask);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
        if (out_ch9) {
            std::fill(out_ch9, out_ch9 + 9, int16_t{0});
        }
    }
}

YmfmYm2151State *modtrak_ymfm_ym2151_create(uint32_t sample_rate, uint32_t clock_hz) {
    try {
        return new (std::nothrow) YmfmYm2151State(sample_rate, clock_hz);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym2151_destroy(YmfmYm2151State *state) {
    delete state;
}

void modtrak_ymfm_ym2151_reset(YmfmYm2151State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2151_write(YmfmYm2151State *state, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        state->chip.write_address(reg);
        state->chip.write_data(val);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2151_generate(YmfmYm2151State *state, int16_t *out_l, int16_t *out_r) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate(&state->prev, 1);
            state->chip.generate(&state->curr, 1);
            state->phase = 0.0;
            state->primed = true;
        }
        const double l = static_cast<double>(state->prev.data[0])
            + (static_cast<double>(state->curr.data[0]) - static_cast<double>(state->prev.data[0]))
                * state->phase;
        const double r = static_cast<double>(state->prev.data[1])
            + (static_cast<double>(state->curr.data[1]) - static_cast<double>(state->prev.data[1]))
                * state->phase;
        *out_l = clamp_i16(l);
        *out_r = clamp_i16(r);
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            state->chip.generate(&state->curr, 1);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
    }
}

YmfmYm2608State *modtrak_ymfm_ym2608_create(uint32_t sample_rate, uint32_t clock_hz) {
    try {
        return new (std::nothrow) YmfmYm2608State(sample_rate, clock_hz);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym2608_destroy(YmfmYm2608State *state) {
    delete state;
}

void modtrak_ymfm_ym2608_reset(YmfmYm2608State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2608_write(YmfmYm2608State *state, uint8_t port, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        if (port == 0) {
            state->chip.write_address(reg);
            state->chip.write_data(val);
        } else {
            state->chip.write_address_hi(reg);
            state->chip.write_data_hi(val);
        }
    } catch (...) {
    }
}

void modtrak_ymfm_ym2608_write_rom(
    YmfmYm2608State *state,
    uint8_t which,
    uint32_t total_size,
    uint32_t offset,
    const uint8_t *data,
    size_t len) {
    if (!state) {
        return;
    }
    try {
        state->write_rom(which, total_size, offset, data, len);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2608_generate(YmfmYm2608State *state, int16_t *out_l, int16_t *out_r) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate(&state->prev, 1);
            state->chip.generate(&state->curr, 1);
            state->phase = 0.0;
            state->primed = true;
        }
        const double l_prev = static_cast<double>(state->prev.data[0]) + static_cast<double>(state->prev.data[2]);
        const double l_curr = static_cast<double>(state->curr.data[0]) + static_cast<double>(state->curr.data[2]);
        const double r_prev = static_cast<double>(state->prev.data[1]) + static_cast<double>(state->prev.data[2]);
        const double r_curr = static_cast<double>(state->curr.data[1]) + static_cast<double>(state->curr.data[2]);
        *out_l = clamp_i16(l_prev + (l_curr - l_prev) * state->phase);
        *out_r = clamp_i16(r_prev + (r_curr - r_prev) * state->phase);
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            state->chip.generate(&state->curr, 1);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
    }
}

}  // extern "C"

namespace {

struct ModTrakYm3812 final : public ymfm::ym3812 {
    using ymfm::ym3812::ym3812;
    void sample_channels(int16_t *out, int count) {
        output_data temp;
        const int n = std::min(count, 9);
        for (int ch = 0; ch < n; ++ch) {
            m_fm.output(temp.clear(), 1, 32767, 1u << ch);
            out[ch] = clamp_i16(static_cast<double>(temp.data[0]));
        }
    }
};

struct YmfmYm3812State final : public ymfm::ymfm_interface {
    ModTrakYm3812 chip;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    ymfm::ym3812::output_data prev;
    ymfm::ym3812::output_data curr;

    YmfmYm3812State(uint32_t rate, uint32_t clock)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clock > 0 ? clock : 3579545),
          step(1.0),
          phase(0.0),
          primed(false),
          prev{},
          curr{} {
        reset(sample_rate, clock_hz);
    }

    void reset(uint32_t rate, uint32_t clock) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clock > 0 ? clock : 3579545;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        chip.reset();
    }
};

struct ModTrakYm2203 final : public ymfm::ym2203 {
    using ymfm::ym2203::ym2203;
    void sample_channels(int16_t *out, int count) {
        fm_engine::output_data temp;
        const int n = std::min(count, 3);
        for (int ch = 0; ch < n; ++ch) {
            m_fm.output(temp.clear(), 0, 32767, 1u << ch);
            out[ch] = clamp_i16(static_cast<double>(temp.data[0]));
        }
    }
};

struct YmfmYm2203State final : public ymfm::ymfm_interface {
    ModTrakYm2203 chip;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    ymfm::ym2203::output_data prev;
    ymfm::ym2203::output_data curr;

    YmfmYm2203State(uint32_t rate, uint32_t clock)
        : ymfm::ymfm_interface(),
          chip(*this),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clock > 0 ? clock : 3579545),
          step(1.0),
          phase(0.0),
          primed(false),
          prev{},
          curr{} {
        reset(sample_rate, clock_hz);
    }

    void reset(uint32_t rate, uint32_t clock) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clock > 0 ? clock : 3579545;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        chip.reset();
    }
};

}  // namespace

extern "C" {

YmfmYm3812State *modtrak_ymfm_ym3812_create(uint32_t sample_rate, uint32_t clock_hz) {
    try {
        return new (std::nothrow) YmfmYm3812State(sample_rate, clock_hz);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym3812_destroy(YmfmYm3812State *state) {
    delete state;
}

void modtrak_ymfm_ym3812_reset(YmfmYm3812State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym3812_write(YmfmYm3812State *state, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        state->chip.write_address(reg);
        state->chip.write_data(val);
    } catch (...) {
    }
}

void modtrak_ymfm_ym3812_generate(YmfmYm3812State *state, int16_t *out_l, int16_t *out_r) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate(&state->prev, 1);
            state->chip.generate(&state->curr, 1);
            state->phase = 0.0;
            state->primed = true;
        }
        const double p = static_cast<double>(state->prev.data[0]);
        const double c = static_cast<double>(state->curr.data[0]);
        const int16_t s = clamp_i16(p + (c - p) * state->phase);
        *out_l = s;
        *out_r = s;
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            state->chip.generate(&state->curr, 1);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
    }
}

YmfmYm2203State *modtrak_ymfm_ym2203_create(uint32_t sample_rate, uint32_t clock_hz) {
    try {
        return new (std::nothrow) YmfmYm2203State(sample_rate, clock_hz);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym2203_destroy(YmfmYm2203State *state) {
    delete state;
}

void modtrak_ymfm_ym2203_reset(YmfmYm2203State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2203_write(YmfmYm2203State *state, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        state->chip.write_address(reg);
        state->chip.write_data(val);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2203_generate(YmfmYm2203State *state, int16_t *out_l, int16_t *out_r) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate(&state->prev, 1);
            state->chip.generate(&state->curr, 1);
            state->phase = 0.0;
            state->primed = true;
        }
        double p = static_cast<double>(state->prev.data[0]);
        double c = static_cast<double>(state->curr.data[0]);
        for (uint32_t i = 1; i < ymfm::ym2203::OUTPUTS; ++i) {
            p += static_cast<double>(state->prev.data[i]);
            c += static_cast<double>(state->curr.data[i]);
        }
        const int16_t s = clamp_i16(p + (c - p) * state->phase);
        *out_l = s;
        *out_r = s;
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            state->chip.generate(&state->curr, 1);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
    }
}

}  // extern "C"

namespace {

struct ModTrakYm2610 final : public ymfm::ym2610 {
    using ymfm::ym2610::ym2610;
    void sample_channels(int16_t *out, int count, bool is_b) {
        fm_engine::output_data temp;
        const int n = std::min(count, is_b ? 6 : 4);
        for (int ch = 0; ch < n; ++ch) {
            const uint32_t mask = is_b ? (1u << ch) : (1u << ((ch / 2) * 3 + (ch % 2) + 1));
            m_fm.output(temp.clear(), 1, 32767, mask);
            out[ch] = clamp_i16(static_cast<double>(temp.data[0] + temp.data[1]) * 0.5);
        }
    }
};

struct YmfmYm2610State final : public ymfm::ymfm_interface {
    static constexpr size_t MAX_ROM_BYTES = 16 * 1024 * 1024;
    ModTrakYm2610 chip;
    bool is_b_variant;
    uint32_t sample_rate;
    uint32_t clock_hz;
    double step;
    double phase;
    bool primed;
    ymfm::ym2610::output_data prev;
    ymfm::ym2610::output_data curr;
    std::vector<uint8_t> adpcm_a_rom;
    std::vector<uint8_t> adpcm_b_rom;

    YmfmYm2610State(uint32_t rate, uint32_t clock, bool is_b)
        : ymfm::ymfm_interface(),
          chip(*this, is_b ? 0x3f : 0x36),
          is_b_variant(is_b),
          sample_rate(rate > 0 ? rate : 44100),
          clock_hz(clock > 0 ? clock : 8000000),
          step(1.0),
          phase(0.0),
          primed(false),
          prev{},
          curr{},
          adpcm_a_rom{},
          adpcm_b_rom{} {
        reset(sample_rate, clock_hz);
    }

    uint8_t ymfm_external_read(ymfm::access_class type, uint32_t address) override {
        const auto &rom = (type == ymfm::ACCESS_ADPCM_A) ? adpcm_a_rom : adpcm_b_rom;
        if (type != ymfm::ACCESS_ADPCM_A && type != ymfm::ACCESS_ADPCM_B) {
            return 0;
        }
        return address < rom.size() ? rom[address] : 0;
    }

    void write_rom(uint8_t which, uint32_t total_size, uint32_t offset, const uint8_t *data, size_t len) {
        auto &rom = (which == 0) ? adpcm_a_rom : adpcm_b_rom;
        const size_t wanted = std::min(
            static_cast<size_t>(std::max<uint64_t>(total_size, static_cast<uint64_t>(offset) + len)),
            MAX_ROM_BYTES);
        if (wanted > rom.size()) {
            rom.resize(wanted, 0);
        }
        if (data && offset < rom.size()) {
            const size_t copy_len = std::min(len, rom.size() - offset);
            std::memcpy(rom.data() + offset, data, copy_len);
        }
    }

    void reset(uint32_t rate, uint32_t clock) {
        sample_rate = rate > 0 ? rate : 44100;
        clock_hz = clock > 0 ? clock : 8000000;
        const uint32_t native_rate = chip.sample_rate(clock_hz);
        step = static_cast<double>(native_rate) / static_cast<double>(sample_rate);
        phase = 0.0;
        primed = false;
        prev = {};
        curr = {};
        chip.reset();
    }
};

}  // namespace

extern "C" {

YmfmYm2610State *modtrak_ymfm_ym2610_create(uint32_t sample_rate, uint32_t clock_hz, uint8_t is_b) {
    try {
        return new (std::nothrow) YmfmYm2610State(sample_rate, clock_hz, is_b != 0);
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfm_ym2610_destroy(YmfmYm2610State *state) {
    delete state;
}

void modtrak_ymfm_ym2610_reset(YmfmYm2610State *state, uint32_t sample_rate, uint32_t clock_hz) {
    if (!state) {
        return;
    }
    try {
        state->reset(sample_rate, clock_hz);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2610_write(YmfmYm2610State *state, uint8_t port, uint8_t reg, uint8_t val) {
    if (!state) {
        return;
    }
    try {
        if (port == 0) {
            state->chip.write_address(reg);
            state->chip.write_data(val);
        } else {
            state->chip.write_address_hi(reg);
            state->chip.write_data_hi(val);
        }
    } catch (...) {
    }
}

void modtrak_ymfm_ym2610_write_rom(
    YmfmYm2610State *state,
    uint8_t which,
    uint32_t total_size,
    uint32_t offset,
    const uint8_t *data,
    size_t len) {
    if (!state) {
        return;
    }
    try {
        state->write_rom(which, total_size, offset, data, len);
    } catch (...) {
    }
}

void modtrak_ymfm_ym2610_generate(YmfmYm2610State *state, int16_t *out_l, int16_t *out_r) {
    if (!state || !out_l || !out_r) {
        return;
    }
    try {
        if (!state->primed) {
            state->chip.generate(&state->prev, 1);
            state->chip.generate(&state->curr, 1);
            state->phase = 0.0;
            state->primed = true;
        }
        const double l_prev = static_cast<double>(state->prev.data[0]) + static_cast<double>(state->prev.data[2]);
        const double l_curr = static_cast<double>(state->curr.data[0]) + static_cast<double>(state->curr.data[2]);
        const double r_prev = static_cast<double>(state->prev.data[1]) + static_cast<double>(state->prev.data[2]);
        const double r_curr = static_cast<double>(state->curr.data[1]) + static_cast<double>(state->curr.data[2]);
        *out_l = clamp_i16(l_prev + (l_curr - l_prev) * state->phase);
        *out_r = clamp_i16(r_prev + (r_curr - r_prev) * state->phase);
        state->phase += state->step;
        while (state->phase >= 1.0) {
            state->prev = state->curr;
            state->chip.generate(&state->curr, 1);
            state->phase -= 1.0;
        }
    } catch (...) {
        *out_l = 0;
        *out_r = 0;
    }
}

void modtrak_ymfm_opl3_sample_channels(YmfmOpl3State *state, int16_t *out, int count) {
    if (state && out && count > 0) {
        state->chip.sample_channels(out, count);
    }
}

void modtrak_ymfm_ym2151_sample_channels(YmfmYm2151State *state, int16_t *out, int count) {
    if (state && out && count > 0) {
        state->chip.sample_channels(out, count);
    }
}

void modtrak_ymfm_ym2608_sample_channels(YmfmYm2608State *state, int16_t *out, int count) {
    if (state && out && count > 0) {
        state->chip.sample_channels(out, count);
    }
}

void modtrak_ymfm_ym3812_sample_channels(YmfmYm3812State *state, int16_t *out, int count) {
    if (state && out && count > 0) {
        state->chip.sample_channels(out, count);
    }
}

void modtrak_ymfm_ym2203_sample_channels(YmfmYm2203State *state, int16_t *out, int count) {
    if (state && out && count > 0) {
        state->chip.sample_channels(out, count);
    }
}

void modtrak_ymfm_ym2610_sample_channels(YmfmYm2610State *state, int16_t *out, int count) {
    if (state && out && count > 0) {
        state->chip.sample_channels(out, count, state->is_b_variant);
    }
}

}  // extern "C"
