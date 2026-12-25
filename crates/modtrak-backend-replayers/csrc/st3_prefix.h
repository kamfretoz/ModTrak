#pragma once

#include <stddef.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <math.h>

/* Per-channel PCM tap length. Must match CHANNEL_SCOPE_SAMPLES in
 * crates/modtrak-audio-core/src/tracker.rs; there is no cross-language check. */
#ifndef MODTRAK_SCOPE_LEN
#define MODTRAK_SCOPE_LEN 2048
#endif
#include <stdio.h>

static inline bool modtrak_st3_openMixer(int32_t mixingFrequency, int32_t mixingBufferSize) {
    (void)mixingFrequency;
    (void)mixingBufferSize;
    return true;
}
static inline void modtrak_st3_closeMixer(void) {}
static inline void modtrak_st3_lockMixer(void) {}
static inline void modtrak_st3_unlockMixer(void) {}

#define openMixer modtrak_st3_openMixer
#define closeMixer modtrak_st3_closeMixer
#define lockMixer modtrak_st3_lockMixer
#define unlockMixer modtrak_st3_unlockMixer

#define Dig_RenderToWAV modtrak_st3_Dig_RenderToWAV
#define GUS_GetCurrAddress modtrak_st3_GUS_GetCurrAddress
#define GUS_GetNumberOfRunningVoices modtrak_st3_GUS_GetNumberOfRunningVoices
#define GUS_GetNumberOfVoices modtrak_st3_GUS_GetNumberOfVoices
#define GUS_GetOutputRate modtrak_st3_GUS_GetOutputRate
#define GUS_GetVoiceCtrl modtrak_st3_GUS_GetVoiceCtrl
#define GUS_Init modtrak_st3_GUS_Init
#define GUS_RenderSamples modtrak_st3_GUS_RenderSamples
#define GUS_SetBalance modtrak_st3_GUS_SetBalance
#define GUS_SetCurrAddress modtrak_st3_GUS_SetCurrAddress
#define GUS_SetCurrVolume modtrak_st3_GUS_SetCurrVolume
#define GUS_SetEndAddress modtrak_st3_GUS_SetEndAddress
#define GUS_SetEndVolume modtrak_st3_GUS_SetEndVolume
#define GUS_SetFrequency modtrak_st3_GUS_SetFrequency
#define GUS_SetStartAddress modtrak_st3_GUS_SetStartAddress
#define GUS_SetStartVolume modtrak_st3_GUS_SetStartVolume
#define GUS_SetVoiceCtrl modtrak_st3_GUS_SetVoiceCtrl
#define GUS_SetVolumeCtrl modtrak_st3_GUS_SetVolumeCtrl
#define GUS_SetVolumeRate modtrak_st3_GUS_SetVolumeRate
#define GUS_VoiceSelect modtrak_st3_GUS_VoiceSelect
#define OPL2_Init modtrak_st3_OPL2_Init
#define OPL2_RenderSamples modtrak_st3_OPL2_RenderSamples
#define OPL2_WritePort modtrak_st3_OPL2_WritePort
#define SBPro_GetOutputRate modtrak_st3_SBPro_GetOutputRate
#define SBPro_Init modtrak_st3_SBPro_Init
#define SBPro_RenderSamples modtrak_st3_SBPro_RenderSamples
#define WAVRender_Flag modtrak_st3_WAVRender_Flag
#define activeAdLibVoices modtrak_st3_activeAdLibVoices
#define activePCMVoices modtrak_st3_activePCMVoices
#define audio modtrak_st3_audio
#define closeMusic modtrak_st3_closeMusic
#define doadlib modtrak_st3_doadlib
#define doamiga modtrak_st3_doamiga
#define docmd1 modtrak_st3_docmd1
#define docmd2 modtrak_st3_docmd2
#define donewnote modtrak_st3_donewnote
#define dorow modtrak_st3_dorow
#define fSincLUT modtrak_st3_fSincLUT
#define gcmd_inittables modtrak_st3_gcmd_inittables
#define gcmd_setstereo modtrak_st3_gcmd_setstereo
#define gcmd_setvoices modtrak_st3_gcmd_setvoices
#define gcmd_update modtrak_st3_gcmd_update
#define initMusic modtrak_st3_initMusic
#define initadlib modtrak_st3_initadlib
#define load_st3 modtrak_st3_load_st3
#define load_st3_from_ram modtrak_st3_load_st3_from_ram
#define loadheaderpans modtrak_st3_loadheaderpans
#define loadheaderparms modtrak_st3_loadheaderparms
#define musmixer modtrak_st3_musmixer
#define neworder modtrak_st3_neworder
#define notespd modtrak_st3_notespd
#define octavediv modtrak_st3_octavediv
#define renderToWavFlag modtrak_st3_renderToWavFlag
#define resetAudioDither modtrak_st3_resetAudioDither
#define retrigvoladd modtrak_st3_retrigvoladd
#define roundspd modtrak_st3_roundspd
#define scalec2spd modtrak_st3_scalec2spd
#define setglobalvol modtrak_st3_setglobalvol
#define setspd modtrak_st3_setspd
#define setspeed modtrak_st3_setspeed
#define settempo modtrak_st3_settempo
#define setvol modtrak_st3_setvol
#define shutupsounds modtrak_st3_shutupsounds
#define song modtrak_st3_song
#define stnote2herz modtrak_st3_stnote2herz
#define togglePause modtrak_st3_togglePause
#define updateadlib modtrak_st3_updateadlib
#define updateregs modtrak_st3_updateregs
#define vibramp modtrak_st3_vibramp
#define vibsin modtrak_st3_vibsin
#define vibsqu modtrak_st3_vibsqu
#define xfinetune_amiga modtrak_st3_xfinetune_amiga
#define zgotosong modtrak_st3_zgotosong
#define zplaysong modtrak_st3_zplaysong
