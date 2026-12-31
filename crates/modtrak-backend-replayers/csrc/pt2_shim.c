#include "auth_abi.h"

#include <ctype.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "pt2_header.h"
#include "pt2_config.h"
#include "pt2_structs.h"
#include "pt2_audio.h"
#include "pt2_paula.h"
#include "pt2_replayer.h"
#include "pt2_tables.h"
#include "pt2_downsample2x.h"
#include "pt2_visuals_sync.h"
#include "modloaders/pt2_load_mod15.h"
#include "modloaders/pt2_load_mod31.h"

/* Headless globals expected by vendored pt2-clone units (prefixed via pt2_prefix.h). */
config_t config;
audio_t audio;
keyb_t keyb;
mouse_t mouse;
video_t video;
editor_t editor;
diskop_t diskop;
cursor_t cursor;
ui_t ui;
textEdit_t textEdit;
module_t *song = NULL;

void lockAudio(void) { audio.locked = true; }
void unlockAudio(void) { audio.locked = false; }
void resetAudioDither(void) {}
void setLEDFilter(bool state) {
    audio.ledFilterEnabled = state;
    paulaWriteByte(0xBFE001, state ? 2 : 0);
}
void setSyncTickTimeLen(uint32_t timeLenInt, uint64_t timeLenFrac) {
    (void)timeLenInt;
    (void)timeLenFrac;
}
void setVisualsDMACON(uint16_t bits) { (void)bits; }
void setVisualsVolume(int32_t ch, uint16_t vol) { (void)ch; (void)vol; }
void setVisualsPeriod(int32_t ch, uint16_t period) { (void)ch; (void)period; }
void setVisualsLength(int32_t ch, uint16_t len) { (void)ch; (void)len; }
void setVisualsDataPtr(int32_t ch, const int8_t *src) { (void)ch; (void)src; }
void pointerSetMode(uint8_t pointerMode, bool carry) { (void)pointerMode; (void)carry; }
void pointerSetModeThreadSafe(uint8_t pointerMode, bool carry) { (void)pointerMode; (void)carry; }
void displayErrorMsg(const char *msg) { (void)msg; }
void statusOutOfMemory(void) {}
void posEdClearNames(void) {}
void renderMuteButtons(void) {}
void updateCurrSample(void) {}
void updateCursorPos(void) {}

#define PT2_RENDER_CHUNK 512

typedef struct ModtrakPt2State {
    uint32_t sample_rate;
    uint32_t num_patterns;
    uint32_t num_samples;
    uint8_t is_mod15;
    int32_t cur_order;
    int32_t cur_pattern;
    int32_t cur_row;
    int32_t cur_speed;
    int32_t cur_bpm;
    uint32_t tick_samples_left;
    uint8_t stop_after_tick;
    uint8_t ended;
    uint8_t vu[PAULA_VOICES];
    uint8_t prev_visit[128 * MOD_ROWS];
    double tempo_factor;
    int32_t led_mode;
    int32_t loop_forever;
    int32_t stereo_separation;
    float tmp_l[PT2_RENDER_CHUNK * 2];
    float tmp_r[PT2_RENDER_CHUNK * 2];
} ModtrakPt2State;

static void build_bpm_table(uint32_t output_rate, double tempo_factor, bool ntsc) {
    const double d_rate = (double)output_rate;
    const double scale = (tempo_factor > 0.0) ? tempo_factor : 1.0;
    const double ntsc_mul = ntsc ? (60.0 / 50.0) : 1.0;
    for (int32_t bpm = MIN_BPM; bpm <= MAX_BPM; bpm++) {
        double hz = ciaBpm2Hz(bpm) * ntsc_mul * scale;
        double d_spt = (hz > 0.0) ? (d_rate / hz) : (d_rate / 50.0);
        double d_floor = floor(d_spt);
        double d_frac = d_spt - d_floor;
        uint64_t frac = (uint64_t)((d_frac * (double)BPM_FRAC_SCALE) + 0.5);
        uint32_t int_part = (uint32_t)d_floor;
        if (frac >= BPM_FRAC_SCALE) {
            int_part++;
            frac -= BPM_FRAC_SCALE;
        }
        int32_t idx = bpm - MIN_BPM;
        audio.samplesPerTickIntTab[idx] = int_part;
        audio.samplesPerTickFracTab[idx] = frac;
    }
}

