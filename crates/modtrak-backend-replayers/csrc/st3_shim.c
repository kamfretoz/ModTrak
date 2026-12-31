#include "auth_abi.h"

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "dig.h"
#include "digdata.h"
#include "digread.h"

bool renderToWavFlag = true;

#define ST3_MIX_CHUNK 256

typedef struct ModtrakSt3State {
    uint32_t sample_rate;
    uint32_t channels;
    int16_t prev_order;
    int16_t prev_row;
    uint16_t backward_row_jumps;
    uint32_t ticks_rendered;
    uint8_t visited_orders[MAX_ORDERS];
    uint8_t ended;
    uint32_t pat_len[MAX_PATTERNS];
    int16_t pcm_buf[ST3_MIX_CHUNK * 2];
} ModtrakSt3State;

static uint16_t read_st3_u16_le(const uint8_t *p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static void populate_st3_pat_lens(ModtrakSt3State *st, const uint8_t *data, size_t len) {
    if (len < 0x60) return;
    size_t ordnum = read_st3_u16_le(data + 0x20);
    size_t insnum = read_st3_u16_le(data + 0x22);
    size_t patnum = read_st3_u16_le(data + 0x24);
    size_t table_off = 0x60 + ordnum + (insnum * 2);
    size_t count = patnum < MAX_PATTERNS ? patnum : MAX_PATTERNS;
    for (size_t i = 0; i < count; i++) {
        if (table_off + (i + 1) * 2 > len) break;
        uint16_t para = read_st3_u16_le(data + table_off + i * 2);
        if (para == 0) continue;
        size_t off = (size_t)para << 4;
        if (off + 2 > len) continue;
        uint16_t raw_len = read_st3_u16_le(data + off);
        size_t payload = raw_len >= 2 ? (size_t)(raw_len - 2) : 0;
        size_t avail = len - (off + 2);
        st->pat_len[i] = (uint32_t)(payload < avail ? payload : avail);
    }
}

static int32_t resolve_st3_bpm(void) {
    uint32_t i_val = audio.samplesPerTickInt;
    uint64_t f_val = audio.samplesPerTickFrac;
    for (int32_t bpm = 32; bpm <= 255; bpm++) {
        if (audio.bpm2SamplesPerTickInt[bpm] == i_val &&
            audio.bpm2SamplesPerTickFrac[bpm] == f_val) {
            return bpm;
        }
    }
    return song.header.inittempo > 0 ? song.header.inittempo : 125;
}

static uint32_t count_st3_channels(void) {
    uint32_t count = 0;
    for (uint32_t c = 0; c < 32; c++) {
        if ((song.header.channel[c] & 0x7F) < 32 && song.header.channel[c] != 255) {
            count = c + 1;
        }
    }
    return count > 0 ? count : 16;
}

ModtrakSt3State *modtrak_st3_open(const uint8_t *data, size_t len, uint32_t sample_rate) {
    if (!data || len < 0x60 || len > UINT32_MAX || memcmp(data + 44, "SCRM", 4) != 0) {
        return NULL;
    }

    renderToWavFlag = true;
    WAVRender_Flag = false;
    closeMusic();
    extern uint8_t modtrak_st3_ch_mute[32];
    extern uint8_t modtrak_st3_ins_mute[100];
    memset(modtrak_st3_ch_mute, 0, sizeof(modtrak_st3_ch_mute));
    memset(modtrak_st3_ins_mute, 0, sizeof(modtrak_st3_ins_mute));

    if (!initMusic((int32_t)sample_rate, 1024)) {
        return NULL;
    }
    if (!load_st3_from_ram(data, (uint32_t)len, -1) || !song.moduleLoaded) {
        closeMusic();
        return NULL;
    }
    if (!zplaysong(0)) {
        closeMusic();
        return NULL;
    }

    ModtrakSt3State *st = (ModtrakSt3State *)calloc(1, sizeof(ModtrakSt3State));
    if (!st) {
        closeMusic();
        return NULL;
    }

    WAVRender_Flag = true;
    audio.playing = true;
    audio.fMixingVol = 32767.0f;
    st->sample_rate = audio.outputFreq;
    st->channels = count_st3_channels();
    st->prev_order = (song.np_ord > 0) ? (int16_t)(song.np_ord - 1) : 0;
    st->prev_row = -1;
    st->backward_row_jumps = 0;
    st->ticks_rendered = 0;
    st->ended = 0;
    populate_st3_pat_lens(st, data, len);
    return st;
}

void modtrak_st3_close(ModtrakSt3State *st) {
    WAVRender_Flag = false;
    audio.playing = false;
    closeMusic();
    free(st);
}

size_t modtrak_st3_render(
    ModtrakSt3State *st,
    float *out_l,
    float *out_r,
    size_t frames,
    uint8_t *out_ended
) {
    if (!st || !song.moduleLoaded || !out_l || !out_r) {
        if (out_ended) *out_ended = 1;
        return 0;
    }
    if (st->ended) {
        if (out_ended) *out_ended = 1;
        return 0;
    }

    size_t produced = 0;
    const float scale = 1.0f / 32768.0f;
    while (produced < frames) {
        if (!WAVRender_Flag) {
            st->ended = 1;
            break;
        }

        int16_t cur_ord = (song.np_ord > 0) ? (int16_t)(song.np_ord - 1) : 0;
        int16_t cur_row = song.np_row;
        if (cur_ord != st->prev_order && st->prev_order >= 0 && st->prev_order < MAX_ORDERS) {
            st->visited_orders[st->prev_order] = 1;
            if (cur_ord >= 0 && cur_ord < MAX_ORDERS && st->visited_orders[cur_ord]) {
                st->ended = 1;
                WAVRender_Flag = false;
                break;
            }
            st->prev_order = cur_ord;
            st->prev_row = cur_row;
            st->backward_row_jumps = 0;
        } else if (cur_ord == st->prev_order && cur_row < st->prev_row) {
            if ((cur_row == 0 && st->prev_row >= 63) || ++st->backward_row_jumps > 16) {
                st->ended = 1;
                WAVRender_Flag = false;
                break;
            }
            st->prev_row = cur_row;
        } else {
            st->prev_row = cur_row;
        }
        if (++st->ticks_rendered > 1000000) {
            st->ended = 1;
            WAVRender_Flag = false;
            break;
        }

        size_t chunk = frames - produced;
        if (chunk > ST3_MIX_CHUNK) chunk = ST3_MIX_CHUNK;

        musmixer(st->pcm_buf, (int32_t)chunk);
        for (size_t i = 0; i < chunk; i++) {
            out_l[produced + i] = (float)st->pcm_buf[i * 2] * scale;
            out_r[produced + i] = (float)st->pcm_buf[i * 2 + 1] * scale;
        }
        produced += chunk;

        if (!WAVRender_Flag) {
            st->ended = 1;
            break;
        }
    }

    if (out_ended) *out_ended = st->ended;
    return produced;
}

void modtrak_st3_meta(const ModtrakSt3State *st, ModtrakAuthMeta *out_meta) {
    if (!st || !song.moduleLoaded || !out_meta) return;
    memset(out_meta, 0, sizeof(*out_meta));
    snprintf(out_meta->title, sizeof(out_meta->title), "%.28s", song.header.name);
    snprintf(out_meta->format, sizeof(out_meta->format), "Scream Tracker 3 S3M (st3play)");
    out_meta->channels = st->channels;
    out_meta->samples = song.header.insnum;
    out_meta->instruments = 0;
    out_meta->patterns = song.header.patnum;
    uint32_t orders = song.header.ordnum;
    while (orders > 0 && song.order[orders - 1] == 255) {
        orders--;
    }
    out_meta->orders = orders;
}

void modtrak_st3_pos(const ModtrakSt3State *st, ModtrakAuthPos *out_pos) {
    if (!st || !song.moduleLoaded || !out_pos) return;
    memset(out_pos, 0, sizeof(*out_pos));
    out_pos->order = (song.np_ord > 0) ? (int32_t)(song.np_ord - 1) : 0;
    out_pos->pattern = song.np_pat;
    out_pos->row = song.np_row;
    out_pos->speed = song.musicmax;
    out_pos->tempo = resolve_st3_bpm();
    out_pos->global_volume = (int32_t)song.globalvol;

    uint32_t chn = st->channels;
    if (chn > 32) chn = 32;
    int32_t active = 0;
    for (uint32_t c = 0; c < chn; c++) {
        const zchn_t *ch = &song._zchn[c];
        bool running = (ch->m_base != NULL && ch->m_speed != 0 && ch->m_pos != 0xFFFFFFFF && ch->avol > 0) ||
                       (ch->lastadlins > 0 && ch->lastadlins != 101 && ch->avol > 0);
        if (running) {
            int32_t v = ch->avol;
            if (v > 64) v = 64;
            out_pos->channel_vu[c] = (uint8_t)((v * 255) / 64);
            active++;
        } else {
            out_pos->channel_vu[c] = 0;
        }
    }
    out_pos->playing_channels = active;
    out_pos->channel_vu_len = (uint8_t)chn;
    out_pos->ended = st->ended;
}

int32_t modtrak_st3_order_pattern(const ModtrakSt3State *st, int32_t order) {
    if (!st || !song.moduleLoaded || order < 0 || order >= MAX_ORDERS) {
        return -1;
    }
    uint8_t pat = song.order[order];
    if (pat >= MAX_PATTERNS || !song.patp[pat]) {
        return -1;
    }
    return (int32_t)pat;
}

void modtrak_st3_cell(
    const ModtrakSt3State *st,
    int32_t pattern,
    int32_t row,
    int32_t channel,
    ModtrakAuthCell *out_cell
) {
    if (!out_cell) return;
    memset(out_cell, 0, sizeof(*out_cell));
    if (!st || !song.moduleLoaded) return;
    if (pattern < 0 || pattern >= MAX_PATTERNS || !song.patp[pattern]) return;
    if (row < 0 || row >= 64 || channel < 0 || channel >= (int32_t)st->channels) return;

    const uint8_t *p = song.patp[pattern];
    size_t pat_len = st->pat_len[pattern];
    size_t idx = 0;
    int32_t cur_row = 0;
    while (cur_row < row && idx < pat_len) {
        uint8_t dat = p[idx++];
        if (dat == 0) {
            cur_row++;
        } else {
            if (dat & 0x20) idx += 2;
            if (dat & 0x40) idx += 1;
            if (dat & 0x80) idx += 2;
        }
    }

    while (idx < pat_len) {
        uint8_t dat = p[idx++];
        if (dat == 0) break;

        uint8_t ch_slot = dat & 0x1F;
        uint8_t raw_note = 255;
        uint8_t ins = 0;
        uint8_t vol = 255;
        uint8_t cmd = 0;
        uint8_t info = 0;

        if (dat & 0x20) {
            if (idx + 2 > pat_len) break;
            raw_note = p[idx++];
            ins = p[idx++];
        }
        if (dat & 0x40) {
            if (idx + 1 > pat_len) break;
            vol = p[idx++];
        }
        if (dat & 0x80) {
            if (idx + 2 > pat_len) break;
            cmd = p[idx++];
            info = p[idx++];
        }

        if ((int32_t)ch_slot == channel) {
            if (raw_note == 254) {
                out_cell->note = MODTRAK_AUTH_NOTE_CUT;
            } else if (raw_note != 255) {
                uint8_t oct = (uint8_t)(raw_note >> 4);
                uint8_t semi = raw_note & 0x0F;
                if (oct < 8 && semi < 12) {
                    out_cell->note = (uint16_t)(1 + (oct * 12) + semi);
                }
            }
            out_cell->sample = ins;
            if (vol <= 64) {
                out_cell->vol_cmd = 'v';
                out_cell->vol_param = vol;
            }
            if (cmd > 0 && cmd <= 26) {
                out_cell->eff_char = (uint8_t)('A' + (cmd - 1));
                out_cell->eff_param = info;
            } else if (cmd != 0 || info != 0) {
                out_cell->eff_char = '?';
                out_cell->eff_param = info;
            }
            break;
        }
    }
}

uint8_t modtrak_st3_ch_mute[32] = { 0 };
float modtrak_st3_ch_vol[32] = {
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1
};
float modtrak_st3_ch_pan[32] = {
    -2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,
    -2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2
};
uint8_t modtrak_st3_ins_mute[100] = { 0 };
int8_t modtrak_st3_gus_owner[32] = {
    -1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,
    -1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1,-1
};
uint8_t modtrak_st3_gus_ins[32] = { 0 };

void modtrak_st3_set_channel_mix(ModtrakSt3State *st, int32_t ch, int32_t mute, float vol, float pan) {
    (void)st;
    if (ch < 0 || ch >= 32) return;
    modtrak_st3_ch_mute[ch] = mute ? 1 : 0;
    modtrak_st3_ch_vol[ch] = (vol < 0.0f) ? 0.0f : (vol > 1.0f ? 1.0f : vol);
    modtrak_st3_ch_pan[ch] = pan;
}

void modtrak_st3_set_instrument_mute(ModtrakSt3State *st, int32_t idx, int32_t mute) {
    (void)st;
    /* ST3 instruments/samples are 1-based (1..99) */
    int32_t ins = idx + 1;
    if (ins < 1 || ins >= 100) return;
    modtrak_st3_ins_mute[ins] = mute ? 1 : 0;
}

float modtrak_st3_opl_factor = 1.0f;
double modtrak_st3_pitch_factor = 1.0;
extern void modtrak_st3_rebuild_bpm_table(double tf);

void modtrak_st3_set_dsp(
    ModtrakSt3State *st,
    float opl_factor,
    double tempo_factor,
    double pitch_factor
) {
    (void)st;
    modtrak_st3_opl_factor = (opl_factor < 0.0f) ? 0.0f : (opl_factor > 4.0f ? 4.0f : opl_factor);
    modtrak_st3_pitch_factor = (pitch_factor > 0.0) ? pitch_factor : 1.0;
    modtrak_st3_rebuild_bpm_table(tempo_factor);
}

int32_t modtrak_st3_seek_order_row(ModtrakSt3State *st, int32_t order, int32_t row) {
    if (!st || order < 0 || row < 0 || order >= song.header.ordnum || row >= 64) return -1;
    shutupsounds();
    zgotosong((int16_t)order, (int16_t)row);
    memset(st->visited_orders, 0, sizeof(st->visited_orders));
    st->prev_order = (int16_t)order;
    st->prev_row = (int16_t)row;
    st->backward_row_jumps = 0;
    st->ticks_rendered = 0;
    WAVRender_Flag = true;
    audio.tickSampleCounter = 0;
    st->ended = 0;
    return 0;
}

float modtrak_st3_ch_scope[32][MODTRAK_SCOPE_LEN] = { { 0 } };
uint32_t modtrak_st3_ch_scope_pos[32] = { 0 };

int32_t modtrak_st3_copy_scopes(ModtrakSt3State *st, float *out_per_ch, int32_t max_ch) {
    (void)st;
    if (!out_per_ch || max_ch <= 0) return 0;
    int32_t chn = (int32_t)song.header.ordnum; /* channels is in st->channels; cap safely */
    chn = (st->channels > 32) ? 32 : (int32_t)st->channels;
    if (chn > max_ch) chn = max_ch;
    for (int32_t c = 0; c < chn; c++) {
        uint32_t pos = modtrak_st3_ch_scope_pos[c] & (MODTRAK_SCOPE_LEN - 1);
        uint32_t first = MODTRAK_SCOPE_LEN - pos;
        memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN, &modtrak_st3_ch_scope[c][pos], (size_t)first * sizeof(float));
        if (pos > 0) {
            memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN + first, &modtrak_st3_ch_scope[c][0], (size_t)pos * sizeof(float));
        }
    }
    return chn;
}

