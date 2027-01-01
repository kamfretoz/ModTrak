#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "xmp.h"

typedef struct ModtrakXmpState {
    xmp_context ctx;
    struct xmp_module_info mod_info;
    struct xmp_frame_info frame_info;
    int loop_target;
    int led_mode;
} ModtrakXmpState;

ModtrakXmpState *modtrak_xmp_create(const void *data, long size, int rate) {
    if (!data || size <= 0) {
        return NULL;
    }
    ModtrakXmpState *st = (ModtrakXmpState *)calloc(1, sizeof(ModtrakXmpState));
    if (!st) {
        return NULL;
    }
    st->ctx = xmp_create_context();
    if (!st->ctx) {
        free(st);
        return NULL;
    }
    if (xmp_load_module_from_memory(st->ctx, data, size) != 0) {
        xmp_free_context(st->ctx);
        free(st);
        return NULL;
    }
    if (xmp_start_player(st->ctx, rate, 0) != 0) {
        xmp_release_module(st->ctx);
        xmp_free_context(st->ctx);
        free(st);
        return NULL;
    }
    st->loop_target = 1;
    st->led_mode = 0;
    xmp_set_player(st->ctx, XMP_PLAYER_INTERP, XMP_INTERP_SPLINE);
    xmp_set_player(st->ctx, XMP_PLAYER_MIX, 70);
    xmp_get_module_info(st->ctx, &st->mod_info);
    xmp_get_frame_info(st->ctx, &st->frame_info);
    return st;
}

void modtrak_xmp_destroy(ModtrakXmpState *st) {
    if (!st) {
        return;
    }
    if (st->ctx) {
        xmp_end_player(st->ctx);
        xmp_release_module(st->ctx);
        xmp_free_context(st->ctx);
    }
    free(st);
}

extern void libxmp_modtrak_set_led_filter(xmp_context opaque, int mode);

/* Returns > 0: frames rendered; 0: already at EOF; out_ended set to 1 if EOF reached during this chunk. */
int modtrak_xmp_render_i16(ModtrakXmpState *st, int16_t *out_interleaved, int frames, int *out_ended) {
    if (!st || !st->ctx || !out_interleaved || frames <= 0) {
        if (out_ended) *out_ended = 1;
        return 0;
    }
    if (st->led_mode != 0) {
        libxmp_modtrak_set_led_filter(st->ctx, st->led_mode);
    }
    int bytes = frames * 4;
    int rc = xmp_play_buffer(st->ctx, out_interleaved, bytes, st->loop_target);
    xmp_get_frame_info(st->ctx, &st->frame_info);
    if (rc < 0) {
        if (out_ended) *out_ended = 1;
        return 0;
    }
    if (out_ended) {
        *out_ended = (st->loop_target > 0 && st->frame_info.loop_count >= st->loop_target) ? 1 : 0;
    }
    return frames;
}

int modtrak_xmp_seek_ms(ModtrakXmpState *st, int ms) {
    if (!st || !st->ctx || ms < 0) {
        return -1;
    }
    int rc = xmp_seek_time(st->ctx, ms);
    if (rc < 0) {
        return -1;
    }
    xmp_play_buffer(st->ctx, NULL, 0, 0);
    xmp_get_frame_info(st->ctx, &st->frame_info);
    if (st->frame_info.total_time > 0 && ms > st->frame_info.total_time) {
        return st->frame_info.total_time;
    }
    return ms;
}

int modtrak_xmp_select_subsong(ModtrakXmpState *st, int index) {
    if (!st || !st->ctx || !st->mod_info.seq_data) {
        return -1;
    }
    if (index < 0 || index >= st->mod_info.num_sequences) {
        return -1;
    }
    int entry = st->mod_info.seq_data[index].entry_point;
    if (xmp_set_position(st->ctx, entry) < 0) {
        return -1;
    }
    xmp_play_buffer(st->ctx, NULL, 0, 0);
    xmp_get_frame_info(st->ctx, &st->frame_info);
    return 0;
}

