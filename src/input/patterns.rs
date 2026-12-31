use crate::app::App;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub(super) fn handle(app: &mut App, key: KeyEvent) -> bool {
    let vim = app.vim_keys();
    let midi = app
        .timeline
        .target
        .as_ref()
        .is_some_and(|(path, _)| crate::library::import::is_midi_extension(path));
    let chip = app
        .timeline
        .target
        .as_ref()
        .is_some_and(|(path, _)| crate::library::import::is_chip_extension(path));
    let no_mods = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT) && !ctrl;
    let in_inspector = !midi
        && !chip
        && matches!(
            app.timeline.state.subview,
            crate::ui::timeline::TrackerSubView::Samples
                | crate::ui::timeline::TrackerSubView::Instruments
                | crate::ui::timeline::TrackerSubView::Message
        );

    if !midi && !chip && app.timeline.state.subview == crate::ui::timeline::TrackerSubView::Mixer {
        if key.kind != KeyEventKind::Press {
            return true;
        }
        let total = app
            .controller
            .as_ref()
            .and_then(|c| c.current().metadata)
            .map_or(64, |m| m.channels)
            .clamp(1, 64);
        let ch = app.timeline.state.selected_channel.min(total - 1);
        match key.code {
            KeyCode::Left | KeyCode::Char('h') if no_mods => {
                app.timeline.state.selected_channel = ch.saturating_sub(1);
                return true;
            }
            KeyCode::Right | KeyCode::Char('l') if no_mods => {
                app.timeline.state.selected_channel = (ch + 1).min(total - 1);
                return true;
            }
            KeyCode::Up | KeyCode::Char('k') if no_mods => {
                let v = (app.live_mix.channels[ch].volume + 0.05).clamp(0.0, 1.0);
                app.live_mix.channels[ch].volume = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Ch {:02} Volume: {:.0}%", ch + 1, v * 100.0);
                return true;
            }
            KeyCode::Down | KeyCode::Char('j') if no_mods => {
                let v = (app.live_mix.channels[ch].volume - 0.05).clamp(0.0, 1.0);
                app.live_mix.channels[ch].volume = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Ch {:02} Volume: {:.0}%", ch + 1, v * 100.0);
                return true;
            }
            KeyCode::Char('[') if no_mods => {
                let p = (app.live_mix.channels[ch].pan.unwrap_or(0.0) - 0.1).clamp(-1.0, 1.0);
                app.live_mix.channels[ch].pan = Some(p);
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Ch {:02} Pan: {:+.0}%", ch + 1, p * 100.0);
                return true;
            }
            KeyCode::Char(']') if no_mods => {
                let p = (app.live_mix.channels[ch].pan.unwrap_or(0.0) + 0.1).clamp(-1.0, 1.0);
                app.live_mix.channels[ch].pan = Some(p);
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Ch {:02} Pan: {:+.0}%", ch + 1, p * 100.0);
                return true;
            }
            KeyCode::Char('0') if no_mods => {
                app.live_mix.channels[ch].volume = 1.0;
                app.live_mix.channels[ch].pan = None;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Ch {:02} reset to default vol/pan", ch + 1);
                return true;
            }
            KeyCode::Char(c @ '1'..='4') if no_mods => {
                app.recall_mute_preset(usize::from(c as u8 - b'1'));
                return true;
            }
            KeyCode::Char('!') if no_mods => {
                app.save_mute_preset(0);
                return true;
            }
            KeyCode::Char('@') if no_mods => {
                app.save_mute_preset(1);
                return true;
            }
            KeyCode::Char('#') if no_mods => {
                app.save_mute_preset(2);
                return true;
            }
            KeyCode::Char('$') if no_mods => {
                app.save_mute_preset(3);
                return true;
            }
            _ => {}
        }
    }

    if !midi && !chip && !in_inspector && app.timeline.state.search_active {
        if key.kind != KeyEventKind::Press {
            return true;
        }
        match key.code {
            KeyCode::Esc => {
                app.timeline.state.search_active = false;
                app.timeline.state.search_query.clear();
                app.timeline.state.search_cursor = 0;
                app.timeline.state.search_matches.clear();
                app.timeline.state.search_index = 0;
            }
            KeyCode::Enter => {
                app.timeline.state.search_active = false;
                recompute_pattern_search(app);
                jump_pattern_search_match(app, 0);
            }
            _ => {
                let mut q = std::mem::take(&mut app.timeline.state.search_query);
                let mut cur = app.timeline.state.search_cursor.min(q.len());
                let changed = super::text_edit::edit_text_key_with_cursor(
                    &mut q,
                    &mut cur,
                    key,
                    64,
                    Some(32),
                );
                app.timeline.state.search_query = q;
                app.timeline.state.search_cursor = cur;
                if changed {
                    recompute_pattern_search(app);
                }
            }
        }
        return true;
    }

    if key.kind == KeyEventKind::Press {
        match key.code {
            KeyCode::Esc => {
                if app.timeline.state.raw_pattern.is_some() {
                    app.timeline.state.raw_pattern = None;
                    app.message = "Returned to Order list view".to_owned();
                    return true;
                }
                app.close_timeline();
                return true;
            }
            KeyCode::Enter if !midi && !chip && !in_inspector && ctrl => {
                let order = app.timeline.state.order;
                let row = app.timeline.state.row;
                if let Some(controller) = &mut app.controller {
                    controller.step_single_row(order, row);
                    app.timeline.state.follow = false;
                    let max_row = app
                        .timeline
                        .viewport
                        .as_ref()
                        .and_then(|v| v.row_count)
                        .unwrap_or(64)
                        .saturating_sub(1);
                    app.timeline.state.row = (row + 1).min(max_row);
                    app.message = format!("Stepped Order {order:02} Row {row:03}");
                }
                return true;
            }
            KeyCode::Char('8') if !midi && !chip && !in_inspector && no_mods => {
                let order = app.timeline.state.order;
                let row = app.timeline.state.row;
                if let Some(controller) = &mut app.controller {
                    controller.step_single_row(order, row);
                    app.timeline.state.follow = false;
                    let max_row = app
                        .timeline
                        .viewport
                        .as_ref()
                        .and_then(|v| v.row_count)
                        .unwrap_or(64)
                        .saturating_sub(1);
                    app.timeline.state.row = (row + 1).min(max_row);
                    app.message = format!("Stepped Order {order:02} Row {row:03}");
                }
                return true;
            }
            KeyCode::Char('Q') if !midi && !chip && !in_inspector && no_mods => {
                let order = app.timeline.state.order;
                let next_q = if app.timeline.state.queued_order == Some(order) {
                    None
                } else {
                    Some(order)
                };
                app.timeline.state.queued_order = next_q;
                if let Some(controller) = &app.controller {
                    controller.queue_order(next_q);
                }
                app.message = match next_q {
                    Some(o) => format!("Queued Order {o:02} after current pattern"),
                    None => "Cleared queued order".to_owned(),
                };
                return true;
            }
            KeyCode::Char('P') if !midi && !chip && !in_inspector && no_mods => {
                if app.timeline.state.raw_pattern.is_some() {
                    app.timeline.state.raw_pattern = None;
                    app.message = "Order list mode".to_owned();
                } else {
                    let cur_pat = app
                        .timeline
                        .viewport
                        .as_ref()
                        .and_then(|v| {
                            v.orders
                                .iter()
                                .find(|o| o.index == app.timeline.state.order)
                                .and_then(|o| o.pattern)
                        })
                        .unwrap_or(0);
                    app.timeline.state.follow = false;
                    app.timeline.state.raw_pattern = Some(cur_pat);
                    app.message = format!("Raw Pattern Browser (Pat {cur_pat:02}; [/] to step, P/Esc to exit)");
                }
                return true;
            }
            KeyCode::Char('[') if !midi && !chip && !in_inspector && no_mods && app.timeline.state.raw_pattern.is_some() => {
                if let Some(pat) = app.timeline.state.raw_pattern {
                    let next = pat.saturating_sub(1);
                    app.timeline.state.raw_pattern = Some(next);
                    app.timeline.state.row = 0;
                    app.message = format!("Raw Pattern {next:02}");
                }
                return true;
            }
            KeyCode::Char(']') if !midi && !chip && !in_inspector && no_mods && app.timeline.state.raw_pattern.is_some() => {
                if let Some(pat) = app.timeline.state.raw_pattern {
                    let max_pat = app
                        .controller
                        .as_ref()
                        .and_then(|c| c.current().metadata)
                        .map_or(pat + 1, |m| m.patterns)
                        .saturating_sub(1);
                    let next = (pat + 1).min(max_pat);
                    app.timeline.state.raw_pattern = Some(next);
                    app.timeline.state.row = 0;
                    app.message = format!("Raw Pattern {next:02}");
                }
                return true;
            }
            KeyCode::Char('/') if !midi && !chip && !in_inspector && no_mods => {
                app.timeline.state.search_active = true;
                app.timeline.state.search_cursor = app.timeline.state.search_query.len();
                return true;
            }
            KeyCode::Char('n')
                if !midi && !chip && !in_inspector && no_mods && !app.timeline.state.search_query.is_empty() =>
            {
                recompute_pattern_search(app);
                let total = app.timeline.state.search_matches.len();
                if total > 0 {
                    let next = (app.timeline.state.search_index + 1) % total;
                    jump_pattern_search_match(app, next);
                }
                return true;
            }
            KeyCode::Char('N')
                if !midi && !chip && !in_inspector && no_mods && !app.timeline.state.search_query.is_empty() =>
            {
                recompute_pattern_search(app);
                let total = app.timeline.state.search_matches.len();
                if total > 0 {
                    let prev = if app.timeline.state.search_index == 0 {
                        total - 1
                    } else {
                        app.timeline.state.search_index - 1
                    };
                    jump_pattern_search_match(app, prev);
                }
                return true;
            }
            KeyCode::Enter if !midi && !chip && !in_inspector && no_mods => {
                let order = app.timeline.state.order;
                let row = app.timeline.state.row;
                if let Some(controller) = &mut app.controller
                    && let Ok(generation) = controller.seek_order_row(order, row)
                {
                    app.generation = Some(generation);
                    app.timeline.state.follow = true;
                    app.message = format!("Jumped to Order {order:02} Row {row:03}");
                }
                return true;
            }
            KeyCode::Char('t') if no_mods => {
                app.timeline.state.toggle_follow();
                return true;
            }
            KeyCode::Char('b' | 'B') if alt => {
                app.toggle_bookmark_at_cursor();
                return true;
            }
            KeyCode::Char('B') if no_mods => {
                app.open_bookmarks_overlay();
                return true;
            }
            KeyCode::Char('n' | 'N') if alt => {
                app.step_bookmark(true);
                return true;
            }
            KeyCode::Char('p' | 'P') if alt => {
                app.step_bookmark(false);
                return true;
            }
            KeyCode::Char('O') if !midi && no_mods => {
                app.timeline.state.toggle_scopes();
                return true;
            }
            KeyCode::Char('F') if !midi && no_mods => {
                app.timeline.state.cycle_layout();
                app.commit_state();
                return true;
            }
            KeyCode::Char('f' | 'F') if !midi && alt => {
                app.timeline.state.toggle_channel_fold();
                return true;
            }
            KeyCode::Char('M') if !in_inspector && no_mods => {
                let ch = if midi {
                    app.timeline
                        .state
                        .channel
                        .map_or(app.timeline.state.selected_channel, usize::from)
                } else {
                    app.timeline.state.selected_channel
                };
                app.toggle_channel_mute(ch);
                return true;
            }
            KeyCode::Char('S') if no_mods => {
                let ch = if midi {
                    app.timeline
                        .state
                        .channel
                        .map_or(app.timeline.state.selected_channel, usize::from)
                } else {
                    app.timeline.state.selected_channel
                };
                app.toggle_channel_solo(ch);
                return true;
            }
            KeyCode::Char('U') if no_mods => {
                app.unmute_all_channels();
                return true;
            }
            KeyCode::Char(c @ '1'..='8') if !midi && alt => {
                let ch = usize::from(c as u8 - b'1');
                app.timeline.state.selected_channel = ch;
                app.toggle_channel_mute(ch);
                return true;
            }
            KeyCode::Char('[') if !midi && alt => {
                app.live_mix.tempo_factor = (app.live_mix.tempo_factor - 0.05).clamp(0.25, 2.0);
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Tempo: {:.0}%", app.live_mix.tempo_factor * 100.0);
                return true;
            }
            KeyCode::Char(']') if !midi && alt => {
                app.live_mix.tempo_factor = (app.live_mix.tempo_factor + 0.05).clamp(0.25, 2.0);
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Tempo: {:.0}%", app.live_mix.tempo_factor * 100.0);
                return true;
            }
            KeyCode::Char('-') if !midi && alt => {
                let st = (app.live_mix.pitch_factor.log2() * 12.0).round() - 1.0;
                let clamped = st.clamp(-12.0, 12.0);
                app.live_mix.pitch_factor = 2.0_f64.powf(clamped / 12.0);
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Pitch: {:+.0} st", clamped);
                return true;
            }
            KeyCode::Char('+' | '=') if !midi && alt => {
                let st = (app.live_mix.pitch_factor.log2() * 12.0).round() + 1.0;
                let clamped = st.clamp(-12.0, 12.0);
                app.live_mix.pitch_factor = 2.0_f64.powf(clamped / 12.0);
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = format!("Pitch: {:+.0} st", clamped);
                return true;
            }
            KeyCode::Char('0') if !midi && alt => {
                app.live_mix.tempo_factor = 1.0;
                app.live_mix.pitch_factor = 1.0;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
                app.message = "Tempo & Pitch reset (100% / 0 st)".to_owned();
                return true;
            }
            KeyCode::Home => {
                app.timeline.state.home();
                return true;
            }
            KeyCode::End => {
                if midi && app.timeline.state.midi_scrollable() {
                    if let Some(notes) = &app.timeline.notes {
                        let start = app.timeline.state.start_seconds.max(0.0);
                        let end = start + app.timeline.state.window_seconds();
                        let count = notes
                            .viewport(start, end)
                            .filter(|n| app.timeline.state.channel.is_none_or(|c| n.channel == c))
                            .count();
                        app.timeline.state.note_scroll = count.saturating_sub(1);
                    }
                } else if !midi
                    && let Some(row_count) =
                        app.timeline.viewport.as_ref().and_then(|v| v.row_count)
                {
                    app.timeline.state.jump_row_end(row_count);
                }
                return true;
            }
            KeyCode::Char('G') if vim && no_mods => {
                if midi && app.timeline.state.midi_scrollable() {
                    if let Some(notes) = &app.timeline.notes {
                        let start = app.timeline.state.start_seconds.max(0.0);
                        let end = start + app.timeline.state.window_seconds();
                        let count = notes
                            .viewport(start, end)
                            .filter(|n| app.timeline.state.channel.is_none_or(|c| n.channel == c))
                            .count();
                        app.timeline.state.note_scroll = count.saturating_sub(1);
                    }
                } else if !midi
                    && let Some(row_count) =
                        app.timeline.viewport.as_ref().and_then(|v| v.row_count)
                {
                    app.timeline.state.jump_row_end(row_count);
                }
                return true;
            }
            KeyCode::Char('Z') if midi && no_mods => {
                app.timeline.state.zoom(-1);
                return true;
            }
            KeyCode::Char('X') if midi && no_mods => {
                app.timeline.state.zoom(1);
                return true;
            }
            KeyCode::Char('H') if midi && no_mods && !app.timeline.state.midi_scrollable() => {
                app.timeline.state.toggle_compact_pitch();
                return true;
            }
            KeyCode::Char('c') if midi && no_mods => {
                app.timeline.state.cycle_channel();
                return true;
            }
            KeyCode::Char('C') if midi && no_mods => {
                app.timeline.state.cycle_channel_prev();
                return true;
            }
            KeyCode::Char('0') if midi && no_mods => {
                app.timeline.state.clear_channel();
                return true;
            }
            KeyCode::Char('[') if midi && no_mods => {
                let ch = app
                    .timeline
                    .state
                    .channel
                    .unwrap_or(app.timeline.state.selected_channel.min(15) as u8);
                app.revoice_midi_channel(ch, -1);
                return true;
            }
            KeyCode::Char(']') if midi && no_mods => {
                let ch = app
                    .timeline
                    .state
                    .channel
                    .unwrap_or(app.timeline.state.selected_channel.min(15) as u8);
                app.revoice_midi_channel(ch, 1);
                return true;
            }
            KeyCode::F(6) if midi => {
                app.timeline.state.toggle_notes_table();
                return true;
            }
            KeyCode::F(6) if !midi => {
                let next = app.timeline.state.subview.next();
                app.timeline.state.subview = next;
                if matches!(
                    next,
                    crate::ui::timeline::TrackerSubView::Samples
                        | crate::ui::timeline::TrackerSubView::Instruments
                        | crate::ui::timeline::TrackerSubView::Message
                ) {
                    app.ensure_module_assets();
                }
                return true;
            }
            _ => {}
        }
    }

    if chip
        && key.kind == KeyEventKind::Press
        && let Some(action) = app.keymap.resolve(crate::keymap::KeyContext::Patterns, key)
        && action == crate::keymap::Action::DumpFmPatch
    {
        app.dump_selected_fm_patch();
        return true;
    }

    if !midi
        && !chip
        && matches!(
            app.timeline.state.subview,
            crate::ui::timeline::TrackerSubView::Samples
                | crate::ui::timeline::TrackerSubView::Instruments
                | crate::ui::timeline::TrackerSubView::Message
        )
    {
        use crate::ui::timeline::TrackerSubView;
        let subview = app.timeline.state.subview;
        let piano_note = if matches!(
            subview,
            TrackerSubView::Samples | TrackerSubView::Instruments
        ) && no_mods
        {
            match key.code {
                // Lower octave (C4..B4)
                KeyCode::Char('z') => Some(60),
                KeyCode::Char('s') => Some(61),
                KeyCode::Char('x') => Some(62),
                KeyCode::Char('d') => Some(63),
                KeyCode::Char('c') => Some(64),
                KeyCode::Char('v') if subview == TrackerSubView::Samples => Some(65),
                KeyCode::Char('g') => Some(66),
                KeyCode::Char('b') => Some(67),
                KeyCode::Char('h') => Some(68),
                KeyCode::Char('n') => Some(69),
                KeyCode::Char('j') if !vim => Some(70),
                KeyCode::Char('m') => Some(71),
                // Upper octave (C5..B5)
                KeyCode::Char('q') => Some(72),
                KeyCode::Char('2') => Some(73),
                KeyCode::Char('w') => Some(74),
                KeyCode::Char('3') => Some(75),
                KeyCode::Char('e') => Some(76),
                KeyCode::Char('r') => Some(77),
                KeyCode::Char('5') => Some(78),
                KeyCode::Char('t') => Some(79),
                KeyCode::Char('6') => Some(80),
                KeyCode::Char('y') => Some(81),
                KeyCode::Char('7') => Some(82),
                KeyCode::Char('u') => Some(83),
                _ => None,
            }
        } else {
            None
        };
        if let Some(note) = piano_note {
            app.audition_current_sample(note);
            return true;
        }
        match key.code {
            KeyCode::Up => {
                match subview {
                    TrackerSubView::Samples => {
                        app.timeline.state.selected_sample =
                            app.timeline.state.selected_sample.saturating_sub(1)
                    }
                    TrackerSubView::Instruments => {
                        app.timeline.state.selected_instrument =
                            app.timeline.state.selected_instrument.saturating_sub(1)
                    }
                    TrackerSubView::Message => {
                        app.timeline.state.message_scroll =
                            app.timeline.state.message_scroll.saturating_sub(1)
                    }
                    TrackerSubView::Pattern
                    | TrackerSubView::Mixer
                    | TrackerSubView::Channels
                    | TrackerSubView::Pitch => {}
                }
                return true;
            }
            KeyCode::Down => {
                match subview {
                    TrackerSubView::Samples => {
                        app.timeline.state.selected_sample =
                            app.timeline.state.selected_sample.saturating_add(1)
                    }
                    TrackerSubView::Instruments => {
                        app.timeline.state.selected_instrument =
                            app.timeline.state.selected_instrument.saturating_add(1)
                    }
                    TrackerSubView::Message => {
                        app.timeline.state.message_scroll =
                            app.timeline.state.message_scroll.saturating_add(1)
                    }
                    TrackerSubView::Pattern
                    | TrackerSubView::Mixer
                    | TrackerSubView::Channels
                    | TrackerSubView::Pitch => {}
                }
                return true;
            }
            KeyCode::Char('k') if vim && no_mods => {
                match subview {
                    TrackerSubView::Samples => {
                        app.timeline.state.selected_sample =
                            app.timeline.state.selected_sample.saturating_sub(1)
                    }
                    TrackerSubView::Instruments => {
                        app.timeline.state.selected_instrument =
                            app.timeline.state.selected_instrument.saturating_sub(1)
                    }
                    TrackerSubView::Message => {
                        app.timeline.state.message_scroll =
                            app.timeline.state.message_scroll.saturating_sub(1)
                    }
                    TrackerSubView::Pattern
                    | TrackerSubView::Mixer
                    | TrackerSubView::Channels
                    | TrackerSubView::Pitch => {}
                }
                return true;
            }
            KeyCode::Char('j') if vim && no_mods => {
                match subview {
                    TrackerSubView::Samples => {
                        app.timeline.state.selected_sample =
                            app.timeline.state.selected_sample.saturating_add(1)
                    }
                    TrackerSubView::Instruments => {
                        app.timeline.state.selected_instrument =
                            app.timeline.state.selected_instrument.saturating_add(1)
                    }
                    TrackerSubView::Message => {
                        app.timeline.state.message_scroll =
                            app.timeline.state.message_scroll.saturating_add(1)
                    }
                    TrackerSubView::Pattern
                    | TrackerSubView::Mixer
                    | TrackerSubView::Channels
                    | TrackerSubView::Pitch => {}
                }
                return true;
            }
            KeyCode::PageUp => {
                match subview {
                    TrackerSubView::Samples => {
                        app.timeline.state.selected_sample =
                            app.timeline.state.selected_sample.saturating_sub(10)
                    }
                    TrackerSubView::Instruments => {
                        app.timeline.state.selected_instrument =
                            app.timeline.state.selected_instrument.saturating_sub(10)
                    }
                    TrackerSubView::Message => {
                        app.timeline.state.message_scroll =
                            app.timeline.state.message_scroll.saturating_sub(10)
                    }
                    TrackerSubView::Pattern
                    | TrackerSubView::Mixer
                    | TrackerSubView::Channels
                    | TrackerSubView::Pitch => {}
                }
                return true;
            }
            KeyCode::PageDown => {
                match subview {
                    TrackerSubView::Samples => {
                        app.timeline.state.selected_sample =
                            app.timeline.state.selected_sample.saturating_add(10)
                    }
                    TrackerSubView::Instruments => {
                        app.timeline.state.selected_instrument =
                            app.timeline.state.selected_instrument.saturating_add(10)
                    }
                    TrackerSubView::Message => {
                        app.timeline.state.message_scroll =
                            app.timeline.state.message_scroll.saturating_add(10)
                    }
                    TrackerSubView::Pattern
                    | TrackerSubView::Mixer
                    | TrackerSubView::Channels
                    | TrackerSubView::Pitch => {}
                }
                return true;
            }
            KeyCode::Enter
                if matches!(
                    subview,
                    TrackerSubView::Samples | TrackerSubView::Instruments
                ) =>
            {
                app.audition_current_sample(60);
                return true;
            }
            KeyCode::Char('e')
                if no_mods
                    && matches!(
                        subview,
                        TrackerSubView::Samples | TrackerSubView::Instruments
                    ) =>
            {
                app.rip_selected_sample();
                return true;
            }
            KeyCode::Char('v') if no_mods && subview == TrackerSubView::Instruments => {
                app.timeline.state.env_tab = 0;
                return true;
            }
            KeyCode::Char('p') if no_mods && subview == TrackerSubView::Instruments => {
                app.timeline.state.env_tab = 1;
                return true;
            }
            KeyCode::Char('f') if no_mods && subview == TrackerSubView::Instruments => {
                app.timeline.state.env_tab = 2;
                return true;
            }
            KeyCode::Char('M')
                if matches!(
                    subview,
                    TrackerSubView::Samples | TrackerSubView::Instruments
                ) =>
            {
                let idx = if subview == TrackerSubView::Samples {
                    app.timeline.state.selected_sample
                } else {
                    app.timeline.state.selected_instrument
                };
                app.toggle_instrument_mute(idx);
                return true;
            }
            _ => {}
        }
    }

    let note_page = app.timeline.state.note_page_size.get().max(1);
    match key.code {
        KeyCode::Left if midi => app.timeline.state.pan(-1),
        KeyCode::Right if midi => app.timeline.state.pan(1),
        KeyCode::Char('h') if vim && midi && no_mods => app.timeline.state.pan(-1),
        KeyCode::Char('l') if vim && midi && no_mods => app.timeline.state.pan(1),
        KeyCode::Up if midi && app.timeline.state.midi_scrollable() => {
            app.timeline.state.note_scroll = app.timeline.state.note_scroll.saturating_sub(1);
        }
        KeyCode::Down if midi && app.timeline.state.midi_scrollable() => {
            app.timeline.state.note_scroll = app.timeline.state.note_scroll.saturating_add(1);
        }
        KeyCode::Char('k') if vim && midi && app.timeline.state.midi_scrollable() && no_mods => {
            app.timeline.state.note_scroll = app.timeline.state.note_scroll.saturating_sub(1);
        }
        KeyCode::Char('j') if vim && midi && app.timeline.state.midi_scrollable() && no_mods => {
            app.timeline.state.note_scroll = app.timeline.state.note_scroll.saturating_add(1);
        }
        KeyCode::PageUp if midi && app.timeline.state.midi_scrollable() => {
            app.timeline.state.note_scroll =
                app.timeline.state.note_scroll.saturating_sub(note_page);
        }
        KeyCode::PageDown if midi && app.timeline.state.midi_scrollable() => {
            app.timeline.state.note_scroll =
                app.timeline.state.note_scroll.saturating_add(note_page);
        }
        KeyCode::Char('u') if vim && midi && app.timeline.state.midi_scrollable() && ctrl => {
            app.timeline.state.note_scroll =
                app.timeline.state.note_scroll.saturating_sub(note_page);
        }
        KeyCode::Char('d') if vim && midi && app.timeline.state.midi_scrollable() && ctrl => {
            app.timeline.state.note_scroll =
                app.timeline.state.note_scroll.saturating_add(note_page);
        }
        KeyCode::Up if midi => app.timeline.state.scroll_pitch(1),
        KeyCode::Down if midi => app.timeline.state.scroll_pitch(-1),
        KeyCode::Char('k') if vim && midi && no_mods => app.timeline.state.scroll_pitch(1),
        KeyCode::Char('j') if vim && midi && no_mods => app.timeline.state.scroll_pitch(-1),
        KeyCode::PageUp if midi => app.timeline.state.scroll_pitch(12),
        KeyCode::PageDown if midi => app.timeline.state.scroll_pitch(-12),
        KeyCode::Up if chip => app.timeline.state.browse_channels(-1),
        KeyCode::Down if chip => app.timeline.state.browse_channels(1),
        KeyCode::Char('k') if vim && chip && no_mods => app.timeline.state.browse_channels(-1),
        KeyCode::Char('j') if vim && chip && no_mods => app.timeline.state.browse_channels(1),
        KeyCode::Up => app.timeline.state.browse_rows(-1),
        KeyCode::Down => app.timeline.state.browse_rows(1),
        KeyCode::Char('k') if vim && no_mods => app.timeline.state.browse_rows(-1),
        KeyCode::Char('j') if vim && no_mods => app.timeline.state.browse_rows(1),
        KeyCode::Char('u') if vim && ctrl => app.timeline.state.browse_rows(-16),
        KeyCode::Char('d') if vim && ctrl => app.timeline.state.browse_rows(16),
        KeyCode::Left => app.timeline.state.browse_channels(-1),
        KeyCode::Right => app.timeline.state.browse_channels(1),
        KeyCode::Char('h') if vim && no_mods => app.timeline.state.browse_channels(-1),
        KeyCode::Char('l') if vim && no_mods => app.timeline.state.browse_channels(1),
        KeyCode::PageUp => app.timeline.state.browse_orders(-1),
        KeyCode::PageDown => app.timeline.state.browse_orders(1),
        _ => return false,
    }
    true
}

