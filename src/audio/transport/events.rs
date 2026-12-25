use std::sync::atomic::Ordering;

use ringbuf::traits::Consumer;

use super::{Controller, Event, Notice, State};

impl Controller {
    fn output_fault(&self) -> Option<cpal::ErrorKind> {
        self.stream
            .as_ref()
            .and_then(|stream| stream.control.stats().fault)
    }

    fn apply_output_fault(&mut self, kind: cpal::ErrorKind, events: &mut Vec<Event>) {
        let message = format!("output device: {kind:?}");
        if self.snapshot.state != State::Error(message.clone()) {
            events.push(Event::Error {
                generation: self.snapshot.generation,
                error: super::PlaybackFailure::Output(kind),
            });
        }
        self.pause();
        self.snapshot.state = State::Error(message);
    }

    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        self.poll_into(&mut events);
        events
    }

    pub fn poll_into(&mut self, events: &mut Vec<Event>) {
        events.clear();
        self.sync_audible();
        if self
            .stream
            .as_ref()
            .is_some_and(|stream| stream.control.take_device_changed())
        {
            let was_playing = self.desired_play || matches!(self.snapshot.state, State::Playing);
            let preferred = self.preferred_frames;
            match self.retry_with_buffer(preferred) {
                Ok(()) => {
                    if was_playing {
                        self.desired_play = true;
                        self.shared.desired_run.store(true, Ordering::SeqCst);
                        self.shared.notify_command();
                    }
                }
                Err(_) => {
                    self.apply_output_fault(cpal::ErrorKind::DeviceChanged, events);
                    return;
                }
            }
        }
        let mut fault = self.output_fault();
        if let Some(kind) = fault {
            self.apply_output_fault(kind, events);
        }
        self.notices_buf.clear();
        while let Ok(notice) = self.notices.try_recv() {
            self.notices_buf.push_back(notice);
        }
        if let Ok(mut critical) = self.shared.critical.lock() {
            self.notices_buf.append(&mut critical);
        }
        while let Some(notice) = self.notices_buf.pop_front() {
            match notice {
                Notice::Ready {
                    generation,
                    track,
                    duration,
                    start_frame,
                    metadata,
                    chip_metadata,
                    active_engine,
                } if generation == self.snapshot.generation => {
                    self.snapshot.track = Some(track);
                    self.snapshot.duration = duration;
                    let rate = self
                        .stream
                        .as_ref()
                        .map_or(48_000, |s| s.format.sample_rate);
                    self.snapshot.seconds = start_frame as f64 / f64::from(rate);
                    self.snapshot.song_frame = start_frame;
                    self.start_frame = start_frame;
                    self.snapshot.metadata = metadata;
                    self.snapshot.chip_metadata = chip_metadata;
                    self.snapshot.active_engine = active_engine;
                    if fault.is_none() {
                        self.snapshot.state = if self.desired_play {
                            State::Playing
                        } else {
                            State::Paused
                        };
                        events.push(Event::Ready(self.current()));
                        if let Some(seconds) = self.recovery_seek.take() {
                            let _ = self.seek(seconds);
                        }
                    }
                }
                Notice::Position {
                    generation,
                    song_frame,
                    position,
                    triggers,
                } if generation == self.snapshot.generation => {
                    let effective_triggers = triggers.or_else(|| {
                        self.positions
                            .back()
                            .filter(|(_, prev_pos, _)| {
                                prev_pos.order == position.order && prev_pos.row == position.row
                            })
                            .and_then(|(_, _, prev_trig)| *prev_trig)
                    });
                    if self.positions.len() == 128 {
                        self.positions.pop_front();
                    }
                    self.positions
                        .push_back((song_frame, position, effective_triggers));
                    events.push(Event::Position {
                        generation,
                        song_frame,
                        position,
                        triggers: effective_triggers,
                    });
                }
                Notice::Viewport(view) if view.generation == self.snapshot.generation.0 => {
                    events.push(Event::Viewport(view))
                }
                Notice::Bank {
                    generation,
                    id,
                    path,
                    result,
                } if generation == self.snapshot.generation => {
                    events.push(Event::Bank {
                        generation,
                        id,
                        path,
                        result,
                    });
                }
                Notice::Seeking {
                    generation,
                    done,
                    total,
                } if generation == self.snapshot.generation => events.push(Event::Seeking {
                    generation,
                    done,
                    total,
                }),
                Notice::End(end) if end.generation == self.snapshot.generation => {
                    self.end = Some(end)
                }
                Notice::Stopped(generation)
                    if generation == self.snapshot.generation && fault.is_none() =>
                {
                    events.push(Event::Stopped(generation))
                }
                Notice::Error(generation, message)
                    if generation == self.snapshot.generation && fault.is_none() =>
                {
                    self.pause();
                    self.snapshot.state = State::Error(message.to_string());
                    events.push(Event::Error {
                        generation,
                        error: message,
                    });
                }
                _ => {}
            }
        }
        while let Some(ack) = self.acks.try_pop() {
            if ack.generation == self.snapshot.generation {
                self.pending_ack = Some(ack);
            }
        }
        fault = self.output_fault();
        if fault.is_none()
            && self.pending_ack.is_some_and(|ack| {
                self.end.is_some_and(|end| {
                    end.generation == ack.generation
                        && end.end_sequence == ack.end_sequence
                        && end.total_frames == ack.consumed_frames
                })
            })
            && let Some(ack) = self.pending_ack.take()
        {
            self.end = None;
            self.desired_play = false;
            self.shared.desired_run.store(false, Ordering::SeqCst);
            self.snapshot.state = State::Stopped;
            events.push(Event::Finished(ack));
        }
        if let Some(kind) = self.output_fault() {
            events.retain(|event| {
                !matches!(
                    event,
                    Event::Ready(_) | Event::Finished(_) | Event::Stopped(_)
                )
            });
            self.apply_output_fault(kind, events);
        }
    }
}