static int32_t resolve_current_bpm(void) {
    uint32_t i_val = audio.samplesPerTickInt;
    uint64_t f_val = audio.samplesPerTickFrac;
    for (int32_t i = 0; i <= (MAX_BPM - MIN_BPM); i++) {
        if (audio.samplesPerTickIntTab[i] == i_val &&
            audio.samplesPerTickFracTab[i] == f_val) {
            return MIN_BPM + i;
        }
    }
    return song ? song->currBPM : 125;
}

static bool has_non_mod_header_magic(const uint8_t *data, size_t len) {
    if (len >= 4 && memcmp(data, "IMPM", 4) == 0) return true;
    if (len >= 17 && memcmp(data, "Extended Module: ", 17) == 0) return true;
    if (len >= 48 && memcmp(data + 44, "SCRM", 4) == 0) return true;
    if (len >= 4 && memcmp(data, "MThd", 4) == 0) return true;
    if (len >= 4 && memcmp(data, "RIFF", 4) == 0) return true;
    return false;
}

static bool parse_mod31_geometry(
    const uint8_t *data,
    size_t len,
    uint8_t *out_channels,
    uint32_t *out_num_patterns,
    size_t *out_needed_bytes
) {
    if (len < 1084 + 1024) return false;
    const uint8_t *id = &data[1080];
    uint8_t chn = 0;
    if (memcmp(id, "M.K.", 4) == 0 || memcmp(id, "M!K!", 4) == 0 ||
        memcmp(id, "NSMS", 4) == 0 || memcmp(id, "LARD", 4) == 0 ||
        memcmp(id, "PATT", 4) == 0 || memcmp(id, "FLT4", 4) == 0 ||
        memcmp(id, "N.T.", 4) == 0 || memcmp(id, "M&K!", 4) == 0 ||
        memcmp(id, "FEST", 4) == 0) {
        chn = 4;
    } else if (isdigit(id[0]) && id[1] == 'C' && id[2] == 'H' && id[3] == 'N') {
        chn = (uint8_t)(id[0] - '0');
    } else if (isdigit(id[0]) && isdigit(id[1]) && id[2] == 'C' && id[3] == 'H') {
        chn = (uint8_t)(((id[0] - '0') * 10) + (id[1] - '0'));
    } else {
        return false;
    }

    if (chn == 0 || chn > PAULA_VOICES) return false;

    uint8_t song_len = data[950];
    if (song_len == 0 || song_len > 129) return false;

    uint32_t max_pat = 0;
    for (size_t i = 0; i < 128; i++) {
        if (data[952 + i] > max_pat) max_pat = data[952 + i];
    }
    uint32_t num_pats = max_pat + 1;
    if (num_pats > MAX_PATTERNS) return false;

    size_t pat_bytes = (size_t)num_pats * MOD_ROWS * (size_t)chn * 4;
    if (1084 + pat_bytes > len) return false;

    size_t smp_bytes = 0;
    for (size_t i = 0; i < MOD_SAMPLES; i++) {
        const uint8_t *sh = &data[20 + i * 30];
        uint32_t slen = ((uint32_t)sh[22] << 8 | (uint32_t)sh[23]) * 2;
        smp_bytes += slen;
    }

    *out_channels = chn;
    *out_num_patterns = num_pats;
    *out_needed_bytes = 1084 + pat_bytes + smp_bytes;
    return true;
}

