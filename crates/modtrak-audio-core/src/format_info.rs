use crate::tracker::{SampleDetail, TrackerExtraMetadata};

#[derive(Debug, Clone, Default)]
pub struct ParsedTrackerHeaders {
    pub title: String,
    pub format_long: String,
    pub channels: usize,
    pub orders: usize,
    pub patterns: usize,
    pub samples: Vec<String>,
    pub instruments: Vec<String>,
    pub extra: TrackerExtraMetadata,
}

/// Merge format-specific header metadata into `target` without clobbering
/// non-empty fields already provided by a decoder backend.
pub fn merge_extra(target: &mut TrackerExtraMetadata, parsed: TrackerExtraMetadata) {
    if target.format_short.is_empty() {
        target.format_short = parsed.format_short;
    }
    if target.original_format.is_empty() {
        target.original_format = parsed.original_format;
    }
    if target.container.is_empty() {
        target.container = parsed.container;
    }
    if target.tracker.is_empty() {
        target.tracker = parsed.tracker;
    }
    if target.artist.is_empty() {
        target.artist = parsed.artist;
    }
    if target.date.is_empty() {
        target.date = parsed.date;
    }
    if target.message.is_empty() {
        target.message = parsed.message;
    }
    if target.warnings.is_empty() {
        target.warnings = parsed.warnings;
    }
    if target.duration_seconds.is_none() {
        target.duration_seconds = parsed.duration_seconds;
    }
    if target.initial_speed.is_none() {
        target.initial_speed = parsed.initial_speed;
    }
    if target.initial_tempo.is_none() {
        target.initial_tempo = parsed.initial_tempo;
    }
    if target.global_volume.is_none() {
        target.global_volume = parsed.global_volume;
    }
    if target.mix_volume.is_none() {
        target.mix_volume = parsed.mix_volume;
    }
    if target.pan_separation.is_none() {
        target.pan_separation = parsed.pan_separation;
    }
    if target.restart_position.is_none() {
        target.restart_position = parsed.restart_position;
    }
    if target.format_specific.is_empty() {
        target.format_specific = parsed.format_specific;
    }
    if target.sample_details.is_empty() {
        target.sample_details = parsed.sample_details;
    }
}

/// Parse format-specific header details from raw tracker module bytes.
///
/// Returns `None` if the bytes do not match a recognized `.it`, `.xm`, `.s3m`,
/// or `.mod` header.
pub fn parse_tracker_headers(bytes: &[u8]) -> Option<ParsedTrackerHeaders> {
    if bytes.starts_with(b"IMPM") {
        return parse_it(bytes);
    }
    if bytes.starts_with(b"Extended Module: ") {
        return parse_xm(bytes);
    }
    if bytes.len() >= 48 && &bytes[44..48] == b"SCRM" {
        return parse_s3m(bytes);
    }
    parse_mod(bytes)
}

