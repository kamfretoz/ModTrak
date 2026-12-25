#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectCategory {
    None,
    General,
    Global,
    Volume,
    Panning,
    Pitch,
}

/// Row-wide commands from every channel's effect token, space separated.
/// Cells are the tracker's formatted channel cells (note, inst, vol, effect).
pub fn row_globals<'a>(cells: impl IntoIterator<Item = &'a str>, format_short: &str) -> String {
    let mut out = String::new();
    for cell in cells {
        let Some(fx) = cell.split_whitespace().nth(3) else {
            continue;
        };
        if decode_effect(format_short, fx).1 != EffectCategory::Global {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(fx);
    }
    out
}

/// Classify and describe a tracker effect token (e.g., `E93`, `308`, `B02`, `S8F`).
pub fn decode_effect(format_short: &str, eff_str: &str) -> (&'static str, EffectCategory) {
    let trimmed = eff_str.trim();
    if trimmed.is_empty() || trimmed.chars().all(|c| c == '.') {
        return ("", EffectCategory::None);
    }
    let bytes = trimmed.as_bytes();
    let cmd = bytes[0].to_ascii_uppercase() as char;
    let p1 = bytes.get(1).copied().unwrap_or(b'0').to_ascii_uppercase() as char;
    let is_it_s3m = matches!(
        format_short,
        "IT" | "S3M"
            | "MPTM"
            | "STM"
            | "STX"
            | "PTM"
            | "DSM"
            | "AMF"
            | "GDM"
            | "PLM"
            | "PSM"
            | "DMF"
            | "IMF"
            | "MDL"
    );

    if is_it_s3m {
        return match cmd {
            'A' => ("Set Speed", EffectCategory::Global),
            'B' => ("Position Jump", EffectCategory::Global),
            'C' => ("Pattern Break", EffectCategory::Global),
            'D' => ("Volume Slide", EffectCategory::Volume),
            'E' => ("Portamento Down", EffectCategory::Pitch),
            'F' => ("Portamento Up", EffectCategory::Pitch),
            'G' => ("Tone Portamento", EffectCategory::Pitch),
            'H' => ("Vibrato", EffectCategory::Pitch),
            'I' => ("Tremor", EffectCategory::Volume),
            'J' => ("Arpeggio", EffectCategory::Pitch),
            'K' => ("Vibrato + Vol Slide", EffectCategory::Volume),
            'L' => ("Tone Porta + Vol Slide", EffectCategory::Volume),
            'M' => ("Set Channel Volume", EffectCategory::Volume),
            'N' => ("Channel Vol Slide", EffectCategory::Volume),
            'O' => ("Sample Offset", EffectCategory::General),
            'P' => ("Panning Slide", EffectCategory::Panning),
            'Q' => ("Retrigger Note", EffectCategory::General),
            'R' => ("Tremolo", EffectCategory::Volume),
            'S' => match p1 {
                '1' => ("Glissando Control", EffectCategory::Pitch),
                '2' => ("Set Finetune", EffectCategory::Pitch),
                '3' => ("Set Vibrato Waveform", EffectCategory::Pitch),
                '4' => ("Set Tremolo Waveform", EffectCategory::Volume),
                '5' => ("Set Panbrello Waveform", EffectCategory::Panning),
                '6' => ("Fine Pattern Delay", EffectCategory::Global),
                '7' => ("NNA / Envelope Control", EffectCategory::General),
                '8' => ("Set Panning", EffectCategory::Panning),
                '9' => ("Sound Control (Surround)", EffectCategory::Panning),
                'A' => ("High Sample Offset", EffectCategory::General),
                'B' => ("Pattern Loop", EffectCategory::Global),
                'C' => ("Note Cut", EffectCategory::Volume),
                'D' => ("Note Delay", EffectCategory::General),
                'E' => ("Pattern Delay", EffectCategory::Global),
                'F' => ("Set Active Macro", EffectCategory::Global),
                _ => ("Extended Command", EffectCategory::General),
            },
            'T' => ("Set Tempo / Tempo Slide", EffectCategory::Global),
            'U' => ("Fine Vibrato", EffectCategory::Pitch),
            'V' => ("Set Global Volume", EffectCategory::Global),
            'W' => ("Global Volume Slide", EffectCategory::Global),
            'X' => ("Set Panning", EffectCategory::Panning),
            'Y' => ("Panbrello", EffectCategory::Panning),
            'Z' => ("MIDI / Filter Macro", EffectCategory::General),
            _ => ("Effect Command", EffectCategory::General),
        };
    }

    // MOD / XM (ProTracker & FastTracker II)
    match cmd {
        '0' => ("Arpeggio", EffectCategory::Pitch),
        '1' => ("Portamento Up", EffectCategory::Pitch),
        '2' => ("Portamento Down", EffectCategory::Pitch),
        '3' => ("Tone Portamento", EffectCategory::Pitch),
        '4' => ("Vibrato", EffectCategory::Pitch),
        '5' => ("Tone Porta + Vol Slide", EffectCategory::Volume),
        '6' => ("Vibrato + Vol Slide", EffectCategory::Volume),
        '7' => ("Tremolo", EffectCategory::Volume),
        '8' => ("Set Panning", EffectCategory::Panning),
        '9' => ("Sample Offset", EffectCategory::General),
        'A' => ("Volume Slide", EffectCategory::Volume),
        'B' => ("Position Jump", EffectCategory::Global),
        'C' => ("Set Volume", EffectCategory::Volume),
        'D' => ("Pattern Break", EffectCategory::Global),
        'E' => match p1 {
            '0' => ("Amiga LED Filter", EffectCategory::Global),
            '1' => ("Fine Portamento Up", EffectCategory::Pitch),
            '2' => ("Fine Portamento Down", EffectCategory::Pitch),
            '3' => ("Glissando Control", EffectCategory::Pitch),
            '4' => ("Vibrato Waveform", EffectCategory::Pitch),
            '5' => ("Set Finetune", EffectCategory::Pitch),
            '6' => ("Pattern Loop", EffectCategory::Global),
            '7' => ("Tremolo Waveform", EffectCategory::Volume),
            '8' => ("Set Panning (Coarse)", EffectCategory::Panning),
            '9' => ("Retrigger Note", EffectCategory::General),
            'A' => ("Fine Volume Slide Up", EffectCategory::Volume),
            'B' => ("Fine Volume Slide Down", EffectCategory::Volume),
            'C' => ("Note Cut", EffectCategory::Volume),
            'D' => ("Note Delay", EffectCategory::General),
            'E' => ("Pattern Delay", EffectCategory::Global),
            'F' => ("Funk Repeat / Invert Loop", EffectCategory::General),
            _ => ("Extended Effect", EffectCategory::General),
        },
        'F' => ("Set Speed / BPM", EffectCategory::Global),
        'G' => ("Set Global Volume", EffectCategory::Global),
        'H' => ("Global Volume Slide", EffectCategory::Global),
        'K' => ("Key Off", EffectCategory::General),
        'L' => ("Set Envelope Position", EffectCategory::Volume),
        'P' => ("Panning Slide", EffectCategory::Panning),
        'R' => ("Multi Retrig Note", EffectCategory::General),
        'T' => ("Tremor", EffectCategory::Volume),
        'X' => ("Extra Fine Portamento", EffectCategory::Pitch),
        _ => ("Effect Command", EffectCategory::General),
    }
}

pub fn decode_volume_col(vol_str: &str) -> Option<&'static str> {
    let trimmed = vol_str.trim();
    if trimmed.is_empty() || trimmed.chars().all(|c| c == '.') {
        return None;
    }
    let cmd = trimmed.as_bytes()[0].to_ascii_lowercase() as char;
    Some(match cmd {
        'v' => "Set Volume",
        'p' => "Set Panning",
        'c' => "Vol Slide Down",
        'd' => "Vol Slide Up",
        'a' => "Fine Vol Up",
        'b' => "Fine Vol Down",
        'u' => "Vibrato Speed",
        'h' => "Vibrato Depth",
        'l' => "Pan Slide Left",
        'r' => "Pan Slide Right",
        'g' => "Tone Portamento",
        'e' => "Porta Down",
        'f' => "Porta Up",
        _ => "Volume Command",
    })
}
