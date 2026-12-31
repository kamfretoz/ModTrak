#include "auth_abi.h"

#include <ctype.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "pmplay.h"
#include "pmp_mix.h"

typedef struct ModtrakFt2State {
    uint32_t sample_rate;
    int16_t *tick_buf;
    size_t tick_cap_frames;
    size_t tick_len;
    size_t tick_pos;
    int16_t prev_order;
    int16_t prev_row;
    uint16_t backward_row_jumps;
    uint32_t ticks_rendered;
    uint8_t visited_orders[256];
    uint8_t ended;
} ModtrakFt2State;

static uint16_t read_u16_le(const uint8_t *p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint32_t read_u32_le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static bool valid_ft2_input(const uint8_t *data, size_t len) {
    if (!data || len < 80) return false;

    if (memcmp(data, "Extended Module: ", 17) == 0) {
        uint16_t ver = read_u16_le(data + 58);
        uint32_t hdr_size = read_u32_le(data + 60);
        if (hdr_size < 20 || 60 + (size_t)hdr_size > len) return false;
        uint16_t channels = read_u16_le(data + 68);
        uint16_t patterns = read_u16_le(data + 70);
        uint16_t instruments = read_u16_le(data + 72);
        if (ver < 0x0102 || ver > 0x0104) return false;
        if (channels < 2 || channels > 32 || (channels & 1) != 0) return false;
        if (patterns > 256 || instruments > 128) return false;
        return true;
    }

    if (len >= 1084 + 1024) {
        const uint8_t *id = data + 1080;
        if (memcmp(id, "M.K.", 4) == 0 || memcmp(id, "M!K!", 4) == 0 ||
            memcmp(id, "FLT4", 4) == 0 || memcmp(id, "OCTA", 4) == 0) {
            return true;
        }
        if (isdigit(id[0]) && id[1] == 'C' && id[2] == 'H' && id[3] == 'N') {
            uint8_t chn = (uint8_t)(id[0] - '0');
            return chn >= 2 && (chn & 1) == 0;
        }
        if (isdigit(id[0]) && isdigit(id[1]) && id[2] == 'C' && id[3] == 'H') {
            uint8_t chn = (uint8_t)(((id[0] - '0') * 10) + (id[1] - '0'));
            return chn >= 2 && chn <= 32 && (chn & 1) == 0;
        }
    }

    return false;
}

static size_t total_xm_samples(void) {
    size_t count = 0;
    for (uint16_t i = 1; i <= song.antInstrs && i <= 128; i++) {
        if (instr[i] && instr[i]->antSamp > 0) {
            count += (size_t)instr[i]->antSamp;
        }
    }
    return count;
}

ModtrakFt2State *modtrak_ft2_open(const uint8_t *data, size_t len, uint32_t sample_rate) {
    if (!valid_ft2_input(data, len) || len > UINT32_MAX || sample_rate < 8000 || sample_rate > 96000) {
        return NULL;
    }

    stopPlaying();
    mix_Free();
    freeMusic();
    extern uint8_t modtrak_ft2_ch_mute[32];
    extern uint8_t modtrak_ft2_ins_mute[129];
    memset(modtrak_ft2_ch_mute, 0, sizeof(modtrak_ft2_ch_mute));
    memset(modtrak_ft2_ins_mute, 0, sizeof(modtrak_ft2_ins_mute));

    if (!initMusic((int32_t)sample_rate, 1024, true, true)) {
        return NULL;
    }
    if (!loadMusicFromData(data, (uint32_t)len) || !moduleLoaded) {
        freeMusic();
        return NULL;
    }

    size_t cap_frames = ((size_t)sample_rate * 5 / 2) + 16;
    if (!mix_Init((int32_t)cap_frames)) {
        freeMusic();
        return NULL;
    }

    ModtrakFt2State *st = (ModtrakFt2State *)calloc(1, sizeof(ModtrakFt2State));
    if (!st) {
        mix_Free();
        freeMusic();
        return NULL;
    }
    st->tick_buf = (int16_t *)calloc(cap_frames * 2, sizeof(int16_t));
    if (!st->tick_buf) {
        free(st);
        mix_Free();
        freeMusic();
        return NULL;
    }

    st->sample_rate = sample_rate;
    st->tick_cap_frames = cap_frames;
    st->tick_len = 0;
    st->tick_pos = 0;
    st->prev_order = 0;
    st->prev_row = -1;
    st->backward_row_jumps = 0;
    st->ticks_rendered = 0;
    st->ended = 0;

    dump_Init((int32_t)sample_rate, 4, 0);
    WAVDump_Flag = true;
    return st;
}

void modtrak_ft2_close(ModtrakFt2State *st) {
    WAVDump_Flag = false;
    dump_Close();
    mix_Free();
    freeMusic();
    if (st) {
        free(st->tick_buf);
        free(st);
    }
}

size_t modtrak_ft2_render(
    ModtrakFt2State *st,
    float *out_l,
    float *out_r,
    size_t frames,
    uint8_t *out_ended
) {
    if (!st || !moduleLoaded || !out_l || !out_r) {
        if (out_ended) *out_ended = 1;
        return 0;
    }

    size_t produced = 0;
    const int32_t end_pos = (song.len > 0) ? (int32_t)(song.len - 1) : 0;

    while (produced < frames) {
        if (st->tick_pos >= st->tick_len) {
            if (st->ended) {
                break;
            }
            if (dump_EndOfTune(end_pos)) {
                st->ended = 1;
                break;
            }

            int16_t cur_ord = song.songPos;
            int16_t cur_row = song.pattPos;
            if (cur_ord != st->prev_order && st->prev_order >= 0 && st->prev_order < 256) {
                st->visited_orders[st->prev_order] = 1;
                if (cur_ord >= 0 && cur_ord < 256 && st->visited_orders[cur_ord]) {
                    st->ended = 1;
                    break;
                }
                st->prev_order = cur_ord;
                st->prev_row = cur_row;
                st->backward_row_jumps = 0;
            } else if (cur_ord == st->prev_order && cur_row < st->prev_row) {
                uint16_t pat_rows = (cur_ord >= 0 && cur_ord < 256)
                    ? pattLens[song.songTab[cur_ord]]
                    : 64;
                if ((cur_row == 0 && st->prev_row + 1 >= (int16_t)pat_rows) ||
                    ++st->backward_row_jumps > 16) {
                    st->ended = 1;
                    break;
                }
                st->prev_row = cur_row;
            } else {
                st->prev_row = cur_row;
            }
            if (++st->ticks_rendered > 150000) {
                st->ended = 1;
                break;
            }

            int32_t bytes = dump_GetFrame(st->tick_buf);
            size_t got = (bytes > 0) ? ((size_t)bytes / (2 * sizeof(int16_t))) : 0;
            if (got == 0 || got > st->tick_cap_frames) {
                st->ended = 1;
                break;
            }
            st->tick_len = got;
            st->tick_pos = 0;
        }

        size_t avail = st->tick_len - st->tick_pos;
        size_t take = frames - produced;
        if (take > avail) take = avail;

        const float scale = 1.0f / 32768.0f;
        const int16_t *src = st->tick_buf + (st->tick_pos * 2);
        for (size_t i = 0; i < take; i++) {
            out_l[produced + i] = (float)src[i * 2] * scale;
            out_r[produced + i] = (float)src[i * 2 + 1] * scale;
        }
        st->tick_pos += take;
        produced += take;
    }

    if (out_ended) *out_ended = st->ended;
    return produced;
}

void modtrak_ft2_meta(const ModtrakFt2State *st, ModtrakAuthMeta *out_meta) {
    if (!st || !moduleLoaded || !out_meta) return;
    memset(out_meta, 0, sizeof(*out_meta));
    snprintf(out_meta->title, sizeof(out_meta->title), "%.20s", song.name);
    snprintf(
        out_meta->format,
        sizeof(out_meta->format),
        "%s",
        (song.antInstrs > 0 && song.ver >= 0x0102) ? "FastTracker II XM (ft2play)" : "MOD (ft2play)"
    );
    out_meta->channels = song.antChn;
    out_meta->samples = (uint32_t)total_xm_samples();
    out_meta->instruments = song.antInstrs;

    uint32_t pat_count = 0;
    for (size_t i = 0; i < song.len && i < 256; i++) {
        uint32_t p = (uint32_t)song.songTab[i] + 1U;
        if (p > pat_count) pat_count = p;
    }
    for (uint32_t i = 0; i < 256; i++) {
        if (patt[i] != NULL && (i + 1) > pat_count) {
            pat_count = i + 1;
        }
    }
    out_meta->patterns = pat_count;
    out_meta->orders = song.len;
}

void modtrak_ft2_pos(const ModtrakFt2State *st, ModtrakAuthPos *out_pos) {
    if (!st || !moduleLoaded || !out_pos) return;
    memset(out_pos, 0, sizeof(*out_pos));
    out_pos->order = song.songPos;
    out_pos->pattern = song.pattNr;
    out_pos->row = song.pattPos;
    out_pos->speed = song.tempo;
    out_pos->tempo = song.speed;
    out_pos->global_volume = (int32_t)song.globVol;

    int32_t active = 0;
    uint32_t chn = song.antChn;
    if (chn > 64) chn = 64;
    for (uint32_t c = 0; c < chn; c++) {
        const CIType *v = &CI[chnReloc[c]];
        if (!(v->SType & SType_Off) && v->SVol > 0) {
            active++;
            out_pos->channel_vu[c] = v->SVol;
        } else {
            out_pos->channel_vu[c] = 0;
        }
    }
    out_pos->playing_channels = active;
    out_pos->channel_vu_len = (uint8_t)chn;
    out_pos->ended = st->ended;
}

int32_t modtrak_ft2_order_pattern(const ModtrakFt2State *st, int32_t order) {
    if (!st || !moduleLoaded || order < 0 || order >= (int32_t)song.len || order >= 256) {
        return -1;
    }
    return (int32_t)song.songTab[order];
}

int32_t modtrak_ft2_pattern_rows(const ModtrakFt2State *st, int32_t pattern) {
    if (!st || !moduleLoaded || pattern < 0 || pattern >= 256) {
        return 0;
    }
    return (int32_t)pattLens[pattern];
}

void modtrak_ft2_cell(
    const ModtrakFt2State *st,
    int32_t pattern,
    int32_t row,
    int32_t channel,
    ModtrakAuthCell *out_cell
) {
    if (!out_cell) return;
    memset(out_cell, 0, sizeof(*out_cell));
    if (!st || !moduleLoaded) return;
    if (pattern < 0 || pattern >= 256 || !patt[pattern]) return;
    if (row < 0 || row >= (int32_t)pattLens[pattern] || channel < 0 || channel >= (int32_t)song.antChn) {
        return;
    }

    const tonTyp *cell = &patt[pattern][(row * song.antChn) + channel];
    if (cell->ton >= 1 && cell->ton <= 96) {
        out_cell->note = cell->ton;
    } else if (cell->ton == NOTE_KEYOFF) {
        out_cell->note = MODTRAK_AUTH_NOTE_KEYOFF;
    }
    out_cell->sample = cell->instr;

    uint8_t v = cell->vol;
    if (v >= 0x10 && v <= 0x50) {
        out_cell->vol_cmd = 'v';
        out_cell->vol_param = (uint8_t)(v - 0x10);
    } else if (v >= 0x60 && v <= 0x6F) {
        out_cell->vol_cmd = 'd';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0x70 && v <= 0x7F) {
        out_cell->vol_cmd = 'c';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0x80 && v <= 0x8F) {
        out_cell->vol_cmd = 'b';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0x90 && v <= 0x9F) {
        out_cell->vol_cmd = 'a';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0xA0 && v <= 0xAF) {
        out_cell->vol_cmd = 'u';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0xB0 && v <= 0xBF) {
        out_cell->vol_cmd = 'h';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0xC0 && v <= 0xCF) {
        out_cell->vol_cmd = 'p';
        out_cell->vol_param = (uint8_t)((v & 0x0F) * 4);
    } else if (v >= 0xD0 && v <= 0xDF) {
        out_cell->vol_cmd = 'l';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0xE0 && v <= 0xEF) {
        out_cell->vol_cmd = 'r';
        out_cell->vol_param = v & 0x0F;
    } else if (v >= 0xF0) {
        out_cell->vol_cmd = 'g';
        out_cell->vol_param = v & 0x0F;
    }

    if (cell->effTyp != 0 || cell->eff != 0) {
        uint8_t t = cell->effTyp;
        out_cell->eff_char = (t < 10) ? (uint8_t)('0' + t) : (t < 36 ? (uint8_t)('A' + (t - 10)) : '?');
        out_cell->eff_param = cell->eff;
    }
}

extern uint8_t modtrak_ft2_ch_mute[32];
extern float modtrak_ft2_ch_vol[32];
extern int16_t modtrak_ft2_ch_pan[32];
extern uint8_t modtrak_ft2_ins_mute[129];

void modtrak_ft2_set_channel_mix(ModtrakFt2State *st, int32_t ch, int32_t mute, float vol, float pan) {
    (void)st;
    if (ch < 0 || ch >= 32) return;
    modtrak_ft2_ch_mute[ch] = mute ? 1 : 0;
    modtrak_ft2_ch_vol[ch] = (vol < 0.0f) ? 0.0f : (vol > 1.0f ? 1.0f : vol);
    if (pan >= -1.0f && pan <= 1.0f) {
        int32_t p = (int32_t)((pan * 0.5f + 0.5f) * 255.0f + 0.5f);
        modtrak_ft2_ch_pan[ch] = (int16_t)(p < 0 ? 0 : (p > 255 ? 255 : p));
    } else {
        modtrak_ft2_ch_pan[ch] = -1;
    }
    stm[ch].status |= IS_Vol | IS_Pan;
}

void modtrak_ft2_set_instrument_mute(ModtrakFt2State *st, int32_t idx, int32_t mute) {
    (void)st;
    /* FT2 instruments are 1-based (1..128) */
    int32_t ins = idx + 1;
    if (ins < 1 || ins >= 129) return;
    modtrak_ft2_ins_mute[ins] = mute ? 1 : 0;
    for (int32_t c = 0; c < song.antChn && c < 32; c++) {
        if (stm[c].instrNr == ins) {
            stm[c].status |= IS_Vol;
        }
    }
}

extern double modtrak_ft2_tempo_factor;
extern double modtrak_ft2_pitch_factor;
extern void updateReplayRate(void);

void modtrak_ft2_set_dsp(
    ModtrakFt2State *st,
    int32_t interp_linear,
    int32_t vol_ramp,
    double tempo_factor,
    double pitch_factor
) {
    (void)st;
    if (interp_linear >= 0) {
        interpolationFlag = (interp_linear != 0);
        for (int32_t i = 0; i < 32 * 2; i++) {
            CI[i].SMixType = (uint8_t)((CI[i].SMixType & ~1) | (interpolationFlag ? 1 : 0));
        }
    }
    if (vol_ramp >= 0) {
        volumeRampingFlag = (vol_ramp != 0);
        for (int32_t i = 0; i < 32 * 2; i++) {
            CI[i].SMixType = (uint8_t)((CI[i].SMixType & ~2) | (volumeRampingFlag ? 2 : 0));
        }
    }
    modtrak_ft2_tempo_factor = (tempo_factor > 0.0) ? tempo_factor : 1.0;
    if (song.speed > 0) {
        P_SetSpeed(song.speed);
    }
    modtrak_ft2_pitch_factor = (pitch_factor > 0.0) ? pitch_factor : 1.0;
    updateReplayRate();
    for (int32_t c = 0; c < song.antChn && c < 32; c++) {
        stm[c].status |= IS_Period;
    }
}

int32_t modtrak_ft2_seek_order_row(ModtrakFt2State *st, int32_t order, int32_t row) {
    if (!st || order < 0 || row < 0 || order >= song.len) return -1;
    stopVoices();
    mix_ClearChannels();
    setPos(order, row);
    memset(st->visited_orders, 0, sizeof(st->visited_orders));
    st->prev_order = (int16_t)order;
    st->prev_row = (int16_t)row;
    st->backward_row_jumps = 0;
    st->ticks_rendered = 0;
    st->tick_len = 0;
    st->tick_pos = 0;
    st->ended = 0;
    return 0;
}

float modtrak_ft2_ch_scope[32][MODTRAK_SCOPE_LEN] = { { 0 } };
uint32_t modtrak_ft2_ch_scope_pos[32] = { 0 };

int32_t modtrak_ft2_copy_scopes(ModtrakFt2State *st, float *out_per_ch, int32_t max_ch) {
    (void)st;
    if (!out_per_ch || max_ch <= 0) return 0;
    int32_t chn = song.antChn;
    if (chn > 32) chn = 32;
    if (chn > max_ch) chn = max_ch;
    for (int32_t c = 0; c < chn; c++) {
        uint32_t pos = modtrak_ft2_ch_scope_pos[c] & (MODTRAK_SCOPE_LEN - 1);
        uint32_t first = MODTRAK_SCOPE_LEN - pos;
        memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN, &modtrak_ft2_ch_scope[c][pos], (size_t)first * sizeof(float));
        if (pos > 0) {
            memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN + first, &modtrak_ft2_ch_scope[c][0], (size_t)pos * sizeof(float));
        }
    }
    return chn;
}