static bool parse_mod15_geometry(
    const uint8_t *data,
    size_t len,
    uint32_t *out_num_patterns,
    size_t *out_needed_bytes
) {
    if (len < 600 + 1024) return false;
    if (has_non_mod_header_magic(data, len)) return false;

    uint8_t song_len = data[470];
    uint8_t init_tempo = data[471];
    if (song_len == 0 || song_len > 128 || init_tempo > 220) return false;

    size_t smp_bytes = 0;
    for (size_t i = 0; i < 15; i++) {
        const uint8_t *sh = &data[20 + i * 30];
        uint8_t vol = sh[25];
        if (vol > 64) return false;
        uint32_t slen = ((uint32_t)sh[22] << 8 | (uint32_t)sh[23]) * 2;
        if (slen > 131070) return false;
        smp_bytes += slen;
    }
    if (smp_bytes == 0) return false;

    uint32_t max_pat = 0;
    for (size_t i = 0; i < 128; i++) {
        if (data[472 + i] > max_pat) max_pat = data[472 + i];
    }
    uint32_t num_pats = max_pat + 1;
    if (num_pats > MAX_PATTERNS) return false;

    size_t pat_bytes = (size_t)num_pats * MOD_ROWS * PAULA_VOICES * 4;
    if (600 + pat_bytes > len) return false;

    *out_num_patterns = num_pats;
    *out_needed_bytes = 600 + pat_bytes + smp_bytes;
    return true;
}

static void sanitize_loaded_module(module_t *m) {
    moduleSample_t *s = m->samples;
    for (int32_t i = 0; i < MOD_SAMPLES; i++, s++) {
        if (s->volume < 0) s->volume = 0;
        if (s->volume > 64) s->volume = 64;
        if (s->length < 0) s->length = 0;
        if (s->length > config.maxSampleLength) s->length = config.maxSampleLength;
        s->length &= ~1;
        if (s->loopStart < 0) s->loopStart = 0;
        s->loopStart &= ~1;
        if (s->loopLength < 2) s->loopLength = 2;
        s->loopLength &= ~1;
        if (s->loopStart >= s->length) {
            s->loopStart = 0;
            s->loopLength = 2;
        }
        if (s->loopStart + s->loopLength > s->length) {
            int32_t rem = (s->length - s->loopStart) & ~1;
            if (rem < 2) {
                s->loopStart = 0;
                s->loopLength = 2;
            } else {
                s->loopLength = rem;
            }
        }
    }
    if (m->header.songLength == 0) m->header.songLength = 1;
    if (m->header.songLength > 128) m->header.songLength = 128;
    initializeModuleChannels(m);
}

static void reset_engine_globals(uint32_t sample_rate) {
    memset(&config, 0, sizeof(config));
    memset(&audio, 0, sizeof(audio));
    memset(&keyb, 0, sizeof(keyb));
    memset(&mouse, 0, sizeof(mouse));
    memset(&video, 0, sizeof(video));
    memset(&editor, 0, sizeof(editor));
    memset(&diskop, 0, sizeof(diskop));
    memset(&cursor, 0, sizeof(cursor));
    memset(&ui, 0, sizeof(ui));
    memset(&textEdit, 0, sizeof(textEdit));

    config.maxSampleLength = 65534;
    config.amigaModel = MODEL_A1200;
    config.stereoSeparation = 50;
    config.soundFrequency = sample_rate;
    config.mod2WavOutputFreq = sample_rate;

    editor.timingMode = TEMPO_MODE_CIA;
    editor.initialTempo = 125;
    editor.initialSpeed = 6;
    editor.playMode = PLAY_MODE_NORMAL;
    editor.currMode = MODE_IDLE;

    audio.amigaModel = MODEL_A1200;
    audio.oversamplingFlag = true;
    audio.outputRate = sample_rate;
}

static void start_from_beginning(ModtrakPt2State *st) {
    paulaSetup((double)st->sample_rate * 2.0, config.amigaModel);
    setLEDFilter(false);
    clearDownsample2xStates();
    st->tempo_factor = 1.0;
    build_bpm_table(st->sample_rate, 1.0, false);

    editor.mod2WavOngoing = true;
    editor.pat2SmpOngoing = false;
    editor.abortMod2Wav = false;
    editor.stepPlayEnabled = false;
    editor.stepPlayBackwards = false;
    editor.playMode = PLAY_MODE_NORMAL;
    editor.currMode = MODE_PLAY;

    restartSong();
    if (song->header.initialTempo >= MIN_BPM &&
        song->header.initialTempo <= MAX_BPM &&
        song->header.initialTempo != 125) {
        modSetTempo(song->header.initialTempo, false);
        st->cur_bpm = song->header.initialTempo;
    } else {
        st->cur_bpm = 125;
    }

    audio.tickSampleCounterFrac = 0;
    st->tick_samples_left = 0;
    st->stop_after_tick = 0;
    st->ended = 0;
    st->cur_order = 0;
    st->cur_row = 0;
    st->cur_speed = song->speed;
    st->cur_pattern = (int32_t)song->header.patternTable[0];
    memset(st->vu, 0, sizeof(st->vu));
    memset(st->prev_visit, 0, sizeof(st->prev_visit));
}