const char *modtrak_xmp_title(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->name : "";
}

const char *modtrak_xmp_format(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->type : "";
}

int modtrak_xmp_num_channels(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->chn : 0;
}

int modtrak_xmp_num_patterns(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->pat : 0;
}

int modtrak_xmp_num_orders(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->len : 0;
}

int modtrak_xmp_num_samples(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->smp : 0;
}

int modtrak_xmp_num_instruments(const ModtrakXmpState *st) {
    return (st && st->mod_info.mod) ? st->mod_info.mod->ins : 0;
}

int modtrak_xmp_num_subsongs(const ModtrakXmpState *st) {
    return st ? st->mod_info.num_sequences : 0;
}

const char *modtrak_xmp_sample_name(const ModtrakXmpState *st, int index) {
    if (!st || !st->mod_info.mod || !st->mod_info.mod->xxs) return "";
    if (index < 0 || index >= st->mod_info.mod->smp) return "";
    return st->mod_info.mod->xxs[index].name;
}

const char *modtrak_xmp_instrument_name(const ModtrakXmpState *st, int index) {
    if (!st || !st->mod_info.mod || !st->mod_info.mod->xxi) return "";
    if (index < 0 || index >= st->mod_info.mod->ins) return "";
    return st->mod_info.mod->xxi[index].name;
}

int modtrak_xmp_duration_ms(const ModtrakXmpState *st) {
    if (!st) return 0;
    if (st->mod_info.seq_data && st->mod_info.num_sequences > 0) {
        int seq = st->frame_info.sequence;
        if (seq < 0 || seq >= st->mod_info.num_sequences) seq = 0;
        return st->mod_info.seq_data[seq].duration;
    }
    return st->frame_info.total_time;
}

void modtrak_xmp_position(
    ModtrakXmpState *st,
    int *out_time_ms,
    int *out_order,
    int *out_pattern,
    int *out_row,
    int *out_speed,
    int *out_bpm,
    int *out_playing_channels,
    int *out_global_volume,
    uint8_t *out_vu,
    int vu_cap
) {
    if (!st || !st->ctx) return;
    xmp_get_frame_info(st->ctx, &st->frame_info);
    if (out_time_ms) *out_time_ms = st->frame_info.time;
    if (out_order) *out_order = st->frame_info.pos;
    if (out_pattern) *out_pattern = st->frame_info.pattern;
    if (out_row) *out_row = st->frame_info.row;
    if (out_speed) *out_speed = st->frame_info.speed;
    if (out_bpm) *out_bpm = st->frame_info.bpm;
    if (out_playing_channels) *out_playing_channels = st->frame_info.virt_used;
    if (out_global_volume) *out_global_volume = st->frame_info.volume;
    if (out_vu && vu_cap > 0 && st->mod_info.mod) {
        int chn = st->mod_info.mod->chn;
        if (chn > vu_cap) chn = vu_cap;
        if (chn > XMP_MAX_CHANNELS) chn = XMP_MAX_CHANNELS;
        for (int i = 0; i < chn; i++) {
            int vol = st->frame_info.channel_info[i].volume;
            if (vol < 0) vol = 0;
            if (vol > 64) {
                /* Some formats use 0..255 or 0..64; scale gently and clamp */
                int scaled = vol;
                out_vu[i] = (uint8_t)(scaled > 255 ? 255 : scaled);
            } else {
                out_vu[i] = (uint8_t)((vol * 255) / 64);
            }
        }
    }
}

int modtrak_xmp_order_pattern(const ModtrakXmpState *st, int order) {
    if (!st || !st->mod_info.mod) return -1;
    if (order < 0 || order >= st->mod_info.mod->len || order >= XMP_MAX_MOD_LENGTH) return -1;
    int pat = (int)st->mod_info.mod->xxo[order];
    if (pat < 0 || pat >= st->mod_info.mod->pat) return -1;
    if (!st->mod_info.mod->xxp || !st->mod_info.mod->xxp[pat]) return -1;
    if (st->mod_info.mod->xxp[pat]->rows <= 0) return -1;
    return pat;
}

