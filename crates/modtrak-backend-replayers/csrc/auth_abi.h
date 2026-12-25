#pragma once

#include <stdint.h>

#define MODTRAK_AUTH_NAME_CAP 128

#define MODTRAK_AUTH_NOTE_KEYOFF 121
#define MODTRAK_AUTH_NOTE_CUT 122
#define MODTRAK_AUTH_NOTE_FADE 123

typedef struct ModtrakAuthMeta {
    char title[MODTRAK_AUTH_NAME_CAP];
    char format[MODTRAK_AUTH_NAME_CAP];
    uint32_t channels;
    uint32_t samples;
    uint32_t instruments;
    uint32_t patterns;
    uint32_t orders;
} ModtrakAuthMeta;

typedef struct ModtrakAuthPos {
    int32_t order;
    int32_t pattern;
    int32_t row;
    int32_t speed;
    int32_t tempo;
    int32_t playing_channels;
    int32_t global_volume; /* -1 = N/A */
    uint8_t channel_vu[64];
    uint8_t channel_vu_len;
    uint8_t ended;
} ModtrakAuthPos;

typedef struct ModtrakAuthCell {
    uint16_t note;      /* 0 = none, 1..120 = C-0..B-9 (12*oct + semi + 1), 121 = key-off, 122 = note-cut, 123 = note-fade */
    uint8_t sample;     /* 0 = none, 1..255 = sample/instrument index */
    uint8_t vol_cmd;    /* 0 = none, 'v' volume, 'p' pan, etc. */
    uint8_t vol_param;
    uint8_t eff_char;   /* 0 = none, ASCII effect identifier ('0'..'9', 'A'..'Z', 'E', etc.) */
    uint8_t eff_param;
} ModtrakAuthCell;

typedef struct ModtrakAuthSampleInfo {
    const void *data;      /* pointer into loaded engine sample PCM */
    uint32_t length;       /* sample frames */
    uint32_t loop_start;
    uint32_t loop_end;
    uint32_t c5_speed;     /* Hz at C-5 (default 8363) */
    int8_t relative_note;
    int8_t finetune;       /* -128..127 */
    uint8_t format;        /* 0 = signed i8, 1 = signed i16, 2 = unsigned u8 */
    uint8_t loop_mode;     /* 0 = none, 1 = forward, 2 = pingpong */
} ModtrakAuthSampleInfo;

typedef struct ModtrakAuthChannelTelemetry {
    uint8_t active;
    uint8_t has_note;
    uint8_t note;          /* 0..119 (12*oct + semi), 48 = C-4 */
    uint8_t volume;        /* 0..64 */
    uint8_t pan;           /* 0..255 (0=L, 128=C, 255=R) */
    uint8_t effect_cmd;
    uint8_t effect_param;
    uint8_t nna_voices;    /* active slave/NNA voices on this host channel */
    uint16_t instrument;   /* 1-based, 0 = none */
    uint16_t sample;       /* 1-based, 0 = none */
} ModtrakAuthChannelTelemetry;