ModtrakPt2State *modtrak_pt2_open(const uint8_t *data, size_t len, uint32_t sample_rate) {
    if (!data || len == 0 || sample_rate < 16000) {
        return NULL;
    }
    if (song != NULL) {
        modStop();
        modFree();
    }

    reset_engine_globals(sample_rate);
    extern uint8_t modtrak_pt2_ch_mute[PAULA_VOICES];
    extern uint8_t modtrak_pt2_smp_mute[32];
    memset(modtrak_pt2_ch_mute, 0, sizeof(modtrak_pt2_ch_mute));
    memset(modtrak_pt2_smp_mute, 0, sizeof(modtrak_pt2_smp_mute));

    uint8_t chn = 0;
    uint32_t num_pats = 0;
    size_t needed_bytes = 0;
    bool is_mod15 = false;

    if (len >= 1084 + 1024 && detectMod31((uint8_t *)data, (uint32_t)len)) {
        if (!parse_mod31_geometry(data, len, &chn, &num_pats, &needed_bytes)) {
            return NULL;
        }
    } else if (parse_mod15_geometry(data, len, &num_pats, &needed_bytes)) {
        is_mod15 = true;
    } else {
        return NULL;
    }

    size_t alloc_len = (len >= needed_bytes) ? len : needed_bytes;
    if (alloc_len > UINT32_MAX) {
        return NULL;
    }
    uint8_t *copy = (uint8_t *)calloc(1, alloc_len);
    if (!copy) {
        return NULL;
    }
    memcpy(copy, data, len);

    module_t *loaded = is_mod15
        ? loadMod15(copy, (uint32_t)alloc_len)
        : loadMod31(copy, (uint32_t)alloc_len);
    free(copy);

    if (!loaded) {
        return NULL;
    }

    sanitize_loaded_module(loaded);
    song = loaded;

    ModtrakPt2State *st = (ModtrakPt2State *)calloc(1, sizeof(ModtrakPt2State));
    if (!st) {
        modFree();
        return NULL;
    }
    st->sample_rate = sample_rate;
    st->num_patterns = num_pats;
    st->num_samples = is_mod15 ? 15U : 31U;
    st->is_mod15 = is_mod15 ? 1U : 0U;
    st->stereo_separation = 100;

    start_from_beginning(st);
    return st;
}

void modtrak_pt2_close(ModtrakPt2State *st) {
    if (song != NULL) {
        modStop();
        modFree();
    }
    free(st);
}

static void sync_tracking_and_vu(ModtrakPt2State *st) {
    int32_t order_cap = song->header.songLength;
    if (order_cap > 128) order_cap = 128;
    size_t limit = (size_t)order_cap * MOD_ROWS;
    for (size_t i = 0; i < limit; i++) {
        uint8_t cur = editor.rowVisitTable[i] ? 1U : 0U;
        if (cur && !st->prev_visit[i]) {
            st->cur_order = (int32_t)(i / MOD_ROWS);
            st->cur_row = (int32_t)(i % MOD_ROWS);
            st->cur_pattern = (int32_t)song->header.patternTable[st->cur_order];
            if (st->cur_pattern >= MAX_PATTERNS) {
                st->cur_pattern = MAX_PATTERNS - 1;
            }
        }
        st->prev_visit[i] = cur;
    }

    st->cur_speed = song->speed;
    st->cur_bpm = resolve_current_bpm();

    for (uint32_t c = 0; c < PAULA_VOICES; c++) {
        moduleChannel_t *ch = &song->channels[c];
        if ((ch->syncFlags & UPDATE_VUMETER) != 0) {
            ch->syncFlags &= (uint8_t)~UPDATE_VUMETER;
            int32_t v = (int32_t)ch->syncVuVolume;
            if (v < 0) v = 0;
            if (v > 64) v = 64;
            st->vu[c] = (uint8_t)((v * 255) / 64);
        } else {
            st->vu[c] = (st->vu[c] > 6) ? (uint8_t)(st->vu[c] - 6) : 0;
        }
    }
}