int modtrak_xmp_pattern_rows(const ModtrakXmpState *st, int pattern) {
    if (!st || !st->mod_info.mod || !st->mod_info.mod->xxp) return 0;
    if (pattern < 0 || pattern >= st->mod_info.mod->pat || !st->mod_info.mod->xxp[pattern]) return 0;
    return st->mod_info.mod->xxp[pattern]->rows;
}

static void format_note(unsigned char note, char out[4]) {
    static const char *NAMES[12] = {
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-"
    };
    if (note == 0) {
        memcpy(out, "...", 4);
    } else if (note == XMP_KEY_OFF) {
        memcpy(out, "===", 4);
    } else if (note == XMP_KEY_CUT) {
        memcpy(out, "^^^", 4);
    } else if (note == XMP_KEY_FADE) {
        memcpy(out, "~~~", 4);
    } else if (note <= 120) {
        int n = (int)(note - 1);
        int oct = n / 12;
        int semi = n % 12;
        if (oct > 9) oct = 9;
        out[0] = NAMES[semi][0];
        out[1] = NAMES[semi][1];
        out[2] = (char)('0' + oct);
        out[3] = '\0';
    } else {
        memcpy(out, "???", 4);
    }
}

void modtrak_xmp_format_cell(const ModtrakXmpState *st, int pattern, int row, int channel, char *buf, int buf_len) {
    if (!buf || buf_len <= 0) return;
    buf[0] = '\0';
    if (!st || !st->mod_info.mod || !st->mod_info.mod->xxp || !st->mod_info.mod->xxt) return;
    struct xmp_module *m = st->mod_info.mod;
    if (pattern < 0 || pattern >= m->pat || channel < 0 || channel >= m->chn) return;
    struct xmp_pattern *xp = m->xxp[pattern];
    if (!xp || row < 0 || row >= xp->rows) return;
    int trk_idx = xp->index[channel];
    if (trk_idx < 0 || trk_idx >= m->trk || !m->xxt[trk_idx]) return;
    struct xmp_track *xt = m->xxt[trk_idx];
    if (row >= xt->rows) {
        snprintf(buf, (size_t)buf_len, "... .. ... ...");
        return;
    }
    struct xmp_event ev = xt->event[row];
    char note[4];
    format_note(ev.note, note);
    char ins[3];
    if (ev.ins > 0) snprintf(ins, sizeof(ins), "%02X", (unsigned)ev.ins);
    else memcpy(ins, "..", 3);
    char vol[4];
    if (ev.vol > 0) snprintf(vol, sizeof(vol), "v%02X", (unsigned)(ev.vol - 1));
    else memcpy(vol, "...", 4);
    char fx[4];
    if (ev.fxt != 0 || ev.fxp != 0) {
        unsigned t = ev.fxt;
        char fc = (t < 10) ? (char)('0' + t) : (t < 36 ? (char)('A' + (t - 10)) : '?');
        snprintf(fx, sizeof(fx), "%c%02X", fc, (unsigned)ev.fxp);
    } else {
        memcpy(fx, "...", 4);
    }
    snprintf(buf, (size_t)buf_len, "%s %s %s %s", note, ins, vol, fx);
}

extern void libxmp_modtrak_set_channel_pan_override(xmp_context opaque, int chn, int pan);
extern void libxmp_modtrak_set_instrument_mute(xmp_context opaque, int idx, int mute);

void modtrak_xmp_set_channel_mute(ModtrakXmpState *st, int chn, int mute) {
    if (!st || !st->ctx || chn < 0 || chn >= XMP_MAX_CHANNELS) return;
    xmp_channel_mute(st->ctx, chn, mute ? 1 : 0);
}