int32_t modtrak_ft2_sample_info(
    const ModtrakFt2State *st,
    int32_t instrument,
    int32_t note,
    ModtrakAuthSampleInfo *out
) {
    if (!st || !moduleLoaded || !out || instrument < 0) return 0;
    memset(out, 0, sizeof(*out));
    int32_t ins_idx = instrument + 1;
    if (ins_idx < 1 || ins_idx > (int32_t)song.antInstrs || ins_idx > 128) return 0;
    const instrTyp *ins = instr[ins_idx];
    if (!ins || ins->antSamp <= 0) return 0;
    uint8_t sidx = (note >= 0 && note < 96) ? ins->ta[note] : ins->ta[48];
    if (sidx >= (uint8_t)ins->antSamp || sidx >= 16) sidx = 0;
    const sampleTyp *s = &ins->samp[sidx];
    if (!s->pek || s->len <= 0) return 0;
    const bool is16 = (s->typ & 16) != 0;
    out->data = s->pek;
    out->length = is16 ? ((uint32_t)s->len >> 1) : (uint32_t)s->len;
    if (out->length == 0) return 0;
    out->c5_speed = 8363U;
    out->relative_note = s->relTon;
    out->finetune = s->fine;
    out->format = is16 ? 1U : 0U;
    uint8_t ltype = s->typ & 3;
    if ((ltype == 1 || ltype == 2) && s->repL > 0 && s->repS >= 0) {
        uint32_t ls = is16 ? ((uint32_t)s->repS >> 1) : (uint32_t)s->repS;
        uint32_t le = is16 ? ((uint32_t)(s->repS + s->repL) >> 1) : (uint32_t)(s->repS + s->repL);
        if (le > ls && le <= out->length) {
            out->loop_mode = (ltype == 2) ? 2U : 1U;
            out->loop_start = ls;
            out->loop_end = le;
        }
    }
    return 1;
}