size_t modtrak_pt2_render(
    ModtrakPt2State *st,
    float *out_l,
    float *out_r,
    size_t frames,
    uint8_t *out_ended
) {
    if (!st || !song || !out_l || !out_r) {
        if (out_ended) *out_ended = 1;
        return 0;
    }
    if (st->ended) {
        if (out_ended) *out_ended = 1;
        return 0;
    }

    size_t produced = 0;
    while (produced < frames) {
        if (st->tick_samples_left == 0) {
            if (st->stop_after_tick) {
                st->ended = 1;
                break;
            }
            bool cont = tickReplayer();
            sync_tracking_and_vu(st);
            if (!cont || !editor.songPlaying) {
                st->stop_after_tick = 1;
            }

            uint32_t spt = audio.samplesPerTickInt;
            audio.tickSampleCounterFrac += audio.samplesPerTickFrac;
            if (audio.tickSampleCounterFrac >= BPM_FRAC_SCALE) {
                audio.tickSampleCounterFrac -= BPM_FRAC_SCALE;
                spt++;
            }
            st->tick_samples_left = (spt > 0) ? spt : 1;
        }

        size_t want = frames - produced;
        if (want > st->tick_samples_left) want = st->tick_samples_left;
        if (want > PT2_RENDER_CHUNK) want = PT2_RENDER_CHUNK;

        paulaGenerateSamples(st->tmp_l, st->tmp_r, (int32_t)(want * 2));
        /* Match standalone pt2-clone's default 20% stereoSeparation at ModTrak's
         * 100% width (60% main / 40% crossfeed), while keeping 0% = mono and
         * 200% = full hard Amiga LRRL separation. */
        float sep;
        if (st->stereo_separation <= 100) {
            sep = (float)st->stereo_separation * 0.002f;
        } else {
            sep = 0.2f + (float)(st->stereo_separation - 100) * 0.008f;
        }
        if (sep < 0.0f) sep = 0.0f;
        if (sep > 1.0f) sep = 1.0f;
        float main_gain = 0.5f * (1.0f + sep);
        float cross_gain = 0.5f * (1.0f - sep);
        for (size_t j = 0; j < want; j++) {
            float l = downsample2x_L(st->tmp_l[j * 2], st->tmp_l[j * 2 + 1]) * 0.5f;
            float r = downsample2x_R(st->tmp_r[j * 2], st->tmp_r[j * 2 + 1]) * 0.5f;
            out_l[produced + j] = l * main_gain + r * cross_gain;
            out_r[produced + j] = r * main_gain + l * cross_gain;
        }

        produced += want;
        st->tick_samples_left -= (uint32_t)want;
        if (st->tick_samples_left == 0 && st->stop_after_tick) {
            st->ended = 1;
            break;
        }
    }

    if (out_ended) *out_ended = st->ended;
    return produced;
}

void modtrak_pt2_meta(const ModtrakPt2State *st, ModtrakAuthMeta *out_meta) {
    if (!st || !song || !out_meta) return;
    memset(out_meta, 0, sizeof(*out_meta));
    snprintf(out_meta->title, sizeof(out_meta->title), "%.20s", song->header.name);
    snprintf(
        out_meta->format,
        sizeof(out_meta->format),
        "%s",
        st->is_mod15 ? "SoundTracker 15-sample (pt2-clone)" : "ProTracker MOD (pt2-clone)"
    );
    out_meta->channels = PAULA_VOICES;
    out_meta->samples = st->num_samples;
    out_meta->instruments = 0;
    out_meta->patterns = st->num_patterns;
    out_meta->orders = song->header.songLength;
}