void modtrak_xmp_set_channel_vol(ModtrakXmpState *st, int chn, int vol) {
    if (!st || !st->ctx || chn < 0 || chn >= XMP_MAX_CHANNELS) return;
    if (vol < 0) vol = 0;
    if (vol > 100) vol = 100;
    xmp_channel_vol(st->ctx, chn, vol);
}

void modtrak_xmp_set_channel_pan(ModtrakXmpState *st, int chn, int pan) {
    if (!st || !st->ctx || chn < 0 || chn >= XMP_MAX_CHANNELS) return;
    libxmp_modtrak_set_channel_pan_override(st->ctx, chn, pan);
}

void modtrak_xmp_set_instrument_mute(ModtrakXmpState *st, int idx, int mute) {
    if (!st || !st->ctx) return;
    libxmp_modtrak_set_instrument_mute(st->ctx, idx, mute ? 1 : 0);
}

int modtrak_xmp_set_tempo_factor(ModtrakXmpState *st, double factor) {
    if (!st || !st->ctx || factor <= 0.0) return -1;
    /* libxmp time_factor is inverted: 0.5 = 2x faster, 2.0 = 0.5x slower */
    return xmp_set_tempo_factor(st->ctx, 1.0 / factor);
}

extern void libxmp_modtrak_reset_voices(xmp_context opaque);

int modtrak_xmp_seek_order_row(ModtrakXmpState *st, int order, int row) {
    if (!st || !st->ctx || order < 0 || row < 0) return -1;
    int pos_rc = xmp_set_position(st->ctx, order);
    if (pos_rc < -1 || (pos_rc == -1 && order != 0)) return -1;
    if (row > 0 && xmp_set_row(st->ctx, row) < 0) return -1;
    libxmp_modtrak_reset_voices(st->ctx);
    xmp_play_buffer(st->ctx, NULL, 0, 0);
    xmp_get_frame_info(st->ctx, &st->frame_info);
    return st->frame_info.time >= 0 ? st->frame_info.time : 0;
}

extern void libxmp_modtrak_set_pitch_factor(xmp_context opaque, double factor);
extern void libxmp_modtrak_set_timing(xmp_context opaque, int mode);

void modtrak_xmp_set_dsp(
    ModtrakXmpState *st,
    int interp,
    int mix_pct,
    int amiga_a500,
    int led_mode,
    int timing_mode,
    double pitch_factor,
    int loop_target
) {
    if (!st || !st->ctx) return;
    xmp_set_player(st->ctx, XMP_PLAYER_INTERP, interp);
    xmp_set_player(st->ctx, XMP_PLAYER_MIX, mix_pct);
    int cflags = xmp_get_player(st->ctx, XMP_PLAYER_CFLAGS);
    if (amiga_a500 > 0) cflags |= XMP_FLAGS_A500;
    else if (amiga_a500 == 0) cflags &= ~XMP_FLAGS_A500;
    xmp_set_player(st->ctx, XMP_PLAYER_CFLAGS, cflags);
    st->led_mode = led_mode;
    libxmp_modtrak_set_led_filter(st->ctx, led_mode);
    if (timing_mode > 0) {
        libxmp_modtrak_set_timing(st->ctx, timing_mode);
    }
    libxmp_modtrak_set_pitch_factor(st->ctx, pitch_factor);
    st->loop_target = loop_target;
}

extern int libxmp_modtrak_copy_scopes(xmp_context opaque, float *out_per_ch, int max_ch);

int modtrak_xmp_copy_scopes(ModtrakXmpState *st, float *out_per_ch, int max_ch) {
    if (!st || !st->ctx) return 0;
    return libxmp_modtrak_copy_scopes(st->ctx, out_per_ch, max_ch);
}