int32_t modtrak_ft2_channel_telemetry(
    const ModtrakFt2State *st,
    ModtrakAuthChannelTelemetry *out,
    int32_t max_ch
) {
    if (!st || !moduleLoaded || !out || max_ch <= 0) return 0;
    int32_t chn = (int32_t)song.antChn;
    if (chn > 32) chn = 32;
    int32_t n = max_ch < chn ? max_ch : chn;
    memset(out, 0, (size_t)n * sizeof(*out));
    for (int32_t c = 0; c < n; c++) {
        const stmTyp *ch = &stm[c];
        const CIType *v = &CI[chnReloc[c]];
        uint8_t active = (!(v->SType & SType_Off) && v->SVol > 0) ? 1U : 0U;
        out[c].active = active;
        if (ch->tonNr >= 1 && ch->tonNr <= 96) {
            out[c].has_note = 1U;
            out[c].note = (uint8_t)(ch->tonNr - 1);
        }
        if (ch->instrNr > 0 && ch->instrNr <= 128) {
            out[c].instrument = ch->instrNr;
            out[c].sample = ch->instrNr;
        }
        int32_t vol = ((int32_t)ch->finalVol * 64) / 256;
        if (vol == 0 && active) vol = ((int32_t)v->SVol * 64) / 255;
        if (vol < 0) vol = 0;
        if (vol > 64) vol = 64;
        out[c].volume = (uint8_t)vol;
        uint16_t sp = v->SPan;
        out[c].pan = (uint8_t)(sp > 255 ? 255 : sp);
        out[c].effect_cmd = ch->effTyp;
        out[c].effect_param = ch->eff;
        out[c].nna_voices = active;
    }
    return n;
}