void modtrak_pt2_pos(const ModtrakPt2State *st, ModtrakAuthPos *out_pos) {
    if (!st || !song || !out_pos) return;
    memset(out_pos, 0, sizeof(*out_pos));
    out_pos->order = st->cur_order;
    out_pos->pattern = st->cur_pattern;
    out_pos->row = st->cur_row;
    out_pos->speed = st->cur_speed;
    out_pos->tempo = st->cur_bpm;
    out_pos->global_volume = -1;
    int32_t active = 0;
    for (uint32_t c = 0; c < PAULA_VOICES; c++) {
        out_pos->channel_vu[c] = st->vu[c];
        if (st->vu[c] > 0) active++;
    }
    out_pos->playing_channels = active;
    out_pos->channel_vu_len = PAULA_VOICES;
    out_pos->ended = st->ended;
}

int32_t modtrak_pt2_order_pattern(const ModtrakPt2State *st, int32_t order) {
    if (!st || !song || order < 0 || order >= (int32_t)song->header.songLength) {
        return -1;
    }
    uint16_t pat = song->header.patternTable[order];
    if (pat >= st->num_patterns || !song->patterns[pat]) {
        return -1;
    }
    return (int32_t)pat;
}

static uint16_t period_to_modtrak_note(uint16_t period) {
    if (period == 0) return 0;
    int32_t best_idx = 0;
    int32_t best_diff = 1 << 30;
    for (int32_t i = 0; i < 36; i++) {
        int32_t diff = (int32_t)period - (int32_t)periodTable[i];
        if (diff < 0) diff = -diff;
        if (diff < best_diff) {
            best_diff = diff;
            best_idx = i;
        }
    }
    return (uint16_t)(49 + best_idx);
}

void modtrak_pt2_cell(
    const ModtrakPt2State *st,
    int32_t pattern,
    int32_t row,
    int32_t channel,
    ModtrakAuthCell *out_cell
) {
    if (!out_cell) return;
    memset(out_cell, 0, sizeof(*out_cell));
    if (!st || !song) return;
    if (pattern < 0 || pattern >= MAX_PATTERNS || !song->patterns[pattern]) return;
    if (row < 0 || row >= MOD_ROWS || channel < 0 || channel >= PAULA_VOICES) return;

    const note_t *n = &song->patterns[pattern][(row * PAULA_VOICES) + channel];
    out_cell->note = period_to_modtrak_note(n->period);
    out_cell->sample = n->sample;
    if (n->command != 0 || n->param != 0) {
        uint8_t cmd = n->command & 0x0F;
        out_cell->eff_char = (cmd < 10) ? (uint8_t)('0' + cmd) : (uint8_t)('A' + (cmd - 10));
        out_cell->eff_param = n->param;
    }
}

extern uint8_t modtrak_pt2_ch_mute[PAULA_VOICES];
extern float modtrak_pt2_ch_vol[PAULA_VOICES];
extern float modtrak_pt2_ch_pan[PAULA_VOICES];
uint8_t modtrak_pt2_smp_mute[32] = { 0 };

void modtrak_pt2_set_channel_mix(ModtrakPt2State *st, int32_t ch, int32_t mute, float vol, float pan) {
    (void)st;
    if (ch < 0 || ch >= PAULA_VOICES) return;
    modtrak_pt2_ch_mute[ch] = mute ? 1 : 0;
    modtrak_pt2_ch_vol[ch] = (vol < 0.0f) ? 0.0f : (vol > 1.0f ? 1.0f : vol);
    modtrak_pt2_ch_pan[ch] = pan;
}

void modtrak_pt2_set_instrument_mute(ModtrakPt2State *st, int32_t idx, int32_t mute) {
    (void)st;
    if (idx < 0 || idx >= 31) return;
    modtrak_pt2_smp_mute[idx] = mute ? 1 : 0;
}

extern double modtrak_pt2_pitch_factor;
extern void paulaDisableFilters(void);

