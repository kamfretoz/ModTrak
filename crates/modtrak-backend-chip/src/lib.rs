//! Chiptune & Retro Computer Decoder Backend for ModTrak.
#![cfg_attr(debug_assertions, deny(warnings))]

mod amiga_custom;
mod ay;
mod furnace;
mod gbs;
mod hes;
mod hvl;
pub mod hvsc;
mod nes;
mod opl;
mod sap;
mod sid;
mod snes;
mod vgm;
mod ym;
mod zsm;

use std::path::Path;

use modtrak_audio_core::chip::{ChipBackend, ChipBackendError, ChipMetadata};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use ym2149_sndh_replayer::is_sndh_data;

pub use crate::amiga_custom::{AmigaCustomBackend, is_amiga_custom_bytes, uade123_available};
pub use crate::ay::{AyChipBackend, is_ay_format_bytes};
pub use crate::furnace::{FurnaceChipBackend, is_furnace_bytes};
pub use crate::gbs::{GbsChipBackend, is_gbs_bytes};
pub use crate::hes::{HesChipBackend, is_hes_bytes};
pub use crate::hvl::HvlChipBackend;
pub use crate::nes::{NesChipBackend, is_nsf_bytes};
pub use crate::opl::{OplChipBackend, looks_like_imago_orpheus_imf};
pub use crate::sap::{SapChipBackend, is_sap_bytes};
pub use crate::sid::SidChipBackend;
pub use crate::snes::{SnesChipBackend, extract_spc_brr_samples, is_spc_bytes};
pub use crate::vgm::{VgmChipBackend, is_vgm_bytes, is_vgz_bytes};
pub use crate::ym::{SndhChipBackend, YmChipBackend};
pub use crate::zsm::{ZsmChipBackend, is_zsm_bytes};

pub(crate) fn push_scope_ring(dst: &mut [f32; CHANNEL_SCOPE_SAMPLES], samples: &[f32]) {
    if samples.is_empty() {
        return;
    }
    if samples.len() >= CHANNEL_SCOPE_SAMPLES {
        let start = samples.len() - CHANNEL_SCOPE_SAMPLES;
        dst.copy_from_slice(&samples[start..]);
    } else {
        let shift = samples.len();
        dst.copy_within(shift.., 0);
        dst[CHANNEL_SCOPE_SAMPLES - shift..].copy_from_slice(samples);
    }
}

fn extension_lower(path_hint: Option<&Path>) -> Option<String> {
    path_hint
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

fn looks_like_ym_or_lha(bytes: &[u8]) -> bool {
    if bytes.len() >= 4
        && matches!(
            &bytes[0..4],
            b"YM2!" | b"YM3!" | b"YM3b" | b"YM4!" | b"YM5!" | b"YM6!"
        )
    {
        return true;
    }
    bytes.len() >= 7 && &bytes[2..5] == b"-lh"
}

#[inline(never)]
fn open_boxed<T: ChipBackend + Send + 'static>(
    build: impl FnOnce() -> Result<T, ChipBackendError>,
) -> Result<Box<dyn ChipBackend + Send>, ChipBackendError> {
    Ok(Box::new(build()?))
}