fn estimate_duration_seconds(total_rows: usize, speed: u16, tempo: u16) -> Option<f64> {
    if total_rows == 0 {
        return None;
    }
    let eff_speed = f64::from(speed.max(1));
    let eff_tempo = f64::from(tempo.max(32));
    let secs = (total_rows as f64) * (2.5 / eff_tempo) * eff_speed;
    (secs.is_finite() && secs > 0.0).then_some(secs)
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u16_be(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Decodes a NUL-terminated tracker header string using DOS CP437 for extended bytes (`0x80..=0xFF`).
fn read_ascii_z(bytes: &[u8]) -> String {
    const CP437_HIGH: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ',
        'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú',
        'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡',
        '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
        '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘',
        '┌', '█', '▄', '▌', '▐', '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ',
        '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²',
        '■', '\u{00A0}',
    ];
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let s: String = bytes[..end]
        .iter()
        .map(|&b| match b {
            0x20..=0x7E => char::from(b),
            0x80..=0xFF => CP437_HIGH[usize::from(b - 0x80)],
            _ => ' ',
        })
        .collect();
    s.trim_end().to_owned()
}

fn decode_cwtv_it(cwtv: u16) -> String {
    let hi = (cwtv >> 12) & 0x0F;
    let ver = cwtv & 0x0FFF;
    let maj = (ver >> 8) & 0x0F;
    let min = ver & 0xFF;
    match hi {
        0 => format!("Impulse Tracker {maj}.{min:02x}"),
        1 => format!("Schism Tracker (0x{cwtv:04X})"),
        5 => format!("OpenMPT {maj}.{min:02x}"),
        6 => format!("BeRoTracker {maj}.{min:02x}"),
        7 => format!("ITMC / ChibiTracker {maj}.{min:02x}"),
        _ => format!("Tracker 0x{cwtv:04X}"),
    }
}

fn decode_cwtv_s3m(cwtv: u16) -> String {
    let tracker_id = (cwtv >> 12) & 0x0F;
    let maj = (cwtv >> 8) & 0x0F;
    let min = cwtv & 0xFF;
    match tracker_id {
        1 => format!("Scream Tracker {maj}.{min:02x}"),
        2 => format!("Imago Orpheus {maj}.{min:02x}"),
        3 => format!("Impulse Tracker {maj}.{min:02x}"),
        4 => format!("Schism Tracker (0x{cwtv:04X})"),
        5 => format!("OpenMPT {maj}.{min:02x}"),
        6 => format!("BeRoTracker {maj}.{min:02x}"),
        _ => format!("Tracker 0x{cwtv:04X}"),
    }
}

fn parse_it(bytes: &[u8]) -> Option<ParsedTrackerHeaders> {
    if bytes.len() < 192 {
        return None;
    }
    let title = read_ascii_z(bytes.get(4..30)?);
    let highlight = read_u16_le(bytes, 30)?;
    let ord_num = usize::from(read_u16_le(bytes, 32)?);
    let ins_num = usize::from(read_u16_le(bytes, 34)?);
    let smp_num = usize::from(read_u16_le(bytes, 36)?);
    let pat_num = usize::from(read_u16_le(bytes, 38)?);
    let cwtv = read_u16_le(bytes, 40)?;
    let cmwt = read_u16_le(bytes, 42)?;
    let flags = read_u16_le(bytes, 44)?;
    let special = read_u16_le(bytes, 46)?;
    let global_vol = *bytes.get(48)?;
    let mix_vol = *bytes.get(49)?;
    let init_speed = *bytes.get(50)?;
    let init_tempo = *bytes.get(51)?;
    let pan_sep = *bytes.get(52)?;
    let pwd = *bytes.get(53)?;
    let msg_len = usize::from(read_u16_le(bytes, 54)?);
    let msg_off = usize::try_from(read_u32_le(bytes, 56)?).ok()?;

    let active_channels = bytes
        .get(64..128)?
        .iter()
        .filter(|&&pan| pan < 128)
        .count()
        .max(1);

    let message = if (special & 0x0001) != 0 && msg_len > 0 {
        if let Some(raw_msg) = bytes.get(msg_off..msg_off.saturating_add(msg_len)) {
            let end = raw_msg
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(raw_msg.len());
            raw_msg[..end]
                .iter()
                .map(|&b| match b {
                    b'\r' | b'\n' => '\n',
                    0x20..=0x7E => char::from(b),
                    _ => ' ',
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let mut format_specific = vec![
        ("Created With".to_owned(), decode_cwtv_it(cwtv)),
        (
            "Compatible With".to_owned(),
            format!("IT {}.{:02x}", (cmwt >> 8) & 0x0F, cmwt & 0xFF),
        ),
        (
            "Output".to_owned(),
            if (flags & 0x0001) != 0 {
                "Stereo"
            } else {
                "Mono"
            }
            .to_owned(),
        ),
        (
            "Mode".to_owned(),
            if (flags & 0x0004) != 0 {
                "Instrument Mode"
            } else {
                "Sample Mode"
            }
            .to_owned(),
        ),
        (
            "Slides".to_owned(),
            if (flags & 0x0008) != 0 {
                "Linear"
            } else {
                "Amiga"
            }
            .to_owned(),
        ),
        (
            "Effects".to_owned(),
            if (flags & 0x0010) != 0 {
                "Old Effects"
            } else {
                "IT Effects"
            }
            .to_owned(),
        ),
    ];
    if (flags & 0x0020) != 0 {
        format_specific.push(("Gxx Memory".to_owned(), "Linked".to_owned()));
    }
    if (flags & 0x0040) != 0 {
        format_specific.push(("MIDI Pitch".to_owned(), format!("Enabled (PWD {pwd})")));
    }
    let hl_minor = highlight & 0xFF;
    let hl_major = (highlight >> 8) & 0xFF;
    if hl_minor > 0 || hl_major > 0 {
        format_specific.push((
            "Row Highlight".to_owned(),
            format!("{hl_minor} / {hl_major}"),
        ));
    }

    let ins_table_off = 192 + ord_num;
    let smp_table_off = ins_table_off + ins_num * 4;

    let mut instruments = Vec::with_capacity(ins_num.min(256));
    for i in 0..ins_num.min(256) {
        let name = read_u32_le(bytes, ins_table_off + i * 4)
            .and_then(|off| usize::try_from(off).ok())
            .and_then(|off| bytes.get(off..off + 64))
            .filter(|hdr| hdr.starts_with(b"IMPI"))
            .map(|hdr| read_ascii_z(&hdr[32..58]))
            .unwrap_or_default();
        instruments.push(name);
    }

    let mut samples = Vec::with_capacity(smp_num.min(256));
    let mut sample_details = Vec::with_capacity(smp_num.min(256));
    for i in 0..smp_num.min(256) {
        if let Some(hdr) = read_u32_le(bytes, smp_table_off + i * 4)
            .and_then(|off| usize::try_from(off).ok())
            .and_then(|off| bytes.get(off..off + 80))
            .filter(|hdr| hdr.starts_with(b"IMPS"))
        {
            let name = read_ascii_z(&hdr[20..46]);
            let sflags = hdr[18];
            let vol = hdr[19];
            let length_samples = read_u32_le(hdr, 48).unwrap_or(0);
            let c5_speed = read_u32_le(hdr, 60).filter(|&r| r > 0);
            let is_16bit = (sflags & 0x02) != 0;
            let is_stereo = (sflags & 0x04) != 0;
            let compressed = (sflags & 0x08) != 0;
            let looped = (sflags & 0x10) != 0;
            let sustain_loop = (sflags & 0x20) != 0;
            let ch = if is_stereo { 2_u32 } else { 1_u32 };
            let bps = if is_16bit { 2_u32 } else { 1_u32 };
            let length_bytes = length_samples.saturating_mul(ch).saturating_mul(bps);
            samples.push(name.clone());
            sample_details.push(SampleDetail {
                name,
                length_bytes: Some(length_bytes),
                bits: Some(if is_16bit { 16 } else { 8 }),
                channels: Some(if is_stereo { 2 } else { 1 }),
                looped,
                sustain_loop,
                volume: Some(vol),
                finetune: None,
                c5_speed,
                compressed,
            });
        } else {
            samples.push(String::new());
            sample_details.push(SampleDetail::default());
        }
    }

    let mut it_total_rows = 0_usize;
    if let Some(orders_slice) = bytes.get(0xC0..0xC0 + ord_num) {
        let pat_table_off = 0xC0 + ord_num + ins_num * 4 + smp_num * 4;
        for &ord in orders_slice {
            if ord == 255 {
                break;
            }
            if ord == 254 {
                continue;
            }
            let pat_rows = read_u32_le(bytes, pat_table_off + usize::from(ord) * 4)
                .and_then(|off| usize::try_from(off).ok())
                .and_then(|off| read_u16_le(bytes, off + 2))
                .map(usize::from)
                .filter(|&r| r > 0 && r <= 256)
                .unwrap_or(64);
            it_total_rows = it_total_rows.saturating_add(pat_rows);
        }
    }
    let duration_seconds =
        estimate_duration_seconds(it_total_rows, u16::from(init_speed), u16::from(init_tempo));

    Some(ParsedTrackerHeaders {
        title,
        format_long: "Impulse Tracker".to_owned(),
        channels: active_channels,
        orders: ord_num,
        patterns: pat_num,
        samples,
        instruments,
        extra: TrackerExtraMetadata {
            format_short: "IT".to_owned(),
            tracker: decode_cwtv_it(cwtv),
            message,
            duration_seconds,
            initial_speed: Some(u16::from(init_speed)),
            initial_tempo: Some(u16::from(init_tempo)),
            global_volume: Some(u16::from(global_vol)),
            mix_volume: Some(u16::from(mix_vol)),
            pan_separation: Some(pan_sep),
            format_specific,
            sample_details,
            ..TrackerExtraMetadata::default()
        },
    })
}

fn parse_xm(bytes: &[u8]) -> Option<ParsedTrackerHeaders> {
    if bytes.len() < 80 {
        return None;
    }
    let title = read_ascii_z(bytes.get(17..37)?);
    let tracker = read_ascii_z(bytes.get(38..58)?);
    let version = read_u16_le(bytes, 58)?;
    let ord_num = usize::from(read_u16_le(bytes, 64)?);
    let restart_pos = read_u16_le(bytes, 66)?;
    let channels = usize::from(read_u16_le(bytes, 68)?);
    let patterns = usize::from(read_u16_le(bytes, 70)?);
    let ins_num = usize::from(read_u16_le(bytes, 72)?);
    let flags = read_u16_le(bytes, 74)?;
    let init_speed = read_u16_le(bytes, 76)?;
    let init_tempo = read_u16_le(bytes, 78)?;

    let ver_str = format!("{}.{:02x}", version >> 8, version & 0xFF);
    let freq_table = if (flags & 0x0001) != 0 {
        "Linear"
    } else {
        "Amiga"
    };

    let format_specific = vec![
        ("Version".to_owned(), ver_str),
        ("Freq Table".to_owned(), freq_table.to_owned()),
        ("Restart Pos".to_owned(), format!("Order {restart_pos}")),
    ];

    let mut pat_rows = Vec::with_capacity(patterns.min(256));
    if let Some(hdr_len) = read_u32_le(bytes, 60).and_then(|v| usize::try_from(v).ok()) {
        let mut cursor = 60usize.saturating_add(hdr_len);
        for _ in 0..patterns.min(256) {
            let Some(p_hdr_len) = read_u32_le(bytes, cursor).and_then(|v| usize::try_from(v).ok())
            else {
                break;
            };
            let rows = read_u16_le(bytes, cursor + 5)
                .map(usize::from)
                .filter(|&r| r > 0 && r <= 256)
                .unwrap_or(64);
            let packed_size = read_u16_le(bytes, cursor + 7).map(usize::from).unwrap_or(0);
            pat_rows.push(rows);
            cursor = cursor.saturating_add(p_hdr_len).saturating_add(packed_size);
        }
    }
    let xm_total_rows = if let Some(order_table) = bytes.get(80..80 + ord_num.min(256)) {
        order_table
            .iter()
            .map(|&pat| pat_rows.get(usize::from(pat)).copied().unwrap_or(64))
            .sum()
    } else {
        ord_num.saturating_mul(64)
    };
    let duration_seconds = estimate_duration_seconds(xm_total_rows, init_speed, init_tempo);

    Some(ParsedTrackerHeaders {
        title,
        format_long: "FastTracker II Extended Module".to_owned(),
        channels,
        orders: ord_num,
        patterns,
        samples: Vec::new(),
        instruments: Vec::new(),
        extra: TrackerExtraMetadata {
            format_short: "XM".to_owned(),
            tracker,
            duration_seconds,
            initial_speed: Some(init_speed),
            initial_tempo: Some(init_tempo),
            restart_position: Some(restart_pos),
            format_specific,
            ..TrackerExtraMetadata::default()
        },
    })
    .map(|mut parsed| {
        if ins_num > 0 {
            parsed.instruments = vec![String::new(); ins_num.min(256)];
        }
        parsed
    })
}

fn parse_s3m(bytes: &[u8]) -> Option<ParsedTrackerHeaders> {
    if bytes.len() < 96 {
        return None;
    }
    let title = read_ascii_z(bytes.get(0..28)?);
    let ord_num = usize::from(read_u16_le(bytes, 32)?);
    let ins_num = usize::from(read_u16_le(bytes, 34)?);
    let pat_num = usize::from(read_u16_le(bytes, 36)?);
    let flags = read_u16_le(bytes, 38)?;
    let cwtv = read_u16_le(bytes, 40)?;
    let ffv = read_u16_le(bytes, 42)?;
    let global_vol = *bytes.get(48)?;
    let init_speed = *bytes.get(49)?;
    let init_tempo = *bytes.get(50)?;
    let master_vol_byte = *bytes.get(51)?;
    let stereo = (master_vol_byte & 0x80) != 0;
    let master_vol = master_vol_byte & 0x7F;

    let active_channels = bytes
        .get(64..96)?
        .iter()
        .filter(|&&ch| ch < 32)
        .count()
        .max(1);

    let tracker = decode_cwtv_s3m(cwtv);
    let sample_fmt = match ffv {
        1 => "Signed PCM",
        2 => "Unsigned PCM",
        _ => "Unknown",
    };

    let mut flag_list = Vec::new();
    if (flags & 0x01) != 0 {
        flag_list.push("ST2 Vibrato");
    }
    if (flags & 0x02) != 0 {
        flag_list.push("ST2 Tempo");
    }
    if (flags & 0x04) != 0 {
        flag_list.push("Amiga Slides");
    }
    if (flags & 0x08) != 0 {
        flag_list.push("0-Vol Opt");
    }
    if (flags & 0x10) != 0 {
        flag_list.push("Amiga Limits");
    }
    if (flags & 0x20) != 0 {
        flag_list.push("Filter/SFX");
    }
    if (flags & 0x40) != 0 {
        flag_list.push("Fast Vol Slides");
    }

    let mut format_specific = vec![
        ("Sample Format".to_owned(), sample_fmt.to_owned()),
        (
            "Output".to_owned(),
            format!(
                "{} (Master Vol {master_vol})",
                if stereo { "Stereo" } else { "Mono" }
            ),
        ),
    ];
    if !flag_list.is_empty() {
        format_specific.push(("Flags".to_owned(), flag_list.join(", ")));
    }

    let ins_ptr_off = 96 + ord_num;
    let mut samples = Vec::with_capacity(ins_num.min(256));
    let mut sample_details = Vec::with_capacity(ins_num.min(256));
    for i in 0..ins_num.min(256) {
        if let Some(hdr) = read_u16_le(bytes, ins_ptr_off + i * 2)
            .map(|p| usize::from(p) * 16)
            .and_then(|off| bytes.get(off..off + 80))
        {
            let kind = hdr[0];
            let name = read_ascii_z(&hdr[48..76]);
            if kind == 1 {
                let len = read_u32_le(hdr, 16).unwrap_or(0);
                let vol = hdr[28];
                let sflags = hdr[31];
                let c2spd = read_u32_le(hdr, 32).filter(|&r| r > 0);
                let looped = (sflags & 0x01) != 0;
                let is_stereo = (sflags & 0x02) != 0;
                let is_16bit = (sflags & 0x04) != 0;
                let ch = if is_stereo { 2_u32 } else { 1_u32 };
                let bps = if is_16bit { 2_u32 } else { 1_u32 };
                samples.push(name.clone());
                sample_details.push(SampleDetail {
                    name,
                    length_bytes: Some(len.saturating_mul(ch).saturating_mul(bps)),
                    bits: Some(if is_16bit { 16 } else { 8 }),
                    channels: Some(if is_stereo { 2 } else { 1 }),
                    looped,
                    sustain_loop: false,
                    volume: Some(vol),
                    finetune: None,
                    c5_speed: c2spd,
                    compressed: false,
                });
            } else {
                samples.push(name.clone());
                sample_details.push(SampleDetail {
                    name,
                    ..SampleDetail::default()
                });
            }
        } else {
            samples.push(String::new());
            sample_details.push(SampleDetail::default());
        }
    }

    let s3m_valid_orders = bytes
        .get(0x60..0x60 + ord_num)
        .map(|slice| {
            slice
                .iter()
                .take_while(|&&o| o != 255)
                .filter(|&&o| o != 254)
                .count()
        })
        .unwrap_or(ord_num);
    let duration_seconds = estimate_duration_seconds(
        s3m_valid_orders.saturating_mul(64),
        u16::from(init_speed),
        u16::from(init_tempo),
    );

    Some(ParsedTrackerHeaders {
        title,
        format_long: "Scream Tracker 3".to_owned(),
        channels: active_channels,
        orders: ord_num,
        patterns: pat_num,
        samples,
        instruments: Vec::new(),
        extra: TrackerExtraMetadata {
            format_short: "S3M".to_owned(),
            tracker,
            duration_seconds,
            initial_speed: Some(u16::from(init_speed)),
            initial_tempo: Some(u16::from(init_tempo)),
            global_volume: Some(u16::from(global_vol)),
            format_specific,
            sample_details,
            ..TrackerExtraMetadata::default()
        },
    })
}

fn mod_tag_channels(tag: &[u8]) -> Option<(usize, &'static str)> {
    match tag {
        b"M.K." | b"M!K!" | b"M&K!" | b"N.T." | b"FEST" | b"NSMS" | b"LARD" => {
            Some((4, "ProTracker MOD"))
        }
        b"FLT4" | b"EXO4" => Some((4, "StarTrekker MOD")),
        b"FLT8" | b"EXO8" => Some((8, "StarTrekker 8ch MOD")),
        b"CD81" | b"OCTA" | b"OKTA" => Some((8, "Oktalyzer / 8ch MOD")),
        b"FA04" => Some((4, "Digital Tracker 4ch MOD")),
        b"FA06" => Some((6, "Digital Tracker 6ch MOD")),
        b"FA08" => Some((8, "Digital Tracker 8ch MOD")),
        b"TDZ1" => Some((1, "TakeTracker 1ch MOD")),
        b"TDZ2" => Some((2, "TakeTracker 2ch MOD")),
        b"TDZ3" => Some((3, "TakeTracker 3ch MOD")),
        [c, b'C', b'H', b'N'] if c.is_ascii_digit() && *c != b'0' => {
            Some((usize::from(*c - b'0'), "FastTracker MOD"))
        }
        [a, b, b'C', b'H'] | [a, b, b'C', b'N'] if a.is_ascii_digit() && b.is_ascii_digit() => {
            let ch = usize::from(*a - b'0') * 10 + usize::from(*b - b'0');
            (ch > 0).then_some((ch, "FastTracker MOD"))
        }
        _ => None,
    }
}

fn estimate_mod_duration_seconds(
    bytes: &[u8],
    pattern_base: usize,
    order_table: &[u8],
    song_len: usize,
    channels: usize,
) -> Option<f64> {
    let orders = song_len.min(128);
    if orders == 0 || channels == 0 {
        return None;
    }
    let pat_stride = 64_usize.checked_mul(channels)?.checked_mul(4)?;
    let mut visited = vec![false; orders * 64];
    let mut speed = 6_u16;
    let mut tempo = 125_u16;
    let mut total_secs = 0.0_f64;
    let mut order = 0_usize;
    let mut row = 0_usize;
    let mut loop_start = 0_usize;
    let mut loop_left = 0_u8;

    for _ in 0..(orders * 64 * 16) {
        if order >= orders || row >= 64 {
            break;
        }
        if loop_left == 0 && visited[order * 64 + row] {
            break;
        }
        visited[order * 64 + row] = true;

        let pat = usize::from(order_table[order]);
        let row_off = pattern_base + pat * pat_stride + row * channels * 4;
        let mut jump_order: Option<usize> = None;
        let mut break_row: Option<usize> = None;
        let mut loop_back = false;

        if let Some(row_bytes) = bytes.get(row_off..row_off + channels * 4) {
            for ch in 0..channels {
                let cmd = row_bytes[ch * 4 + 2] & 0x0F;
                let param = row_bytes[ch * 4 + 3];
                match cmd {
                    0x0B => jump_order = Some(usize::from(param)),
                    0x0D => {
                        let br = usize::from((param >> 4) * 10 + (param & 0x0F));
                        break_row = Some(if br < 64 { br } else { 0 });
                    }
                    0x0E if (param >> 4) == 6 => {
                        let cnt = param & 0x0F;
                        if cnt == 0 {
                            loop_start = row;
                        } else if loop_left == 0 {
                            loop_left = cnt;
                            loop_back = true;
                        } else {
                            loop_left -= 1;
                            if loop_left > 0 {
                                loop_back = true;
                            }
                        }
                    }
                    0x0F => {
                        if param >= 0x20 {
                            tempo = u16::from(param);
                        } else if param >= 0x01 {
                            speed = u16::from(param);
                        }
                    }
                    _ => {}
                }
            }
        }

        total_secs += (f64::from(speed) * 2.5) / f64::from(tempo);

        if loop_back {
            row = loop_start;
        } else if let Some(jo) = jump_order {
            order = jo;
            row = break_row.unwrap_or(0);
            loop_start = 0;
            loop_left = 0;
        } else if let Some(br) = break_row {
            order += 1;
            row = br;
            loop_start = 0;
            loop_left = 0;
        } else {
            row += 1;
            if row >= 64 {
                order += 1;
                row = 0;
                loop_start = 0;
                loop_left = 0;
            }
        }
    }

    (total_secs > 0.0 && total_secs.is_finite()).then_some(total_secs)
}

fn parse_mod(bytes: &[u8]) -> Option<ParsedTrackerHeaders> {
    let tag_info = bytes
        .get(1080..1084)
        .and_then(|tag| mod_tag_channels(tag).map(|(ch, fmt)| (tag, ch, fmt)));

    let (sample_count, channels, format_long, tag_label, orders_off) =
        if let Some((tag, ch, fmt)) = tag_info {
            let tag_str = String::from_utf8_lossy(tag).into_owned();
            (31_usize, ch, fmt.to_owned(), tag_str, 950_usize)
        } else if bytes.len() >= 600 {
            // 15-sample SoundTracker fallback only if title and orders look plausible
            let len = *bytes.get(470)?;
            if len == 0 || len > 128 {
                return None;
            }
            (
                15_usize,
                4_usize,
                "SoundTracker MOD (15-sample)".to_owned(),
                "15-sample".to_owned(),
                470_usize,
            )
        } else {
            return None;
        };

    let title = read_ascii_z(bytes.get(0..20)?);
    let song_len = usize::from(*bytes.get(orders_off)?);
    let restart_byte = *bytes.get(orders_off + 1)?;
    let order_table = bytes.get(orders_off + 2..orders_off + 130)?;
    let max_pat = order_table
        .iter()
        .take(song_len.min(128))
        .copied()
        .max()
        .map_or(0, |p| usize::from(p) + 1);

    let mut samples = Vec::with_capacity(sample_count);
    let mut sample_details = Vec::with_capacity(sample_count);
    for i in 0..sample_count {
        let off = 20 + i * 30;
        let hdr = bytes.get(off..off + 30)?;
        let name = read_ascii_z(&hdr[0..22]);
        let len_words = read_u16_be(hdr, 22).unwrap_or(0);
        let ft_raw = hdr[24] & 0x0F;
        let finetune = if ft_raw >= 8 {
            (ft_raw as i8) - 16
        } else {
            ft_raw as i8
        };
        let vol = hdr[25];
        let loop_len_words = read_u16_be(hdr, 28).unwrap_or(0);
        let length_bytes = u32::from(len_words) * 2;
        samples.push(name.clone());
        sample_details.push(SampleDetail {
            name,
            length_bytes: Some(length_bytes),
            bits: Some(8),
            channels: Some(1),
            looped: loop_len_words > 1,
            sustain_loop: false,
            volume: Some(vol),
            finetune: Some(finetune),
            c5_speed: None,
            compressed: false,
        });
    }

    let mut format_specific = vec![
        ("Signature".to_owned(), tag_label),
        ("Sample Slots".to_owned(), sample_count.to_string()),
    ];
    let restart_pos = (restart_byte < 128 && usize::from(restart_byte) < song_len)
        .then_some(u16::from(restart_byte));
    if let Some(rp) = restart_pos
        && rp > 0
    {
        format_specific.push(("Restart Pos".to_owned(), format!("Order {rp}")));
    }

    let pattern_base = if sample_count == 31 { 1084 } else { 600 };
    let duration_seconds =
        estimate_mod_duration_seconds(bytes, pattern_base, order_table, song_len, channels)
            .or_else(|| estimate_duration_seconds(song_len.saturating_mul(64), 6, 125));

    Some(ParsedTrackerHeaders {
        title,
        format_long,
        channels,
        orders: song_len,
        patterns: max_pat,
        samples,
        instruments: Vec::new(),
        extra: TrackerExtraMetadata {
            format_short: "MOD".to_owned(),
            duration_seconds,
            restart_position: restart_pos,
            format_specific,
            sample_details,
            ..TrackerExtraMetadata::default()
        },
    })
}