int32_t modtrak_st3_sample_info(
    const ModtrakSt3State *st,
    int32_t instrument,
    int32_t note,
    ModtrakAuthSampleInfo *out
) {
    (void)note;
    if (!st || !song.moduleLoaded || !out) return 0;
    memset(out, 0, sizeof(*out));
    if (instrument < 0 || instrument >= (int32_t)song.header.insnum || instrument >= 99) return 0;
    const ds_smp *ins = &song.ins[instrument];
    if (ins->type != 1 || !ins->baseptr || ins->length == 0) return 0;
    out->data = ins->baseptr;
    out->length = ins->length;
    out->c5_speed = (ins->c2spd > 0) ? (uint32_t)ins->c2spd : 8363U;
    out->format = 0U;
    if ((ins->flags & 1) && ins->lend > ins->lbeg && ins->lend <= ins->length) {
        out->loop_mode = 1U;
        out->loop_start = ins->lbeg;
        out->loop_end = ins->lend;
    }
    return 1;
}

int32_t modtrak_st3_channel_telemetry(
    const ModtrakSt3State *st,
    ModtrakAuthChannelTelemetry *out,
    int32_t max_ch
) {
    if (!st || !song.moduleLoaded || !out || max_ch <= 0) return 0;
    int32_t chn = (int32_t)st->channels;
    if (chn > 32) chn = 32;
    int32_t n = max_ch < chn ? max_ch : chn;
    memset(out, 0, (size_t)n * sizeof(*out));
    for (int32_t c = 0; c < n; c++) {
        const zchn_t *ch = &song._zchn[c];
        bool running = (ch->m_base != NULL && ch->m_speed != 0 && ch->m_pos != 0xFFFFFFFF && ch->avol > 0) ||
                       (ch->lastadlins > 0 && ch->lastadlins != 101 && ch->avol > 0);
        out[c].active = running ? 1U : 0U;
        if (ch->lastnote != 255 && ch->lastnote != 254) {
            uint8_t oct = (uint8_t)(ch->lastnote >> 4);
            uint8_t semi = (uint8_t)(ch->lastnote & 0x0F);
            if (oct < 10 && semi < 12) {
                uint16_t note = (uint16_t)(oct * 12 + semi);
                if (note < 120) {
                    out[c].has_note = 1U;
                    out[c].note = (uint8_t)note;
                }
            }
        }
        uint16_t smp = 0;
        if (ch->lastins > 0 && ch->lastins <= 99) {
            smp = ch->lastins;
        } else if (ch->lastadlins > 0 && ch->lastadlins != 101) {
            smp = ch->lastadlins;
        }
        out[c].sample = smp;
        out[c].instrument = smp;
        int32_t vol = (int32_t)ch->avol;
        if (vol < 0) vol = 0;
        if (vol > 64) vol = 64;
        out[c].volume = (uint8_t)vol;
        uint8_t ap = ch->apanpos;
        out[c].pan = (ap <= 15) ? (uint8_t)(((uint32_t)ap * 255U) / 15U) : 128U;
        out[c].effect_cmd = ch->cmd;
        out[c].effect_param = ch->info;
        out[c].nna_voices = out[c].active;
    }
    return n;
}
