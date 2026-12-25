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

static inline bool modtrak_ft2_openMixer(int32_t mixingFrequency, int32_t mixingBufferSize) {
    (void)mixingFrequency;
    (void)mixingBufferSize;
    return true;
}
static inline void modtrak_ft2_closeMixer(void) {}
static inline void modtrak_ft2_lockMixer(void) {}
static inline void modtrak_ft2_unlockMixer(void) {}

#define openMixer modtrak_ft2_openMixer
#define closeMixer modtrak_ft2_closeMixer
#define lockMixer modtrak_ft2_lockMixer
#define unlockMixer modtrak_ft2_unlockMixer

#define CDA_Amp modtrak_ft2_CDA_Amp
#define CDA_MixBuffer modtrak_ft2_CDA_MixBuffer
#define CI modtrak_ft2_CI
#define MODSig modtrak_ft2_MODSig
#define PMPLeft modtrak_ft2_PMPLeft
#define PMPMix32Proc modtrak_ft2_PMPMix32Proc
#define PMPTmpActiveChannel modtrak_ft2_PMPTmpActiveChannel
#define P_SetSpeed modtrak_ft2_P_SetSpeed
#define P_StartTone modtrak_ft2_P_StartTone
#define WAVDump_Abort modtrak_ft2_WAVDump_Abort
#define WAVDump_Flag modtrak_ft2_WAVDump_Flag
#define WAVDump_Record modtrak_ft2_WAVDump_Record
#define amigaPeriod modtrak_ft2_amigaPeriod
#define amigaPeriods modtrak_ft2_amigaPeriods
#define arpTab modtrak_ft2_arpTab
#define boostLevel modtrak_ft2_boostLevel
#define chnReloc modtrak_ft2_chnReloc
#define dump_Close modtrak_ft2_dump_Close
#define dump_EndOfTune modtrak_ft2_dump_EndOfTune
#define dump_GetFrame modtrak_ft2_dump_GetFrame
#define dump_Init modtrak_ft2_dump_Init
#define freeMusic modtrak_ft2_freeMusic
#define frequenceDivFactor modtrak_ft2_frequenceDivFactor
#define frequenceMulFactor modtrak_ft2_frequenceMulFactor
#define getAmp modtrak_ft2_getAmp
#define getFrequenceValue modtrak_ft2_getFrequenceValue
#define getMasterVol modtrak_ft2_getMasterVol
#define getNumActiveVoices modtrak_ft2_getNumActiveVoices
#define initMusic modtrak_ft2_initMusic
#define instr modtrak_ft2_instr
#define interpolationFlag modtrak_ft2_interpolationFlag
#define linearFrqTab modtrak_ft2_linearFrqTab
#define linearPeriods modtrak_ft2_linearPeriods
#define loadMusic modtrak_ft2_loadMusic
#define loadMusicFromData modtrak_ft2_loadMusicFromData
#define logTab modtrak_ft2_logTab
#define mainPlayer modtrak_ft2_mainPlayer
#define masterVol modtrak_ft2_masterVol
#define mixRoutineTable modtrak_ft2_mixRoutineTable
#define mix_ClearChannels modtrak_ft2_mix_ClearChannels
#define mix_Free modtrak_ft2_mix_Free
#define mix_Init modtrak_ft2_mix_Init
#define mix_UpdateBuffer modtrak_ft2_mix_UpdateBuffer
#define moduleLoaded modtrak_ft2_moduleLoaded
#define musicPaused modtrak_ft2_musicPaused
#define note2Period modtrak_ft2_note2Period
#define panningTab modtrak_ft2_panningTab
#define patt modtrak_ft2_patt
#define pattLens modtrak_ft2_pattLens
#define pauseMusic modtrak_ft2_pauseMusic
#define quickVolSizeVal modtrak_ft2_quickVolSizeVal
#define realReplayRate modtrak_ft2_realReplayRate
#define resumeMusic modtrak_ft2_resumeMusic
#define setAmp modtrak_ft2_setAmp
#define setInterpolation modtrak_ft2_setInterpolation
#define setMasterVol modtrak_ft2_setMasterVol
#define setPos modtrak_ft2_setPos
#define setVolumeRamping modtrak_ft2_setVolumeRamping
#define song modtrak_ft2_song
#define speedVal modtrak_ft2_speedVal
#define startMusic modtrak_ft2_startMusic
#define startPlaying modtrak_ft2_startPlaying
#define stm modtrak_ft2_stm
#define stopMusic modtrak_ft2_stopMusic
#define stopPlaying modtrak_ft2_stopPlaying
#define stopVoices modtrak_ft2_stopVoices
#define toggleMusic modtrak_ft2_toggleMusic
#define updateReplayRate modtrak_ft2_updateReplayRate
#define vibSineTab modtrak_ft2_vibSineTab
#define vibTab modtrak_ft2_vibTab
#define volumeRampingFlag modtrak_ft2_volumeRampingFlag