pub fn open_chip_bytes(
    path_hint: Option<&Path>,
    bytes: &[u8],
    sample_rate: u32,
    duration_override: Option<f64>,
    sid_silence_timeout_secs: Option<f64>,
) -> Result<Box<dyn ChipBackend + Send>, ChipBackendError> {
    if bytes.is_empty() {
        return Err(ChipBackendError::InvalidFile);
    }
    if bytes.len() >= 4 && matches!(&bytes[0..4], b"PSID" | b"RSID") {
        return open_boxed(|| {
            let mut sid = SidChipBackend::from_bytes(
                bytes,
                sample_rate,
                duration_override,
                sid_silence_timeout_secs,
            )?;
            if let Some(path) = path_hint
                && let Some(durations) = hvsc::lookup_songlengths_by_path(path, bytes)
            {
                sid.apply_hvsc_songlengths(&durations);
            }
            Ok(sid)
        });
    }

    let ext = extension_lower(path_hint);
    if matches!(ext.as_deref(), Some("ahx" | "hvl"))
        || bytes
            .get(0..4)
            .is_some_and(|m| matches!(m, b"THX\0" | b"THX\x01" | b"HVL\0" | b"HVL\x01"))
    {
        return open_boxed(|| HvlChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("dro" | "cmf" | "hsc" | "rad" | "wlf"))
        || bytes.get(0..8) == Some(b"DBRAWOPL")
        || bytes.get(0..4) == Some(b"CTMF")
        || bytes.get(0..16) == Some(b"RAD by REALiTY!!")
        || (matches!(ext.as_deref(), Some("imf")) && !looks_like_imago_orpheus_imf(bytes))
    {
        let fmt_ext = ext.as_deref().unwrap_or_else(|| {
            if bytes.get(0..8) == Some(b"DBRAWOPL") {
                "dro"
            } else if bytes.get(0..4) == Some(b"CTMF") {
                "cmf"
            } else {
                "rad"
            }
        });
        return open_boxed(|| OplChipBackend::from_bytes(fmt_ext, bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("vgm" | "vgz")) || is_vgm_bytes(bytes) {
        return open_boxed(|| VgmChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("zsm")) || is_zsm_bytes(bytes) {
        return open_boxed(|| ZsmChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("nsf" | "nsfe")) || is_nsf_bytes(bytes) {
        return open_boxed(|| NesChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("spc")) || is_spc_bytes(bytes) {
        return open_boxed(|| SnesChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("gbs")) || is_gbs_bytes(bytes) {
        return open_boxed(|| GbsChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("sndh")) {
        return open_boxed(|| SndhChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("psg" | "vtx" | "ay" | "pt3")) || is_ay_format_bytes(bytes) {
        return open_boxed(|| AyChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("sap")) || is_sap_bytes(bytes) {
        return open_boxed(|| SapChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("hes")) || is_hes_bytes(bytes) {
        return open_boxed(|| HesChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("fur")) || is_furnace_bytes(bytes) {
        return open_boxed(|| FurnaceChipBackend::from_bytes(bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("tfx" | "mdat" | "fc" | "fc13" | "fc14"))
        || is_amiga_custom_bytes(bytes)
    {
        return open_boxed(|| AmigaCustomBackend::from_bytes(path_hint, bytes, sample_rate));
    }
    if matches!(ext.as_deref(), Some("ym")) || looks_like_ym_or_lha(bytes) {
        return open_boxed(|| YmChipBackend::from_bytes(bytes, sample_rate));
    }
    if is_sndh_data(bytes) {
        let sndh = open_boxed(|| SndhChipBackend::from_bytes(bytes, sample_rate));
        if sndh.is_ok() {
            return sndh;
        }
    }

    Err(ChipBackendError::UnsupportedFormat)
}

pub fn probe_chip_bytes(
    path_hint: Option<&Path>,
    bytes: &[u8],
) -> Result<ChipMetadata, ChipBackendError> {
    if bytes.is_empty() {
        return Err(ChipBackendError::InvalidFile);
    }
    if bytes.len() >= 4 && matches!(&bytes[0..4], b"PSID" | b"RSID") {
        return sid::probe_sid_bytes(bytes);
    }
    let ext = extension_lower(path_hint);
    if matches!(ext.as_deref(), Some("ahx" | "hvl"))
        || bytes
            .get(0..4)
            .is_some_and(|m| matches!(m, b"THX\0" | b"THX\x01" | b"HVL\0" | b"HVL\x01"))
    {
        let hvl = HvlChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(hvl.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("dro" | "cmf" | "hsc" | "rad" | "wlf"))
        || bytes.get(0..8) == Some(b"DBRAWOPL")
        || bytes.get(0..4) == Some(b"CTMF")
        || bytes.get(0..16) == Some(b"RAD by REALiTY!!")
        || (matches!(ext.as_deref(), Some("imf")) && !looks_like_imago_orpheus_imf(bytes))
    {
        let fmt_ext = ext.as_deref().unwrap_or_else(|| {
            if bytes.get(0..8) == Some(b"DBRAWOPL") {
                "dro"
            } else if bytes.get(0..4) == Some(b"CTMF") {
                "cmf"
            } else {
                "rad"
            }
        });
        let opl = OplChipBackend::from_bytes(fmt_ext, bytes, 44_100)?;
        return Ok(opl.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("vgm" | "vgz")) || is_vgm_bytes(bytes) {
        let vgm = VgmChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(vgm.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("zsm")) || is_zsm_bytes(bytes) {
        let zsm = ZsmChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(zsm.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("nsf" | "nsfe")) || is_nsf_bytes(bytes) {
        let nes = NesChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(nes.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("spc")) || is_spc_bytes(bytes) {
        let snes = SnesChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(snes.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("gbs")) || is_gbs_bytes(bytes) {
        let gbs = GbsChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(gbs.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("sndh")) {
        let sndh = SndhChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(sndh.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("psg" | "vtx" | "ay" | "pt3")) || is_ay_format_bytes(bytes) {
        let ay = AyChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(ay.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("sap")) || is_sap_bytes(bytes) {
        let sap = SapChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(sap.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("hes")) || is_hes_bytes(bytes) {
        let hes = HesChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(hes.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("fur")) || is_furnace_bytes(bytes) {
        let fur = FurnaceChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(fur.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("tfx" | "mdat" | "fc" | "fc13" | "fc14"))
        || is_amiga_custom_bytes(bytes)
    {
        let am = AmigaCustomBackend::from_bytes(path_hint, bytes, 44_100)?;
        return Ok(am.metadata().clone());
    }
    if matches!(ext.as_deref(), Some("ym")) || looks_like_ym_or_lha(bytes) {
        let ym = YmChipBackend::from_bytes(bytes, 44_100)?;
        return Ok(ym.metadata().clone());
    }
    if is_sndh_data(bytes)
        && let Ok(sndh) = SndhChipBackend::from_bytes(bytes, 44_100)
    {
        return Ok(sndh.metadata().clone());
    }
    Err(ChipBackendError::UnsupportedFormat)
}