void modtrak_pt2_set_dsp(
    ModtrakPt2State *st,
    int32_t stereo_sep,
    int32_t amiga_filter,
    int32_t led_mode,
    int32_t timing_mode,
    double tempo_factor,
    double pitch_factor,
    int32_t loop_forever
) {
    if (!st) return;
    int32_t clamped_sep = (stereo_sep < 0) ? 0 : (stereo_sep > 200 ? 200 : stereo_sep);
    st->stereo_separation = clamped_sep;
    config.stereoSeparation = (int8_t)(clamped_sep / 2);
    if (amiga_filter == 2) {
        config.amigaModel = MODEL_A500;
        audio.amigaModel = MODEL_A500;
        paulaSetup((double)st->sample_rate * 2.0, MODEL_A500);
    } else if (amiga_filter == 3 || amiga_filter == 0) {
        config.amigaModel = MODEL_A1200;
        audio.amigaModel = MODEL_A1200;
        paulaSetup((double)st->sample_rate * 2.0, MODEL_A1200);
    } else if (amiga_filter == 1 || amiga_filter == 4) {
        paulaDisableFilters();
    }
    st->led_mode = led_mode;
    if (led_mode == 1) setLEDFilter(true);
    else if (led_mode == 2) setLEDFilter(false);

    bool ntsc = (timing_mode == 3 || timing_mode == 4);
    if (timing_mode == 2 || timing_mode == 4) {
        editor.timingMode = TEMPO_MODE_VBLANK;
    } else if (timing_mode == 1 || timing_mode == 3) {
        editor.timingMode = TEMPO_MODE_CIA;
    }
    st->tempo_factor = (tempo_factor > 0.0) ? tempo_factor : 1.0;
    build_bpm_table(st->sample_rate, st->tempo_factor, ntsc);
    if (song) {
        modSetTempo(song->currBPM, false);
    }
    modtrak_pt2_pitch_factor = (pitch_factor > 0.0) ? pitch_factor : 1.0;
    st->loop_forever = loop_forever ? 1 : 0;
    editor.mod2WavOngoing = st->loop_forever ? false : true;
}

int32_t modtrak_pt2_seek_order_row(ModtrakPt2State *st, int32_t order, int32_t row) {
    if (!st || !song || order < 0 || row < 0) return -1;
    if (order >= song->header.songLength || row >= MOD_ROWS) return -1;

    /* Re-run replayer ticks from order 0 row 0 so Fxx speed/BPM changes prior
     * to the target position are preserved on hot-swap / seek. */
    restartSong();
    if (song->header.initialTempo >= MIN_BPM &&
        song->header.initialTempo <= MAX_BPM &&
        song->header.initialTempo != 125) {
        modSetTempo(song->header.initialTempo, false);
    }

    if (order > 0 || row > 0) {
        const uint32_t max_ticks = 128U * MOD_ROWS * 32U;
        bool reached = false;
        for (uint32_t t = 0; t < max_ticks; t++) {
            if (song->currPos == order && song->currRow == row) {
                reached = true;
                break;
            }
            bool cont = tickReplayer();
            if (song->currPos == order && song->currRow == row) {
                reached = true;
                break;
            }
            if (!cont || !editor.songPlaying) {
                break;
            }
        }
        if (!reached) {
            modSetPos((int16_t)order, (int16_t)row);
        }
    }

    turnOffVoices();
    memset(editor.rowVisitTable, 0, sizeof(editor.rowVisitTable));
    memset(st->prev_visit, 0, sizeof(st->prev_visit));
    audio.tickSampleCounterFrac = 0;
    st->tick_samples_left = 0;
    st->stop_after_tick = 0;
    st->ended = 0;
    st->cur_order = song->currPos;
    st->cur_row = song->currRow;
    int32_t pat_idx = (song->currPos < 128) ? (int32_t)song->currPos : 0;
    st->cur_pattern = (int32_t)song->header.patternTable[pat_idx];
    if (st->cur_pattern >= MAX_PATTERNS) {
        st->cur_pattern = MAX_PATTERNS - 1;
    }
    st->cur_speed = song->speed;
    st->cur_bpm = resolve_current_bpm();
    return 0;
}

extern float modtrak_pt2_ch_scope[PAULA_VOICES][MODTRAK_SCOPE_LEN];
extern uint32_t modtrak_pt2_ch_scope_pos[PAULA_VOICES];

