//! Hardware MIDI output (`MidiSynth` adapter) and non-blocking USB MIDI input bridge.

use std::sync::mpsc::{self, Receiver};

use modtrak_audio_core::{
    MidiBackendId,
    midi::{MidiMessageData, MidiSynth, MidiSynthError, validate_midi_sample_rate},
};

#[cfg(feature = "midi-hardware")]
const MIDI_IN_CHANNEL_CAP: usize = 256;
const MIDI_IN_POLL_BURST: usize = 64;

/// Raw MIDI output destination (real `midir::MidiOutputConnection` or test double).
pub trait HardwareMidiSink: Send {
    fn send_raw(&mut self, bytes: &[u8]);
}

#[cfg(feature = "midi-hardware")]
struct MidirOutSink(midir::MidiOutputConnection);

#[cfg(feature = "midi-hardware")]
impl HardwareMidiSink for MidirOutSink {
    fn send_raw(&mut self, bytes: &[u8]) {
        let _ = self.0.send(bytes);
    }
}

/// Enumerate available system MIDI output port names.
pub fn list_midi_output_ports() -> Vec<String> {
    #[cfg(feature = "midi-hardware")]
    {
        let Ok(out) = midir::MidiOutput::new("ModTrak") else {
            return Vec::new();
        };
        out.ports()
            .into_iter()
            .filter_map(|p| out.port_name(&p).ok())
            .collect()
    }
    #[cfg(not(feature = "midi-hardware"))]
    {
        Vec::new()
    }
}

/// Enumerate available system MIDI input port names.
pub fn list_midi_input_ports() -> Vec<String> {
    #[cfg(feature = "midi-hardware")]
    {
        let Ok(inp) = midir::MidiInput::new("ModTrak") else {
            return Vec::new();
        };
        inp.ports()
            .into_iter()
            .filter_map(|p| inp.port_name(&p).ok())
            .collect()
    }
    #[cfg(not(feature = "midi-hardware"))]
    {
        Vec::new()
    }
}

#[cfg(feature = "midi-hardware")]
fn pick_port<'a, T: midir::MidiIO>(
    io: &T,
    ports: &'a [T::Port],
    selector: Option<&str>,
) -> Option<&'a T::Port> {
    if ports.is_empty() {
        return None;
    }
    let Some(wanted) = selector.map(str::trim).filter(|s| !s.is_empty()) else {
        return ports.first();
    };
    if let Some(exact) = ports
        .iter()
        .find(|p| io.port_name(p).is_ok_and(|n| n == wanted))
    {
        return Some(exact);
    }
    let needle = wanted.to_ascii_lowercase();
    ports.iter().find(|p| {
        io.port_name(p)
            .is_ok_and(|n| n.to_ascii_lowercase().contains(&needle))
    })
}

/// Hardware MIDI output synth that dispatches timed wire MIDI events and outputs silence
/// so ModTrak's audio ring-buffer paces playback at real-time 1x speed.
pub struct HardwareMidiSynth {
    sink: Box<dyn HardwareMidiSink>,
}

impl HardwareMidiSynth {
    pub fn open(port_name: Option<&str>, sample_rate: u32) -> Result<Self, MidiSynthError> {
        validate_midi_sample_rate(sample_rate)?;
        #[cfg(feature = "midi-hardware")]
        {
            let midi_out = midir::MidiOutput::new("ModTrak")
                .map_err(|e| MidiSynthError::Synthesizer(e.to_string()))?;
            let ports = midi_out.ports();
            let port = pick_port(&midi_out, &ports, port_name)
                .ok_or(MidiSynthError::Unavailable(
                    "no matching MIDI output port found",
                ))?
                .clone();
            let conn = midi_out
                .connect(&port, "modtrak-out")
                .map_err(|e| MidiSynthError::Synthesizer(e.to_string()))?;
            Ok(Self {
                sink: Box::new(MidirOutSink(conn)),
            })
        }
        #[cfg(not(feature = "midi-hardware"))]
        {
            let _ = port_name;
            Err(MidiSynthError::Unavailable(
                "hardware MIDI feature not compiled",
            ))
        }
    }

    pub fn from_sink(
        sink: Box<dyn HardwareMidiSink>,
        sample_rate: u32,
    ) -> Result<Self, MidiSynthError> {
        validate_midi_sample_rate(sample_rate)?;
        Ok(Self { sink })
    }
}

impl MidiSynth for HardwareMidiSynth {
    fn backend_id(&self) -> MidiBackendId {
        MidiBackendId::Hardware
    }

    fn process_message(&mut self, msg: MidiMessageData) {
        let (buf, len) = msg.to_raw_bytes();
        if len > 0 {
            self.sink.send_raw(&buf[..len]);
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        left.fill(0.0);
        right.fill(0.0);
    }

    fn reset(&mut self) -> Result<(), MidiSynthError> {
        self.all_notes_off();
        Ok(())
    }

    fn all_notes_off(&mut self) {
        for ch in 0_u8..16 {
            // CC 120 (All Sound Off), CC 123 (All Notes Off), CC 64 (Damper Pedal Off)
            self.sink.send_raw(&[0xB0 | ch, 120, 0]);
            self.sink.send_raw(&[0xB0 | ch, 123, 0]);
            self.sink.send_raw(&[0xB0 | ch, 64, 0]);
        }
    }
}

impl Drop for HardwareMidiSynth {
    fn drop(&mut self) {
        self.all_notes_off();
    }
}

/// Non-blocking USB/hardware MIDI input bridge drained on the UI tick.
pub struct MidiInputBridge {
    rx: Receiver<MidiMessageData>,
    port_name: Option<String>,
    #[cfg(feature = "midi-hardware")]
    _conn: Option<midir::MidiInputConnection<()>>,
}

impl MidiInputBridge {
    pub fn disabled() -> Self {
        let (_tx, rx) = mpsc::sync_channel(1);
        Self {
            rx,
            port_name: None,
            #[cfg(feature = "midi-hardware")]
            _conn: None,
        }
    }

    pub fn open(port_name: Option<&str>) -> Result<Self, String> {
        #[cfg(feature = "midi-hardware")]
        {
            let midi_in = midir::MidiInput::new("ModTrak").map_err(|e| e.to_string())?;
            let ports = midi_in.ports();
            let port = pick_port(&midi_in, &ports, port_name)
                .ok_or_else(|| "no matching MIDI input port found".to_owned())?
                .clone();
            let resolved = midi_in
                .port_name(&port)
                .unwrap_or_else(|_| port_name.unwrap_or("Default MIDI In").to_owned());
            let (tx, rx) = mpsc::sync_channel(MIDI_IN_CHANNEL_CAP);
            let conn = midi_in
                .connect(
                    &port,
                    "modtrak-in",
                    move |_stamp, raw, _| {
                        if let Some(msg) = MidiMessageData::from_raw_bytes(raw) {
                            let _ = tx.try_send(msg);
                        }
                    },
                    (),
                )
                .map_err(|e| e.to_string())?;
            Ok(Self {
                rx,
                port_name: Some(resolved),
                _conn: Some(conn),
            })
        }
        #[cfg(not(feature = "midi-hardware"))]
        {
            let _ = port_name;
            Err("hardware MIDI feature not compiled".to_owned())
        }
    }

    pub fn connected_port(&self) -> Option<&str> {
        self.port_name.as_deref()
    }

    pub fn poll_messages(&self, out: &mut Vec<MidiMessageData>) {
        out.clear();
        for _ in 0..MIDI_IN_POLL_BURST {
            match self.rx.try_recv() {
                Ok(msg) => out.push(msg),
                Err(_) => break,
            }
        }
    }
}