typedef struct ModtrakXmpTel {
    uint8_t active;
    uint8_t note;
    uint16_t instrument;
    uint16_t sample;
    uint8_t volume;
    uint8_t pan;
    uint32_t frequency_hz;
    uint8_t effect_cmd;
    uint8_t effect_param;
    uint8_t nna_voices;
} ModtrakXmpTel;

int modtrak_xmp_telemetry(ModtrakXmpState *st, ModtrakXmpTel *out, int max_ch) {
    if (!st || !st->ctx || !st->mod_info.mod || max_ch <= 0) return 0;
    int chn = st->mod_info.mod->chn;
    if (chn > max_ch) chn = max_ch;
    if (chn > XMP_MAX_CHANNELS) chn = XMP_MAX_CHANNELS;
    for (int i = 0; i < chn; i++) {
        struct xmp_channel_info *ci = &st->frame_info.channel_info[i];
        out[i].active = (ci->volume > 0 && ci->period > 0) ? 1 : 0;
        out[i].note = (uint8_t)(ci->note & 0xFF);
        out[i].instrument = (uint16_t)(ci->instrument & 0xFFFF);
        out[i].sample = (uint16_t)(ci->sample & 0xFFFF);
        out[i].volume = (uint8_t)ci->volume;
        out[i].pan = (uint8_t)ci->pan;
        out[i].frequency_hz = (ci->period > 0) ? (uint32_t)(8363.0 * 428.0 * 4096.0 / (double)ci->period) : 0;
        out[i].effect_cmd = ci->event.fxt;
        out[i].effect_param = ci->event.fxp;
        out[i].nna_voices = 0;
    }
    return chn;
}

typedef struct ModtrakXmpSampleInfo {
    int32_t len_frames;
    int32_t loop_start;
    int32_t loop_end;
    int32_t flags;
    int32_t c5_speed;
    int32_t def_vol;
    int32_t def_pan;
    int32_t finetune;
    int32_t rel_note;
} ModtrakXmpSampleInfo;

typedef struct ModtrakXmpEnv {
    int32_t flg;
    int32_t npt;
    int32_t sus;
    int32_t sue;
    int32_t lps;
    int32_t lpe;
    int16_t data[64];
} ModtrakXmpEnv;

typedef struct ModtrakXmpInstInfo {
    int32_t fadeout;
    int32_t nna;
    int32_t ifc;
    int32_t ifr;
    ModtrakXmpEnv vol_env;
    ModtrakXmpEnv pan_env;
    ModtrakXmpEnv pitch_env;
    uint8_t map_ins[120];
    int8_t map_xpo[120];
} ModtrakXmpInstInfo;

ModtrakXmpState *modtrak_xmp_open_inspect(const void *data, long size) {
    if (!data || size <= 0) return NULL;
    ModtrakXmpState *st = (ModtrakXmpState *)calloc(1, sizeof(ModtrakXmpState));
    if (!st) return NULL;
    st->ctx = xmp_create_context();
    if (!st->ctx) {
        free(st);
        return NULL;
    }
    if (xmp_load_module_from_memory(st->ctx, data, size) != 0) {
        xmp_free_context(st->ctx);
        free(st);
        return NULL;
    }
    xmp_get_module_info(st->ctx, &st->mod_info);
    return st;
}

void modtrak_xmp_close_inspect(ModtrakXmpState *st) {
    if (!st) return;
    if (st->ctx) {
        xmp_release_module(st->ctx);
        xmp_free_context(st->ctx);
    }
    free(st);
}

const char *modtrak_xmp_comment(const ModtrakXmpState *st) {
    return (st && st->mod_info.comment) ? st->mod_info.comment : "";
}

