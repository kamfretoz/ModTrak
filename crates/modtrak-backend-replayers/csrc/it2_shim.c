#include "auth_abi.h"

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "it_d_rm.h"
#include "it_music.h"
#include "it_structs.h"

typedef struct ModtrakIt2State {
    uint32_t sample_rate;
    uint32_t channels;
    int16_t *tick_buf;
    size_t tick_cap_frames;
    size_t tick_len;
    size_t tick_pos;
    uint16_t prev_order;
    int16_t prev_row;
    uint16_t backward_row_jumps;
    uint32_t ticks_rendered;
    uint8_t visited_orders[MAX_ORDERS];
    uint8_t ended;
    uint32_t pat_len[MAX_PATTERNS];
} ModtrakIt2State;

static uint16_t read_it2_u16_le(const uint8_t *p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint32_t read_it2_u32_le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static void populate_it2_pat_lens(ModtrakIt2State *st, const uint8_t *data, size_t len) {
    if (len < 0xC0) return;
    size_t ordnum = read_it2_u16_le(data + 0x20);
    size_t insnum = read_it2_u16_le(data + 0x22);
    size_t smpnum = read_it2_u16_le(data + 0x24);
    size_t patnum = read_it2_u16_le(data + 0x26);
    size_t table_off = 0xC0 + ordnum + (insnum * 4) + (smpnum * 4);
    size_t count = patnum < MAX_PATTERNS ? patnum : MAX_PATTERNS;
    for (size_t i = 0; i < count; i++) {
        if (table_off + (i + 1) * 4 > len) break;
        uint32_t off = read_it2_u32_le(data + table_off + i * 4);
        if (off == 0 || (size_t)off + 8 > len) continue;
        uint16_t raw_len = read_it2_u16_le(data + off);
        size_t avail = len - ((size_t)off + 8);
        st->pat_len[i] = (uint32_t)((size_t)raw_len < avail ? (size_t)raw_len : avail);
    }
}

static uint32_t count_it2_channels(void) {
    uint32_t count = 0;
    for (uint32_t c = 0; c < MAX_HOST_CHANNELS; c++) {
        if ((Song.Header.ChnlPan[c] & 0x7F) != 127) {
            count = c + 1;
        }
    }
    if (count == 0) {
        count = 16;
    }
    return count;
}

ModtrakIt2State *modtrak_it2_open(const uint8_t *data, size_t len, uint32_t sample_rate) {
    if (!data || len < 192 || len > UINT32_MAX || memcmp(data, "IMPM", 4) != 0) {
        return NULL;
    }

    WAVRender_Flag = false;
    Music_FreeSong();
    Music_Close();
    extern uint8_t modtrak_it2_ch_mute[64];
    extern uint8_t modtrak_it2_ins_mute[100];
    extern uint8_t modtrak_it2_smp_mute[100];
    memset(modtrak_it2_ch_mute, 0, sizeof(modtrak_it2_ch_mute));
    memset(modtrak_it2_ins_mute, 0, sizeof(modtrak_it2_ins_mute));
    memset(modtrak_it2_smp_mute, 0, sizeof(modtrak_it2_smp_mute));

    if (!Music_Init((int32_t)sample_rate, 1024, DRIVER_HQ)) {
        return NULL;
    }

    uint8_t *copy = (uint8_t *)malloc(len);
    if (!copy) {
        Music_Close();
        return NULL;
    }
    memcpy(copy, data, len);

    uint8_t load_rc = Music_LoadFromData(copy, (uint32_t)len);
    free(copy);

    if (load_rc != LOAD_OK || !Song.Loaded) {
        Music_FreeSong();
        Music_Close();
        return NULL;
    }

    uint32_t mix_rate = Driver.MixFrequency > 0 ? (uint32_t)Driver.MixFrequency : sample_rate;
    size_t cap_frames = ((((size_t)mix_rate << 1) + ((size_t)mix_rate >> 1)) / MIN_BPM) + 64;
    ModtrakIt2State *st = (ModtrakIt2State *)calloc(1, sizeof(ModtrakIt2State));
    if (!st) {
        Music_FreeSong();
        Music_Close();
        return NULL;
    }
    st->tick_buf = (int16_t *)calloc(cap_frames * 2, sizeof(int16_t));
    if (!st->tick_buf) {
        free(st);
        Music_FreeSong();
        Music_Close();
        return NULL;
    }

    Music_PlaySong(0);
    Music_PrepareWAVRender();
    WAVRender_Flag = true;
    Song.StopSong = false;

    st->sample_rate = Driver.MixFrequency;
    st->channels = count_it2_channels();
    st->tick_cap_frames = cap_frames;
    st->tick_len = 0;
    st->tick_pos = 0;
    st->prev_order = Song.CurrentOrder;
    st->prev_row = -1;
    st->backward_row_jumps = 0;
    st->ticks_rendered = 0;
    st->ended = 0;
    populate_it2_pat_lens(st, data, len);
    return st;
}

void modtrak_it2_close(ModtrakIt2State *st) {
    WAVRender_Flag = false;
    Music_FreeSong();
    Music_Close();
    extern uint8_t modtrak_it2_ch_mute[64];
    extern uint8_t modtrak_it2_ins_mute[100];
    extern uint8_t modtrak_it2_smp_mute[100];
    memset(modtrak_it2_ch_mute, 0, sizeof(modtrak_it2_ch_mute));
    memset(modtrak_it2_ins_mute, 0, sizeof(modtrak_it2_ins_mute));
    memset(modtrak_it2_smp_mute, 0, sizeof(modtrak_it2_smp_mute));
    if (st) {
        free(st->tick_buf);
        free(st);
    }
}

size_t modtrak_it2_render(
    ModtrakIt2State *st,
    float *out_l,
    float *out_r,
    size_t frames,
    uint8_t *out_ended
) {
    if (!st || !Song.Loaded || !out_l || !out_r) {
        if (out_ended) *out_ended = 1;
        return 0;
    }

    size_t produced = 0;
    const float scale = 1.0f / 32768.0f;

    while (produced < frames) {
        if (st->tick_pos >= st->tick_len) {
            if (st->ended) {
                break;
            }

            Update();
            if (Song.StopSong || !WAVRender_Flag) {
                Song.StopSong = false;
                WAVRender_Flag = false;
                st->ended = 1;
                break;
            }

            uint16_t cur_ord = Song.CurrentOrder;
            int16_t cur_row = (int16_t)Song.CurrentRow;
            if (cur_ord != st->prev_order && st->prev_order < MAX_ORDERS) {
                st->visited_orders[st->prev_order] = 1;
                if (cur_ord < MAX_ORDERS && st->visited_orders[cur_ord]) {
                    st->ended = 1;
                    WAVRender_Flag = false;
                    break;
                }
                st->prev_order = cur_ord;
                st->prev_row = cur_row;
                st->backward_row_jumps = 0;
            } else if (cur_ord == st->prev_order && cur_row < st->prev_row) {
                uint16_t pat = (cur_ord < MAX_ORDERS) ? Song.Orders[cur_ord] : 255;
                int16_t pat_rows = (pat < MAX_PATTERNS && Song.Patt[pat].Rows > 0)
                    ? (int16_t)Song.Patt[pat].Rows
                    : 64;
                if ((cur_row == 0 && st->prev_row + 1 >= pat_rows) ||
                    ++st->backward_row_jumps > 16) {
                    st->ended = 1;
                    WAVRender_Flag = false;
                    break;
                }
                st->prev_row = cur_row;
            } else {
                st->prev_row = cur_row;
            }
            if (++st->ticks_rendered > 150000) {
                st->ended = 1;
                WAVRender_Flag = false;
                break;
            }

            DriverMixSamples();
            int32_t mixed = DriverPostMix(st->tick_buf, 0);
            if (mixed <= 0 || (size_t)mixed > st->tick_cap_frames) {
                st->ended = 1;
                break;
            }
            st->tick_len = (size_t)mixed;
            st->tick_pos = 0;
        }

        size_t avail = st->tick_len - st->tick_pos;
        size_t take = frames - produced;
        if (take > avail) take = avail;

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

void modtrak_it2_meta(const ModtrakIt2State *st, ModtrakAuthMeta *out_meta) {
    if (!st || !Song.Loaded || !out_meta) return;
    memset(out_meta, 0, sizeof(*out_meta));
    snprintf(out_meta->title, sizeof(out_meta->title), "%.25s", Song.Header.SongName);
    snprintf(out_meta->format, sizeof(out_meta->format), "Impulse Tracker IT (it2play HQ)");
    out_meta->channels = st->channels;
    out_meta->samples = Song.Header.SmpNum;
    out_meta->instruments = Song.Header.InsNum;
    out_meta->patterns = Song.Header.PatNum;
    uint32_t orders = Song.Header.OrdNum;
    while (orders > 0 && (orders > MAX_ORDERS || Song.Orders[orders - 1] == 255)) {
        orders--;
    }
    out_meta->orders = orders;
}

void modtrak_it2_pos(const ModtrakIt2State *st, ModtrakAuthPos *out_pos) {
    if (!st || !Song.Loaded || !out_pos) return;
    memset(out_pos, 0, sizeof(*out_pos));
    out_pos->order = Song.CurrentOrder;
    out_pos->pattern = Song.CurrentPattern;
    out_pos->row = Song.CurrentRow;
    out_pos->speed = Song.CurrentSpeed;
    out_pos->tempo = Song.Tempo;
    out_pos->global_volume = (int32_t)Song.GlobalVolume;

    uint32_t chn = st->channels;
    if (chn > MAX_HOST_CHANNELS) chn = MAX_HOST_CHANNELS;

    int32_t active = 0;
    const slaveChn_t *sc = sChn;
    for (int32_t i = 0; i < MAX_SLAVE_CHANNELS; i++, sc++) {
        if (!(sc->Flags & SF_NOTE_STOP) && (sc->Flags & SF_CHAN_ON)) {
            active++;
            uint32_t hc = (uint32_t)(sc->HostChnNum & 0x3F);
            if (hc < chn) {
                int32_t v = (int32_t)sc->FinalVol128 * 2;
                if (v > 255) v = 255;
                if ((uint8_t)v > out_pos->channel_vu[hc]) {
                    out_pos->channel_vu[hc] = (uint8_t)v;
                }
            }
        }
    }
    out_pos->playing_channels = active;
    out_pos->channel_vu_len = (uint8_t)chn;
    out_pos->ended = st->ended;
}

int32_t modtrak_it2_order_pattern(const ModtrakIt2State *st, int32_t order) {
    if (!st || !Song.Loaded || order < 0 || order >= MAX_ORDERS) {
        return -1;
    }
    uint8_t pat = Song.Orders[order];
    if (pat >= MAX_PATTERNS || !Song.Patt[pat].PackedData) {
        return -1;
    }
    return (int32_t)pat;
}

int32_t modtrak_it2_pattern_rows(const ModtrakIt2State *st, int32_t pattern) {
    if (!st || !Song.Loaded || pattern < 0 || pattern >= MAX_PATTERNS) {
        return 0;
    }
    return (int32_t)Song.Patt[pattern].Rows;
}

void modtrak_it2_cell(
    const ModtrakIt2State *st,
    int32_t pattern,
    int32_t row,
    int32_t channel,
    ModtrakAuthCell *out_cell
) {
    if (!out_cell) return;
    memset(out_cell, 0, sizeof(*out_cell));
    if (!st || !Song.Loaded) return;
    if (pattern < 0 || pattern >= MAX_PATTERNS) return;
    const pattern_t *pat = &Song.Patt[pattern];
    if (!pat->PackedData || row < 0 || row >= (int32_t)pat->Rows || channel < 0 || channel >= (int32_t)st->channels) {
        return;
    }

    uint8_t mask[MAX_HOST_CHANNELS] = {0};
    uint8_t last_note[MAX_HOST_CHANNELS] = {0};
    uint8_t last_ins[MAX_HOST_CHANNELS] = {0};
    uint8_t last_vol[MAX_HOST_CHANNELS] = {0};
    uint8_t last_cmd[MAX_HOST_CHANNELS] = {0};
    uint8_t last_val[MAX_HOST_CHANNELS] = {0};

    const uint8_t *p = pat->PackedData;
    const uint8_t *p_end = p + st->pat_len[pattern];
    int32_t cur_row = 0;
    while (cur_row < row && p < p_end) {
        uint8_t chn_num = *p++;
        if (chn_num == 0) {
            cur_row++;
            continue;
        }
        uint32_t c = (uint32_t)((chn_num & 0x7F) - 1);
        if (c >= MAX_HOST_CHANNELS) c = 0;
        if (chn_num & 0x80) {
            if (p >= p_end) break;
            mask[c] = *p++;
        }
        if (mask[c] & 1) {
            if (p >= p_end) break;
            last_note[c] = *p++;
        }
        if (mask[c] & 2) {
            if (p >= p_end) break;
            last_ins[c] = *p++;
        }
        if (mask[c] & 4) {
            if (p >= p_end) break;
            last_vol[c] = *p++;
        }
        if (mask[c] & 8) {
            if (p + 2 > p_end) break;
            last_cmd[c] = *p++;
            last_val[c] = *p++;
        }
    }

    while (p < p_end) {
        uint8_t chn_num = *p++;
        if (chn_num == 0) break;

        uint32_t c = (uint32_t)((chn_num & 0x7F) - 1);
        if (c >= MAX_HOST_CHANNELS) c = 0;
        if (chn_num & 0x80) {
            if (p >= p_end) break;
            mask[c] = *p++;
        }

        uint8_t m = mask[c];
        uint8_t note = 0xFB;
        uint8_t ins = 0;
        uint8_t vol = 0xFF;
        uint8_t cmd = 0;
        uint8_t val = 0;

        if (m & 1) {
            if (p >= p_end) break;
            note = last_note[c] = *p++;
        } else if (m & 16) {
            note = last_note[c];
        }
        if (m & 2) {
            if (p >= p_end) break;
            ins = last_ins[c] = *p++;
        } else if (m & 32) {
            ins = last_ins[c];
        }
        if (m & 4) {
            if (p >= p_end) break;
            vol = last_vol[c] = *p++;
        } else if (m & 64) {
            vol = last_vol[c];
        }
        if (m & 8) {
            if (p + 2 > p_end) break;
            cmd = last_cmd[c] = *p++;
            val = last_val[c] = *p++;
        } else if (m & 128) {
            cmd = last_cmd[c];
            val = last_val[c];
        }

        if ((int32_t)c == channel) {
            if (note < 120) {
                out_cell->note = (uint16_t)(note + 1);
            } else if (note == 255) {
                out_cell->note = MODTRAK_AUTH_NOTE_KEYOFF;
            } else if (note == 254) {
                out_cell->note = MODTRAK_AUTH_NOTE_CUT;
            } else if (note == 253) {
                out_cell->note = MODTRAK_AUTH_NOTE_FADE;
            }
            out_cell->sample = ins;

            if (vol <= 64) {
                out_cell->vol_cmd = 'v';
                out_cell->vol_param = vol;
            } else if (vol >= 65 && vol <= 74) {
                out_cell->vol_cmd = 'a';
                out_cell->vol_param = (uint8_t)(vol - 65);
            } else if (vol >= 75 && vol <= 84) {
                out_cell->vol_cmd = 'b';
                out_cell->vol_param = (uint8_t)(vol - 75);
            } else if (vol >= 85 && vol <= 94) {
                out_cell->vol_cmd = 'c';
                out_cell->vol_param = (uint8_t)(vol - 85);
            } else if (vol >= 95 && vol <= 104) {
                out_cell->vol_cmd = 'd';
                out_cell->vol_param = (uint8_t)(vol - 95);
            } else if (vol >= 105 && vol <= 114) {
                out_cell->vol_cmd = 'e';
                out_cell->vol_param = (uint8_t)(vol - 105);
            } else if (vol >= 115 && vol <= 124) {
                out_cell->vol_cmd = 'f';
                out_cell->vol_param = (uint8_t)(vol - 115);
            } else if (vol >= 128 && vol <= 192) {
                out_cell->vol_cmd = 'p';
                out_cell->vol_param = (uint8_t)(vol - 128);
            } else if (vol >= 193 && vol <= 202) {
                out_cell->vol_cmd = 'g';
                out_cell->vol_param = (uint8_t)(vol - 193);
            } else if (vol >= 203 && vol <= 212) {
                out_cell->vol_cmd = 'h';
                out_cell->vol_param = (uint8_t)(vol - 203);
            }

            if (cmd > 0 && cmd <= 26) {
                out_cell->eff_char = (uint8_t)('A' + (cmd - 1));
                out_cell->eff_param = val;
            } else if (cmd != 0 || val != 0) {
                out_cell->eff_char = '?';
                out_cell->eff_param = val;
            }
            break;
        }
    }
}

uint8_t modtrak_it2_ch_mute[64] = { 0 };
float modtrak_it2_ch_vol[64] = {
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1
};
float modtrak_it2_ch_pan[64] = {
    -2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,
    -2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2,-2
};
uint8_t modtrak_it2_ins_mute[100] = { 0 };
uint8_t modtrak_it2_smp_mute[100] = { 0 };

static void it2_flag_all_mixer_vol(void) {
    for (uint32_t i = 0; i < MAX_SLAVE_CHANNELS; i++) {
        if (sChn[i].Flags & SF_CHAN_ON) {
            sChn[i].Flags |= SF_UPDATE_MIXERVOL;
        }
    }
}

void modtrak_it2_set_channel_mix(ModtrakIt2State *st, int32_t ch, int32_t mute, float vol, float pan) {
    (void)st;
    if (ch < 0 || ch >= 64) return;
    modtrak_it2_ch_mute[ch] = mute ? 1 : 0;
    modtrak_it2_ch_vol[ch] = (vol < 0.0f) ? 0.0f : (vol > 1.0f ? 1.0f : vol);
    modtrak_it2_ch_pan[ch] = pan;
    it2_flag_all_mixer_vol();
}

void modtrak_it2_set_instrument_mute(ModtrakIt2State *st, int32_t idx, int32_t mute) {
    (void)st;
    if (idx < 0 || idx >= 100) return;
    if (Song.Header.Flags & ITF_INSTR_MODE) {
        modtrak_it2_ins_mute[idx] = mute ? 1 : 0;
    } else {
        modtrak_it2_smp_mute[idx] = mute ? 1 : 0;
    }
    it2_flag_all_mixer_vol();
}

double modtrak_it2_tempo_factor = 1.0;
double modtrak_it2_pitch_factor = 1.0;

extern void modtrak_it2_rebuild_bpm_table(double tf);

void modtrak_it2_set_dsp(
    ModtrakIt2State *st,
    int32_t stereo_sep,
    double tempo_factor,
    double pitch_factor
) {
    (void)st;
    int32_t sep = (stereo_sep < 0) ? 0 : (stereo_sep > 100 ? 100 : stereo_sep);
    Song.Header.PanSep = (uint8_t)((sep * 128) / 100);
    RecalculateAllVolumes();
    modtrak_it2_tempo_factor = (tempo_factor > 0.0) ? tempo_factor : 1.0;
    modtrak_it2_pitch_factor = (pitch_factor > 0.0) ? pitch_factor : 1.0;
    modtrak_it2_rebuild_bpm_table(modtrak_it2_tempo_factor);
    if (DriverSetTempo != NULL) {
        DriverSetTempo((uint8_t)Song.Tempo);
    }
    for (uint32_t i = 0; i < MAX_SLAVE_CHANNELS; i++) {
        if (sChn[i].Flags & SF_CHAN_ON) {
            sChn[i].Flags |= SF_FREQ_CHANGE;
        }
    }
}

int32_t modtrak_it2_seek_order_row(ModtrakIt2State *st, int32_t order, int32_t row) {
    if (!st || order < 0 || row < 0 || order >= Song.Header.OrdNum) return -1;
    uint8_t pat = Song.Orders[order];
    if (pat >= Song.Header.PatNum || row >= Song.Patt[pat].Rows) return -1;
    Music_StopChannels();
    Song.CurrentOrder = (uint16_t)order;
    Song.ProcessOrder = (uint16_t)order;
    Song.CurrentPattern = pat;
    Song.ProcessRow = (uint16_t)row;
    Song.BreakRow = (uint16_t)row;
    Song.CurrentTick = 1;
    Song.RowDelay = 1;
    Song.RowDelayOn = false;
    Song.DecodeExpectedPattern = 0xFFFE;
    Song.StopSong = false;
    WAVRender_Flag = true;
    memset(st->visited_orders, 0, sizeof(st->visited_orders));
    st->prev_order = (uint16_t)order;
    st->prev_row = (int16_t)row;
    st->backward_row_jumps = 0;
    st->ticks_rendered = 0;
    st->tick_len = 0;
    st->tick_pos = 0;
    st->ended = 0;
    return 0;
}

float modtrak_it2_ch_scope[64][MODTRAK_SCOPE_LEN] = { { 0 } };
uint32_t modtrak_it2_ch_scope_pos[64] = { 0 };

int32_t modtrak_it2_copy_scopes(ModtrakIt2State *st, float *out_per_ch, int32_t max_ch) {
    if (!st || !out_per_ch || max_ch <= 0) return 0;
    int32_t chn = (st->channels > 64) ? 64 : (int32_t)st->channels;
    if (chn > max_ch) chn = max_ch;
    for (int32_t c = 0; c < chn; c++) {
        uint32_t pos = modtrak_it2_ch_scope_pos[c] & (MODTRAK_SCOPE_LEN - 1);
        uint32_t first = MODTRAK_SCOPE_LEN - pos;
        memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN, &modtrak_it2_ch_scope[c][pos], (size_t)first * sizeof(float));
        if (pos > 0) {
            memcpy(out_per_ch + c * MODTRAK_SCOPE_LEN + first, &modtrak_it2_ch_scope[c][0], (size_t)pos * sizeof(float));
        }
    }
    return chn;
}

int32_t modtrak_it2_sample_info(
    const ModtrakIt2State *st,
    int32_t instrument,
    int32_t note,
    ModtrakAuthSampleInfo *out
) {
    if (!st || !Song.Loaded || !out || instrument < 0) return 0;
    memset(out, 0, sizeof(*out));
    int32_t smp_idx = instrument;
    if (Song.Header.InsNum > 0 && instrument < (int32_t)Song.Header.InsNum && instrument < MAX_INSTRUMENTS) {
        int32_t n = (note >= 0 && note < 120) ? note : 60;
        uint8_t tbl = (uint8_t)(Song.Ins[instrument].SmpNoteTable[n] >> 8);
        if (tbl == 0) {
            for (int32_t k = 0; k < 120; k++) {
                uint8_t cand = (uint8_t)(Song.Ins[instrument].SmpNoteTable[k] >> 8);
                if (cand > 0) {
                    tbl = cand;
                    break;
                }
            }
        }
        if (tbl == 0) return 0;
        smp_idx = (int32_t)tbl - 1;
    }
    if (smp_idx < 0 || smp_idx >= (int32_t)Song.Header.SmpNum || smp_idx >= MAX_SAMPLES) return 0;
    const sample_t *s = &Song.Smp[smp_idx];
    if (!s->Data || s->Length == 0 || !(s->Flags & SMPF_ASSOCIATED_WITH_HEADER)) return 0;
    out->data = s->Data;
    out->length = s->Length;
    out->c5_speed = (s->C5Speed > 0) ? s->C5Speed : 8363U;
    out->format = (s->Flags & SMPF_16BIT) ? 1U : 0U;
    if ((s->Flags & SMPF_USE_LOOP) && s->LoopEnd > s->LoopBegin && s->LoopEnd <= s->Length) {
        out->loop_mode = (s->Flags & SMPF_LOOP_PINGPONG) ? 2U : 1U;
        out->loop_start = s->LoopBegin;
        out->loop_end = s->LoopEnd;
    }
    return 1;
}

int32_t modtrak_it2_channel_telemetry(
    const ModtrakIt2State *st,
    ModtrakAuthChannelTelemetry *out,
    int32_t max_ch
) {
    if (!st || !Song.Loaded || !out || max_ch <= 0) return 0;
    int32_t chn = (int32_t)st->channels;
    if (chn > MAX_HOST_CHANNELS) chn = MAX_HOST_CHANNELS;
    int32_t n = max_ch < chn ? max_ch : chn;
    memset(out, 0, (size_t)n * sizeof(*out));
    const slaveChn_t *sc = sChn;
    for (int32_t i = 0; i < MAX_SLAVE_CHANNELS; i++, sc++) {
        if ((sc->Flags & SF_NOTE_STOP) || !(sc->Flags & SF_CHAN_ON)) continue;
        int32_t hc = (int32_t)(sc->HostChnNum & 0x3F);
        if (hc >= n) continue;
        if (out[hc].nna_voices < 255) out[hc].nna_voices++;
        uint8_t vol = (uint8_t)(((uint32_t)sc->FinalVol128 + 1U) >> 1);
        if (vol > 64) vol = 64;
        if (!out[hc].active || vol >= out[hc].volume) {
            out[hc].active = 1U;
            if (sc->Note < 120) {
                out[hc].has_note = 1U;
                out[hc].note = sc->Note;
            } else {
                out[hc].has_note = 0U;
            }
            out[hc].instrument = (sc->Ins > 0 && sc->Ins <= 99) ? sc->Ins : 0U;
            out[hc].sample = (sc->SmpPtr != NULL && sc->Smp < 99) ? (uint16_t)(sc->Smp + 1U) : 0U;
            out[hc].volume = vol;
            out[hc].pan = (sc->FinalPan <= 64) ? (uint8_t)(((uint32_t)sc->FinalPan * 255U) / 64U) : 128U;
        }
    }
    for (int32_t c = 0; c < n; c++) {
        out[c].effect_cmd = hChn[c].Cmd;
        out[c].effect_param = hChn[c].CmdVal;
    }
    return n;
}