int32_t modtrak_pt2_copy_scopes(ModtrakPt2State *st, float *out_per_ch, int32_t max_ch) {
    (void)st;
    if (!out_per_ch || max_ch <= 0) return 0;
    int32_t chn = (max_ch < PAULA_VOICES) ? max_ch : PAULA_VOICES;
    for (int32_t c = 0; c < chn; c++) {
        uint32_t pos = modtrak_pt2_ch_scope_pos[c] & (MODTRAK_SCOPE_LEN - 1);
        uint32_t first = MODTRAK_SCOPE_LEN - pos;
        memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN, &modtrak_pt2_ch_scope[c][pos], (size_t)first * sizeof(float));
        if (pos > 0) {
            memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN + first, &modtrak_pt2_ch_scope[c][0], (size_t)pos * sizeof(float));
        }
    }
    return chn;
}

int32_t modtrak_pt2_sample_info(
    const ModtrakPt2State *st,
    int32_t instrument,
    int32_t note,
    ModtrakAuthSampleInfo *out
) {
    (void)note;
    if (!st || !song || !song->sampleData || !out) return 0;
    memset(out, 0, sizeof(*out));
    if (instrument < 0 || (uint32_t)instrument >= st->num_samples || instrument >= MOD_SAMPLES) {
        return 0;
    }
    const moduleSample_t *s = &song->samples[instrument];
    if (s->length <= 0) return 0;
    out->data = song->sampleData + s->offset;
    out->length = (uint32_t)s->length;
    out->c5_speed = 8363U;
    uint8_t ft = s->fineTune & 0x0F;
    out->finetune = (ft >= 8) ? (int8_t)(((int)ft - 16) * 16) : (int8_t)((int)ft * 16);
    if (s->loopLength > 2 && s->loopStart >= 0 && (s->loopStart + s->loopLength) <= s->length) {
        out->loop_mode = 1U;
        out->loop_start = (uint32_t)s->loopStart;
        out->loop_end = (uint32_t)(s->loopStart + s->loopLength);
    }
    out->format = 0U;
    return 1;
}

int32_t modtrak_pt2_channel_telemetry(
    const ModtrakPt2State *st,
    ModtrakAuthChannelTelemetry *out,
    int32_t max_ch
) {
    if (!st || !song || !out || max_ch <= 0) return 0;
    int32_t n = max_ch < PAULA_VOICES ? max_ch : PAULA_VOICES;
    memset(out, 0, (size_t)n * sizeof(*out));
    for (int32_t c = 0; c < n; c++) {
        const moduleChannel_t *ch = &song->channels[c];
        uint8_t vu = st->vu[c];
        out[c].active = (vu > 0 && modtrak_pt2_ch_mute[c] == 0) ? 1U : 0U;
        uint16_t raw_note = period_to_modtrak_note((uint16_t)(ch->n_period > 0 ? ch->n_period : 0));
        if (raw_note > 0 && raw_note <= 120) {
            out[c].has_note = 1U;
            out[c].note = (uint8_t)(raw_note - 1);
        }
        uint16_t smp = (uint16_t)ch->n_samplenum;
        if (smp > 0 && smp <= 31) {
            out[c].sample = smp;
            out[c].instrument = smp;
        }
        int32_t vol = (int32_t)ch->n_volume;
        if (vol <= 0 && vu > 0) vol = ((int32_t)vu * 64) / 255;
        if (vol < 0) vol = 0;
        if (vol > 64) vol = 64;
        out[c].volume = (uint8_t)vol;
        if (modtrak_pt2_ch_pan[c] >= 0.0f) {
            int32_t p = (int32_t)(modtrak_pt2_ch_pan[c] * 255.0f + 0.5f);
            out[c].pan = (uint8_t)(p < 0 ? 0 : (p > 255 ? 255 : p));
        } else {
            int32_t raw_pan = (c == 0 || c == 3) ? 0 : 255;
            int32_t sep = st->stereo_separation;
            if (sep < 0) sep = 0;
            if (sep > 100) sep = 100;
            int32_t p = 128 + (((raw_pan - 128) * sep) / 100);
            out[c].pan = (uint8_t)(p < 0 ? 0 : (p > 255 ? 255 : p));
        }
        out[c].effect_cmd = (uint8_t)(ch->n_cmd & 0x0F);
        out[c].effect_param = (uint8_t)(ch->n_cmd & 0xFF);
        out[c].nna_voices = out[c].active;
    }
    return n;
}