int modtrak_xmp_sample_info(const ModtrakXmpState *st, int idx, ModtrakXmpSampleInfo *out) {
    if (!st || !st->mod_info.mod || !out) return -1;
    struct xmp_module *m = st->mod_info.mod;
    if (idx < 0 || idx >= m->smp || !m->xxs) return -1;
    struct xmp_sample *s = &m->xxs[idx];
    memset(out, 0, sizeof(*out));
    out->len_frames = s->len;
    out->loop_start = s->lps;
    out->loop_end = s->lpe;
    out->flags = s->flg;
    out->c5_speed = 8363;
    out->def_vol = 64;
    out->def_pan = -1;
    /* Find matching subinstrument metadata if present */
    if (m->xxi) {
        for (int i = 0; i < m->ins; i++) {
            struct xmp_instrument *ins = &m->xxi[i];
            if (!ins->sub) continue;
            for (int j = 0; j < ins->nsm; j++) {
                if (ins->sub[j].sid == idx) {
                    out->def_vol = ins->sub[j].vol;
                    out->def_pan = ins->sub[j].pan;
                    out->finetune = ins->sub[j].fin;
                    out->rel_note = ins->sub[j].xpo;
                    break;
                }
            }
        }
    }
    return 0;
}

int modtrak_xmp_copy_sample_pcm(const ModtrakXmpState *st, int idx, float *out_mono, int cap_frames) {
    if (!st || !st->mod_info.mod || !out_mono || cap_frames <= 0) return 0;
    struct xmp_module *m = st->mod_info.mod;
    if (idx < 0 || idx >= m->smp || !m->xxs) return 0;
    struct xmp_sample *s = &m->xxs[idx];
    if (!s->data || s->len <= 0 || (s->flg & XMP_SAMPLE_SYNTH)) return 0;
    int n = s->len < cap_frames ? s->len : cap_frames;
    int is_16 = (s->flg & XMP_SAMPLE_16BIT) != 0;
    int is_stereo = (s->flg & XMP_SAMPLE_STEREO) != 0;
    if (is_16) {
        const int16_t *p = (const int16_t *)s->data;
        if (is_stereo) {
            for (int i = 0; i < n; i++) {
                out_mono[i] = ((float)p[i * 2] + (float)p[i * 2 + 1]) * (0.5f / 32768.0f);
            }
        } else {
            for (int i = 0; i < n; i++) {
                out_mono[i] = (float)p[i] * (1.0f / 32768.0f);
            }
        }
    } else {
        const int8_t *p = (const int8_t *)s->data;
        if (is_stereo) {
            for (int i = 0; i < n; i++) {
                out_mono[i] = ((float)p[i * 2] + (float)p[i * 2 + 1]) * (0.5f / 128.0f);
            }
        } else {
            for (int i = 0; i < n; i++) {
                out_mono[i] = (float)p[i] * (1.0f / 128.0f);
            }
        }
    }
    return n;
}

static void copy_env(const struct xmp_envelope *src, ModtrakXmpEnv *dst) {
    dst->flg = src->flg;
    dst->npt = src->npt;
    dst->sus = src->sus;
    dst->sue = src->sue;
    dst->lps = src->lps;
    dst->lpe = src->lpe;
    int copy_pts = src->npt;
    if (copy_pts < 0) copy_pts = 0;
    if (copy_pts > 32) copy_pts = 32;
    for (int i = 0; i < copy_pts * 2; i++) {
        dst->data[i] = src->data[i];
    }
}

int modtrak_xmp_inst_info(const ModtrakXmpState *st, int idx, ModtrakXmpInstInfo *out) {
    if (!st || !st->mod_info.mod || !out) return -1;
    struct xmp_module *m = st->mod_info.mod;
    if (idx < 0 || idx >= m->ins || !m->xxi) return -1;
    struct xmp_instrument *ins = &m->xxi[idx];
    memset(out, 0, sizeof(*out));
    out->fadeout = ins->rls;
    if (ins->sub && ins->nsm > 0) {
        out->nna = ins->sub[0].nna;
        out->ifc = ins->sub[0].ifc;
        out->ifr = ins->sub[0].ifr;
    }
    copy_env(&ins->aei, &out->vol_env);
    copy_env(&ins->pei, &out->pan_env);
    copy_env(&ins->fei, &out->pitch_env);
    for (int k = 0; k < 120 && k < XMP_MAX_KEYS; k++) {
        int mapped = ins->map[k].ins;
        if (ins->sub && mapped != 0xff && mapped >= 0 && mapped < ins->nsm) {
            int sid = ins->sub[mapped].sid;
            out->map_ins[k] = (sid >= 0 && sid < 255) ? (uint8_t)(sid + 1) : 0;
        } else {
            out->map_ins[k] = 0;
        }
        out->map_xpo[k] = ins->map[k].xpo;
    }
    return 0;
}

