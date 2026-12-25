#include <algorithm>
#include <cstdint>
#include <limits>
#include <new>
#include <vector>

#if defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-parameter"
#endif
#include "player.h"
#if defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic pop
#endif

struct ModtrakYmfMidi {
    OPLPlayer player;
    std::vector<float> interleaved;

    explicit ModtrakYmfMidi(int num_chips)
        : player(num_chips > 0 ? num_chips : 4, OPLPlayer::ChipOPL3) {}
};

extern "C" {

ModtrakYmfMidi *modtrak_ymfmidi_create(
    long rate,
    int num_chips,
    const uint8_t *patch_data,
    size_t patch_len
) {
    if (rate <= 0 || !patch_data || patch_len == 0) {
        return nullptr;
    }
    try {
        auto *dev = new (std::nothrow) ModtrakYmfMidi(num_chips);
        if (!dev) {
            return nullptr;
        }
        dev->player.setSampleRate(static_cast<uint32_t>(rate));
        dev->player.setGain(1.0);
        if (!dev->player.loadPatches(patch_data, patch_len)) {
            delete dev;
            return nullptr;
        }
        dev->player.reset();
        return dev;
    } catch (...) {
        return nullptr;
    }
}

void modtrak_ymfmidi_destroy(ModtrakYmfMidi *dev) {
    delete dev;
}

void modtrak_ymfmidi_reset(ModtrakYmfMidi *dev, const uint8_t *patch_data, size_t patch_len) {
    if (!dev) {
        return;
    }
    try {
        dev->player.reset();
        if (patch_data && patch_len > 0) {
            (void)dev->player.loadPatches(patch_data, patch_len);
        }
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_note_on(ModtrakYmfMidi *dev, uint8_t ch, uint8_t note, uint8_t vel) {
    if (!dev) {
        return;
    }
    try {
        dev->player.midiNoteOn(ch & 0x0f, note & 0x7f, vel & 0x7f);
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_note_off(ModtrakYmfMidi *dev, uint8_t ch, uint8_t note) {
    if (!dev) {
        return;
    }
    try {
        dev->player.midiNoteOff(ch & 0x0f, note & 0x7f);
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_note_aftertouch(ModtrakYmfMidi *dev, uint8_t ch, uint8_t note, uint8_t val) {
    if (!dev) {
        return;
    }
    try {
        dev->player.midiEvent(static_cast<uint8_t>(0xA0 | (ch & 0x0f)), note & 0x7f, val & 0x7f);
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_controller(ModtrakYmfMidi *dev, uint8_t ch, uint8_t ctrl, uint8_t val) {
    if (!dev) {
        return;
    }
    try {
        const uint8_t c = ch & 0x0f;
        const uint8_t cc = ctrl & 0x7f;
        if (cc == 120 || cc == 123) {
            for (uint8_t note = 0; note < 128; ++note) {
                dev->player.midiNoteOff(c, note);
            }
            return;
        }
        dev->player.midiControlChange(c, cc, val & 0x7f);
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_patch(ModtrakYmfMidi *dev, uint8_t ch, uint8_t patch) {
    if (!dev) {
        return;
    }
    try {
        dev->player.midiProgramChange(ch & 0x0f, patch & 0x7f);
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_channel_aftertouch(ModtrakYmfMidi *dev, uint8_t ch, uint8_t val) {
    if (!dev) {
        return;
    }
    try {
        dev->player.midiEvent(static_cast<uint8_t>(0xD0 | (ch & 0x0f)), val & 0x7f, 0);
    } catch (...) {
    }
}

void modtrak_ymfmidi_rt_pitch_bend(ModtrakYmfMidi *dev, uint8_t ch, uint8_t msb, uint8_t lsb) {
    if (!dev) {
        return;
    }
    try {
        dev->player.midiEvent(
            static_cast<uint8_t>(0xE0 | (ch & 0x0f)),
            lsb & 0x7f,
            msb & 0x7f
        );
    } catch (...) {
    }
}

int modtrak_ymfmidi_generate_f32(ModtrakYmfMidi *dev, int frames, float *out_l, float *out_r) {
    if (!dev || !out_l || !out_r || frames <= 0 || frames > (std::numeric_limits<int>::max() / 2)) {
        return 0;
    }
    try {
        const size_t nframes = static_cast<size_t>(frames);
        const size_t needed = nframes * 2;
        if (dev->interleaved.size() < needed) {
            dev->interleaved.resize(needed);
        }
        dev->player.generate(dev->interleaved.data(), static_cast<unsigned>(nframes));
        for (size_t i = 0; i < nframes; ++i) {
            out_l[i] = std::clamp(dev->interleaved[i * 2], -1.0f, 1.0f);
            out_r[i] = std::clamp(dev->interleaved[i * 2 + 1], -1.0f, 1.0f);
        }
        return frames;
    } catch (...) {
        return 0;
    }
}

}  // extern "C"