fn recompute_pattern_search(app: &mut App) {
    app.timeline.state.search_matches.clear();
    app.timeline.state.search_index = 0;
    let needle = app.timeline.state.search_query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    let mut scan_viewport = |vp: &crate::audio::tracker::TrackerViewport,
                             out: &mut Vec<(usize, usize, usize)>| {
        for r in &vp.rows {
            for (ci, cell) in r.cells.iter().enumerate() {
                let ch = vp.request.first_channel.saturating_add(ci);
                if cell.to_ascii_lowercase().contains(&needle) && seen.insert((r.order, r.row, ch))
                {
                    out.push((r.order, r.row, ch));
                }
            }
        }
    };
    let mut matches = Vec::new();
    if let Some(vp) = &app.timeline.viewport {
        scan_viewport(vp, &mut matches);
    }
    for vp in &app.timeline.viewport_cache {
        scan_viewport(vp, &mut matches);
    }
    matches.sort_unstable();
    app.timeline.state.search_matches = matches;
}

fn jump_pattern_search_match(app: &mut App, idx: usize) {
    if let Some(&(order, row, ch)) = app.timeline.state.search_matches.get(idx) {
        app.timeline.state.search_index = idx;
        app.timeline.state.follow = false;
        app.timeline.state.order = order;
        app.timeline.state.row = row;
        app.timeline.state.selected_channel = ch;
        let total = app.timeline.state.search_matches.len();
        app.message = format!(
            "Match {}/{total}: Order {order:02} Row {row:03} Ch {}",
            idx + 1,
            ch + 1
        );
    } else if !app.timeline.state.search_query.trim().is_empty() {
        app.message = format!(
            "No pattern matches for \"{}\"",
            app.timeline.state.search_query.trim()
        );
    }
}