#include "hio.h"
#include "depackers/depacker.h"

int modtrak_xmp_depack(
    const uint8_t *data,
    size_t len,
    const char *filename,
    size_t max_out,
    uint8_t **out_data,
    size_t *out_len
) {
    if (!data || len == 0 || len > (size_t)LONG_MAX || !out_data || !out_len) return -1;
    *out_data = NULL;
    *out_len = 0;
    HIO_HANDLE *h = hio_open_const_mem(data, (long)len);
    if (!h) return -1;
    char *temp = NULL;
    int rc = libxmp_decrunch(h, filename, &temp);
    if (temp) {
        remove(temp);
        free(temp);
    }
    if (rc < 0 || h->size <= 0 || (size_t)h->size > max_out) {
        hio_close(h);
        return -1;
    }
    size_t sz = (size_t)h->size;
    uint8_t *buf = (uint8_t *)malloc(sz);
    if (!buf) {
        hio_close(h);
        return -1;
    }
    if (hio_seek(h, 0, SEEK_SET) != 0 || hio_read(buf, 1, sz, h) != sz) {
        free(buf);
        hio_close(h);
        return -1;
    }
    hio_close(h);
    *out_data = buf;
    *out_len = sz;
    return 0;
}

void modtrak_xmp_free_bytes(uint8_t *ptr) {
    free(ptr);
}

typedef struct ModtrakXmpTrigger {
    uint8_t channel;
    uint8_t midi_pitch;
    uint16_t inst_id;
} ModtrakXmpTrigger;

int modtrak_xmp_row_triggers(
    const ModtrakXmpState *st,
    int order,
    int row,
    ModtrakXmpTrigger *out,
    int cap
) {
    if (!st || !st->mod_info.mod || !out || cap <= 0 || row < 0) return 0;
    int pattern = modtrak_xmp_order_pattern(st, order);
    if (pattern < 0) return 0;
    struct xmp_module *m = st->mod_info.mod;
    if (!m->xxp || !m->xxt || pattern >= m->pat) return 0;
    struct xmp_pattern *xp = m->xxp[pattern];
    if (!xp || row >= xp->rows) return 0;
    int chn = m->chn;
    if (chn > 64) chn = 64;
    int count = 0;
    for (int ch = 0; ch < chn && count < cap; ch++) {
        int trk_idx = xp->index[ch];
        if (trk_idx < 0 || trk_idx >= m->trk || !m->xxt[trk_idx]) continue;
        struct xmp_track *xt = m->xxt[trk_idx];
        if (row >= xt->rows) continue;
        struct xmp_event ev = xt->event[row];
        uint8_t midi_pitch = 0;
        if (ev.note == XMP_KEY_OFF || ev.note == XMP_KEY_CUT) {
            midi_pitch = 255;
        } else if (ev.note >= 1 && ev.note <= 116) {
            midi_pitch = (uint8_t)(ev.note + 12);
        }
        uint16_t inst_id = (midi_pitch > 0 && midi_pitch != 255 && ev.ins > 0)
            ? (uint16_t)ev.ins
            : 0;
        if (midi_pitch != 0 || inst_id != 0) {
            out[count].channel = (uint8_t)ch;
            out[count].midi_pitch = midi_pitch;
            out[count].inst_id = inst_id;
            count++;
        }
    }
    return count;
}
