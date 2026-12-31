use crate::{
    app::{App, Overlay},
    files::Movement,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::text_edit::{edit_text_impl, edit_text_key_with_cursor};

pub(super) fn movement_from_key(key: KeyEvent, vim_mode: bool) -> Option<Movement> {
    match key.code {
        KeyCode::Up => Some(Movement::Up),
        KeyCode::Char('k') if vim_mode => Some(Movement::Up),
        KeyCode::Down => Some(Movement::Down),
        KeyCode::Char('j') if vim_mode => Some(Movement::Down),
        KeyCode::Home => Some(Movement::First),
        KeyCode::End => Some(Movement::Last),
        KeyCode::Char('G') if vim_mode => Some(Movement::Last),
        KeyCode::PageUp => Some(Movement::PageUp),
        KeyCode::PageDown => Some(Movement::PageDown),
        KeyCode::Char('u') if vim_mode && key.modifiers.contains(KeyModifiers::CONTROL) => {
            Some(Movement::PageUp)
        }
        KeyCode::Char('d') if vim_mode && key.modifiers.contains(KeyModifiers::CONTROL) => {
            Some(Movement::PageDown)
        }
        _ => None,
    }
}

pub(super) fn overlay(app: &mut App, key: KeyEvent) {
    let vim = app.vim_keys();
    if matches!(
        app.overlay,
        Overlay::Playlist { .. }
            | Overlay::RenamePlaylist { .. }
            | Overlay::DeletePlaylist { .. }
            | Overlay::Overwrite { .. }
            | Overlay::Recovery { .. }
    ) {
        super::playlist::overlay(app, key);
        return;
    }
    if matches!(app.overlay, Overlay::Bookmarks { .. }) {
        bookmarks_overlay(app, key);
        return;
    }
    if matches!(app.overlay, Overlay::SettingPicker { .. }) {
        setting_picker_overlay(app, key);
        return;
    }
    if matches!(app.overlay, Overlay::Subsongs(_)) {
        subsongs_overlay(app, key);
        return;
    }
    if matches!(app.overlay, Overlay::CommandPalette { .. }) {
        command_palette_overlay(app, key);
        return;
    }
    if matches!(app.overlay, Overlay::Abx(_)) {
        abx_overlay(app, key);
        return;
    }
    let info_max = if matches!(app.overlay, Overlay::Info { .. }) {
        crate::ui::info_line_count(app).saturating_sub(1) as u16
    } else {
        0
    };
    let help_max = if matches!(app.overlay, Overlay::Help { .. }) {
        crate::ui::help::max_scroll(app, app.hit_map.help.as_ref())
    } else {
        0
    };
    let help_next = if let Overlay::Help { scroll } = app.overlay {
        (
            crate::ui::help::next_section_scroll(app, app.hit_map.help.as_ref(), scroll, false),
            crate::ui::help::next_section_scroll(app, app.hit_map.help.as_ref(), scroll, true),
        )
    } else {
        (0, 0)
    };
    let help_section_target = match key.code {
        KeyCode::Char(c @ '1'..='7') if matches!(app.overlay, Overlay::Help { .. }) => {
            let sec =
                usize::from(c as u8 - b'1').min(crate::ui::help::section_count().saturating_sub(1));
            Some(crate::ui::help::section_scroll(
                app,
                app.hit_map.help.as_ref(),
                sec,
            ))
        }
        _ => None,
    };
    match &mut app.overlay {
        Overlay::None => (),
        Overlay::Help { scroll } => match key.code {
            KeyCode::Esc | KeyCode::Char('?') if key.kind == KeyEventKind::Press => {
                app.overlay = Overlay::None
            }
            KeyCode::Tab if key.kind == KeyEventKind::Press => *scroll = help_next.0,
            KeyCode::BackTab if key.kind == KeyEventKind::Press => *scroll = help_next.1,
            KeyCode::Char('1'..='7') if key.kind == KeyEventKind::Press => {
                if let Some(target) = help_section_target {
                    *scroll = target;
                }
            }
            KeyCode::Char('0' | 'g') | KeyCode::Home if key.kind == KeyEventKind::Press => {
                *scroll = 0
            }
            KeyCode::Char('G') | KeyCode::End if key.kind == KeyEventKind::Press => {
                *scroll = help_max
            }
            KeyCode::Down => *scroll = scroll.saturating_add(1).min(help_max),
            KeyCode::Char('j') if vim => *scroll = scroll.saturating_add(1).min(help_max),
            KeyCode::Up => *scroll = scroll.saturating_sub(1),
            KeyCode::Char('k') if vim => *scroll = scroll.saturating_sub(1),
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                *scroll = scroll.saturating_add(8).min(help_max);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                *scroll = scroll.saturating_sub(8);
            }
            KeyCode::PageDown => *scroll = scroll.saturating_add(8).min(help_max),
            KeyCode::PageUp => *scroll = scroll.saturating_sub(8),
            _ => {}
        },
        Overlay::Info {
            horizontal,
            vertical,
        } => match key.code {
            KeyCode::Esc | KeyCode::Char('i') if key.kind == KeyEventKind::Press => {
                app.overlay = Overlay::None
            }
            KeyCode::Char('b') if key.kind == KeyEventKind::Press => app.open_bank(),
            KeyCode::Right => *horizontal = horizontal.saturating_add(1),
            KeyCode::Char('l') if vim => *horizontal = horizontal.saturating_add(1),
            KeyCode::Left => *horizontal = horizontal.saturating_sub(1),
            KeyCode::Char('h') if vim => *horizontal = horizontal.saturating_sub(1),
            KeyCode::Down => *vertical = vertical.saturating_add(1).min(info_max),
            KeyCode::Char('j') if vim => *vertical = vertical.saturating_add(1).min(info_max),
            KeyCode::Up => *vertical = vertical.saturating_sub(1),
            KeyCode::Char('k') if vim => *vertical = vertical.saturating_sub(1),
            KeyCode::PageDown => *vertical = vertical.saturating_add(8).min(info_max),
            KeyCode::PageUp => *vertical = vertical.saturating_sub(8),
            KeyCode::Home => *vertical = 0,
            KeyCode::End => *vertical = info_max,
            KeyCode::Char('t') if key.kind == KeyEventKind::Press => {
                app.timeline.state.toggle_follow()
            }
            KeyCode::Char('a') if key.kind == KeyEventKind::Press => {
                app.info_sample_art = !app.info_sample_art;
            }
            KeyCode::Char(',' | '.') if key.kind == KeyEventKind::Press => {
                app.select_subsong(key.code == KeyCode::Char('.'))
            }
            _ => {}
        },
        Overlay::Clear => {
            if key.kind == KeyEventKind::Press {
                match key.code {
                    KeyCode::Char('y') | KeyCode::Enter => {
                        app.clear_queue_with_undo();
                        app.overlay = Overlay::None;
                    }
                    KeyCode::Esc | KeyCode::Char('n') => app.overlay = Overlay::None,
                    _ => {}
                }
            }
        }
        Overlay::Import(_) => {
            if key.kind != KeyEventKind::Press {
                return;
            }
            if key.code == KeyCode::Esc {
                app.cancel_import();
                return;
            }
            let Overlay::Import(dialog) = &mut app.overlay else {
                return;
            };
            match dialog.phase {
                crate::library::import::Phase::Edit => match key.code {
                    KeyCode::Enter => app.preview_import(),
                    KeyCode::F(3) => dialog.mode = dialog.mode.next(),
                    KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        if dialog.text.len() < crate::library::import::MAX_TEXT {
                            let cur = dialog.text.floor_char_boundary(app.modal_cursor);
                            dialog.text.insert(cur, '\n');
                            app.modal_cursor = cur + 1;
                        }
                    }
                    _ => {
                        edit_text_key_with_cursor(
                            &mut dialog.text,
                            &mut app.modal_cursor,
                            key,
                            crate::library::import::MAX_TEXT,
                            None,
                        );
                    }
                },
                crate::library::import::Phase::Waiting(_) => {}
                crate::library::import::Phase::Preview => match key.code {
                    KeyCode::Enter => app.confirm_import(),
                    KeyCode::Char('e') => dialog.phase = crate::library::import::Phase::Edit,
                    KeyCode::F(3) => {
                        dialog.mode = dialog.mode.next();
                        dialog.phase = crate::library::import::Phase::Edit;
                    }
                    KeyCode::Down => {
                        dialog.selected =
                            (dialog.selected + 1).min(dialog.candidates.len().saturating_sub(1))
                    }
                    KeyCode::Char('j') if vim => {
                        dialog.selected =
                            (dialog.selected + 1).min(dialog.candidates.len().saturating_sub(1))
                    }
                    KeyCode::Up => dialog.selected = dialog.selected.saturating_sub(1),
                    KeyCode::Char('k') if vim => {
                        dialog.selected = dialog.selected.saturating_sub(1)
                    }
                    KeyCode::PageDown => {
                        dialog.selected =
                            (dialog.selected + 6).min(dialog.candidates.len().saturating_sub(1))
                    }
                    KeyCode::PageUp => dialog.selected = dialog.selected.saturating_sub(6),
                    KeyCode::Home => dialog.selected = 0,
                    KeyCode::End => dialog.selected = dialog.candidates.len().saturating_sub(1),
                    KeyCode::Right => app.open_import_directory(),
                    KeyCode::Char('l') if vim => app.open_import_directory(),
                    _ => {}
                },
            }
        }
        Overlay::Export(_) => {
            if key.kind != KeyEventKind::Press {
                return;
            }
            let Overlay::Export(dialog) = &mut app.overlay else {
                return;
            };
            match dialog.phase {
                crate::app::export::Phase::Exporting { .. } => {
                    if key.code == KeyCode::Esc {
                        app.cancel_export();
                    }
                }
                crate::app::export::Phase::Done(_) => {
                    if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                        app.overlay = Overlay::None;
                    }
                }
                crate::app::export::Phase::Configure | crate::app::export::Phase::Error(_) => {
                    match key.code {
                        KeyCode::Esc => app.overlay = Overlay::None,
                        KeyCode::Enter => app.start_export(),
                        KeyCode::F(2) | KeyCode::Tab => {
                            dialog.cycle_format();
                            app.modal_cursor = dialog.output_text.len();
                            dialog.phase = crate::app::export::Phase::Configure;
                        }
                        KeyCode::F(3) => {
                            dialog.cycle_sample_rate();
                            dialog.phase = crate::app::export::Phase::Configure;
                        }
                        KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::ALT) => {
                            dialog.stems = !dialog.stems;
                            dialog.phase = crate::app::export::Phase::Configure;
                        }
                        _ => {
                            if edit_text_key_with_cursor(
                                &mut dialog.output_text,
                                &mut app.modal_cursor,
                                key,
                                4096,
                                None,
                            ) {
                                dialog.phase = crate::app::export::Phase::Configure;
                            }
                        }
                    }
                }
            }
        }
        Overlay::Seek { .. } => {
            if key.kind != KeyEventKind::Press {
                return;
            }
            if key.code == KeyCode::Esc {
                app.overlay = Overlay::None;
                return;
            }
            if key.code == KeyCode::Enter {
                if let Overlay::Seek { text } = std::mem::take(&mut app.overlay) {
                    seek(app, &text);
                }
                return;
            }
            if let Overlay::Seek { text } = &mut app.overlay {
                edit_text_key_with_cursor(text, &mut app.modal_cursor, key, 4096, None);
            }
        }
        Overlay::SettingText { .. } => {
            if key.kind != KeyEventKind::Press {
                return;
            }
            if key.code == KeyCode::Esc {
                app.overlay = Overlay::None;
                return;
            }
            if key.code == KeyCode::Enter {
                if let Overlay::SettingText { setting, text, .. } = std::mem::take(&mut app.overlay)
                {
                    let trimmed = text.trim();
                    match setting {
                        crate::ui::settings::SettingId::CustomOplBank => {
                            if trimmed.is_empty() {
                                app.custom_opl_bank = None;
                                let _ = app.reload_current_for_engine_change(false);
                                app.message =
                                    "Cleared custom OPL bank (using built-in bank)".to_owned();
                            } else {
                                let path = std::path::PathBuf::from(trimmed);
                                if path.is_file() {
                                    app.custom_opl_bank = Some(path);
                                    let _ = app.reload_current_for_engine_change(false);
                                    app.message = format!("Custom OPL bank: {trimmed}");
                                } else {
                                    app.message = format!("Custom OPL bank not found: {trimmed}");
                                }
                            }
                        }
                        crate::ui::settings::SettingId::DiscordClientId => {
                            app.discord_client_id =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            app.integrations.configure(
                                app.discord_rpc_enabled,
                                app.discord_client_id.clone(),
                                app.scrobble_enabled,
                                None,
                            );
                            app.message = if app.discord_client_id.is_some() {
                                "Updated Discord Client ID".to_owned()
                            } else {
                                "Cleared Discord Client ID".to_owned()
                            };
                        }
                        crate::ui::settings::SettingId::ListenBrainzToken => {
                            app.listenbrainz_token =
                                (!trimmed.is_empty()).then(|| trimmed.to_owned());
                            app.message = if app.listenbrainz_token.is_some() {
                                "Updated ListenBrainz token".to_owned()
                            } else {
                                "Cleared ListenBrainz token".to_owned()
                            };
                        }
                        crate::ui::settings::SettingId::HvscRoot => {
                            if trimmed.is_empty() {
                                app.hvsc_root = None;
                                crate::audio::chip::set_hvsc_root(None);
                                app.message = "Cleared HVSC root".to_owned();
                            } else {
                                let path = std::path::PathBuf::from(trimmed);
                                if path.is_dir() {
                                    crate::audio::chip::set_hvsc_root(Some(path.clone()));
                                    app.hvsc_root = Some(path);
                                    app.message = format!("HVSC root: {trimmed}");
                                } else {
                                    app.message = format!("HVSC directory not found: {trimmed}");
                                }
                            }
                        }
                        _ => {}
                    }
                }
                return;
            }
            if let Overlay::SettingText { text, .. } = &mut app.overlay {
                edit_text_key_with_cursor(text, &mut app.modal_cursor, key, 4096, None);
            }
        }
        Overlay::OutputRecovery if key.kind == KeyEventKind::Press => match key.code {
            KeyCode::Enter | KeyCode::Char('R') => app.retry_audio(),
            KeyCode::Esc | KeyCode::Char('n') => app.overlay = Overlay::None,
            _ => {}
        },
        Overlay::Error(_) if key.kind == KeyEventKind::Press => match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ') => app.overlay = Overlay::None,
            _ => {}
        },
        Overlay::LibrarySources(_) => super::library_sources::handle(app, key),
        Overlay::Logs(logs) => {
            if logs.search_active {
                match key.code {
                    KeyCode::Esc if key.kind == KeyEventKind::Press => {
                        logs.query = logs.search_snapshot.take().unwrap_or_default();
                        logs.search_active = false;
                    }
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        logs.search_snapshot = None;
                        logs.search_active = false;
                        logs.scroll = 0;
                        logs.follow = true;
                    }
                    KeyCode::Backspace => {
                        logs.query.pop();
                    }
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        logs.query.clear();
                    }
                    KeyCode::Char(c)
                        if super::is_plain_text_char(key.modifiers)
                            && !c.is_control()
                            && logs.query.len() + c.len_utf8() <= 256 =>
                    {
                        logs.query.push(c);
                    }
                    _ => {}
                }
            } else {
                match key.code {
                    KeyCode::Esc | KeyCode::F(12) | KeyCode::Char('`' | 'q')
                        if key.kind == KeyEventKind::Press =>
                    {
                        app.overlay = Overlay::None;
                    }
                    KeyCode::Char(c @ '1'..='4')
                        if key.kind == KeyEventKind::Press
                            && !key
                                .modifiers
                                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        logs.filter = crate::platform::logging::LogFilter::from_index(usize::from(
                            c as u8 - b'1',
                        ));
                        logs.follow = true;
                    }
                    KeyCode::Right | KeyCode::Tab if key.kind == KeyEventKind::Press => {
                        logs.filter = logs.filter.next();
                        logs.follow = true;
                    }
                    KeyCode::Char('l') if vim && key.kind == KeyEventKind::Press => {
                        logs.filter = logs.filter.next();
                        logs.follow = true;
                    }
                    KeyCode::Left | KeyCode::BackTab if key.kind == KeyEventKind::Press => {
                        logs.filter = logs.filter.prev();
                        logs.follow = true;
                    }
                    KeyCode::Char('h') if vim && key.kind == KeyEventKind::Press => {
                        logs.filter = logs.filter.prev();
                        logs.follow = true;
                    }
                    KeyCode::Up => {
                        logs.follow = false;
                        logs.scroll = logs.scroll.saturating_sub(1);
                    }
                    KeyCode::Char('k') if vim => {
                        logs.follow = false;
                        logs.scroll = logs.scroll.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        logs.scroll = logs.scroll.saturating_add(1);
                    }
                    KeyCode::Char('j') if vim => {
                        logs.scroll = logs.scroll.saturating_add(1);
                    }
                    KeyCode::PageUp => {
                        logs.follow = false;
                        logs.scroll = logs.scroll.saturating_sub(10);
                    }
                    KeyCode::PageDown => {
                        logs.scroll = logs.scroll.saturating_add(10);
                    }
                    KeyCode::Home => {
                        logs.follow = false;
                        logs.scroll = 0;
                    }
                    KeyCode::End => {
                        logs.follow = true;
                    }
                    KeyCode::Char('t') if key.kind == KeyEventKind::Press => {
                        logs.follow = !logs.follow;
                    }
                    KeyCode::Char('/') if key.kind == KeyEventKind::Press => {
                        logs.search_snapshot = Some(logs.query.clone());
                        logs.search_active = true;
                    }
                    KeyCode::Char('c') if key.kind == KeyEventKind::Press => {
                        crate::platform::logging::clear();
                        logs.scroll = 0;
                        logs.follow = true;
                    }
                    _ => {}
                }
            }
        }
        Overlay::Bank(_)
        | Overlay::Playlist { .. }
        | Overlay::RenamePlaylist { .. }
        | Overlay::DeletePlaylist { .. }
        | Overlay::Overwrite { .. }
        | Overlay::Recovery { .. }
        | Overlay::OutputRecovery
        | Overlay::Error(_)
        | Overlay::Bookmarks { .. }
        | Overlay::SettingPicker { .. }
        | Overlay::Subsongs(_)
        | Overlay::CommandPalette { .. }
        | Overlay::Abx(_)
        | Overlay::Stats => {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter)
                && key.kind == KeyEventKind::Press
                && matches!(app.overlay, Overlay::Stats)
            {
                app.overlay = Overlay::None;
            }
        }
    }
}

fn subsongs_overlay(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    let Some((_, entries)) = app.subsong_entries() else {
        app.overlay = Overlay::None;
        return;
    };
    let vim = app.vim_keys();
    let filtering = matches!(&app.overlay, Overlay::Subsongs(ui) if ui.filtering);
    if filtering {
        match key.code {
            KeyCode::Esc => {
                if let Overlay::Subsongs(ui) = &mut app.overlay {
                    if ui.query.is_empty() {
                        ui.filtering = false;
                    } else {
                        ui.query.clear();
                        ui.cursor = 0;
                        ui.selected = 0;
                        ui.filtering = false;
                    }
                }
                return;
            }
            KeyCode::Enter => {
                let target = if let Overlay::Subsongs(ui) = &app.overlay {
                    let matches = crate::app::filter_subsong_entries(&entries, &ui.query);
                    matches
                        .get(ui.selected.min(matches.len().saturating_sub(1)))
                        .map(|e| e.index)
                } else {
                    None
                };
                if let Overlay::Subsongs(ui) = &mut app.overlay {
                    ui.filtering = false;
                }
                if let Some(idx) = target {
                    app.jump_to_subsong(idx);
                    app.overlay = Overlay::None;
                }
                return;
            }
            KeyCode::Down => {
                if let Overlay::Subsongs(ui) = &mut app.overlay {
                    let count = crate::app::filter_subsong_entries(&entries, &ui.query).len();
                    if count > 0 {
                        ui.selected = (ui.selected + 1).min(count - 1);
                    }
                }
                return;
            }
            KeyCode::Up => {
                if let Overlay::Subsongs(ui) = &mut app.overlay {
                    ui.selected = ui.selected.saturating_sub(1);
                }
                return;
            }
            _ => {
                if let Overlay::Subsongs(ui) = &mut app.overlay
                    && edit_text_impl(&mut ui.query, &mut ui.cursor, key, 128, None, true)
                {
                    let count = crate::app::filter_subsong_entries(&entries, &ui.query).len();
                    ui.selected = ui.selected.min(count.saturating_sub(1));
                }
                return;
            }
        }
    }

    let query = match &app.overlay {
        Overlay::Subsongs(ui) => ui.query.clone(),
        _ => return,
    };
    let matches = crate::app::filter_subsong_entries(&entries, &query);
    let total = matches.len();
    let selected = match &app.overlay {
        Overlay::Subsongs(ui) => ui.selected.min(total.saturating_sub(1)),
        _ => 0,
    };
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.overlay = Overlay::None;
        }
        KeyCode::Char('/') => {
            if let Overlay::Subsongs(ui) = &mut app.overlay {
                ui.filtering = true;
                ui.cursor = ui.query.len();
            }
        }
        KeyCode::Up => {
            if let Overlay::Subsongs(ui) = &mut app.overlay {
                ui.selected = selected.saturating_sub(1);
            }
        }
        KeyCode::Char('k') if vim => {
            if let Overlay::Subsongs(ui) = &mut app.overlay {
                ui.selected = selected.saturating_sub(1);
            }
        }
        KeyCode::Down => {
            if let Overlay::Subsongs(ui) = &mut app.overlay {
                ui.selected = if total == 0 {
                    0
                } else {
                    (selected + 1).min(total - 1)
                };
            }
        }
        KeyCode::Char('j') if vim => {
            if let Overlay::Subsongs(ui) = &mut app.overlay {
                ui.selected = if total == 0 {
                    0
                } else {
                    (selected + 1).min(total - 1)
                };
            }
        }
        KeyCode::Enter => {
            if let Some(entry) = matches.get(selected) {
                let idx = entry.index;
                app.jump_to_subsong(idx);
                app.overlay = Overlay::None;
            }
        }
        _ => {}
    }
}

fn bookmarks_overlay(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    let vim = app.vim_keys();
    let total = app
        .track_bookmarks
        .len()
        .saturating_add(app.track_loop_regions.len());
    let selected = match &app.overlay {
        Overlay::Bookmarks { selected } => (*selected).min(total.saturating_sub(1)),
        _ => return,
    };
    match key.code {
        KeyCode::Esc | KeyCode::Char('q' | 'B') => {
            app.overlay = Overlay::None;
        }
        KeyCode::Up => {
            app.overlay = Overlay::Bookmarks {
                selected: selected.saturating_sub(1),
            };
        }
        KeyCode::Char('k') if vim => {
            app.overlay = Overlay::Bookmarks {
                selected: selected.saturating_sub(1),
            };
        }
        KeyCode::Down => {
            let next = if total == 0 {
                0
            } else {
                (selected + 1).min(total - 1)
            };
            app.overlay = Overlay::Bookmarks { selected: next };
        }
        KeyCode::Char('j') if vim => {
            let next = if total == 0 {
                0
            } else {
                (selected + 1).min(total - 1)
            };
            app.overlay = Overlay::Bookmarks { selected: next };
        }
        KeyCode::Enter => {
            let bm_len = app.track_bookmarks.len();
            if selected < bm_len {
                let bm = app.track_bookmarks[selected].clone();
                app.jump_to_bookmark(&bm);
                app.overlay = Overlay::None;
            } else if let Some(region) = app
                .track_loop_regions
                .get(selected.saturating_sub(bm_len))
                .cloned()
            {
                app.activate_loop_region(&region);
                app.overlay = Overlay::None;
            }
        }
        KeyCode::Char('b' | 'a') => {
            app.toggle_bookmark_at_cursor();
            let new_total = app
                .track_bookmarks
                .len()
                .saturating_add(app.track_loop_regions.len());
            app.overlay = Overlay::Bookmarks {
                selected: selected.min(new_total.saturating_sub(1)),
            };
        }
        KeyCode::Char('l') => {
            app.save_current_loop_region();
            let new_total = app
                .track_bookmarks
                .len()
                .saturating_add(app.track_loop_regions.len());
            app.overlay = Overlay::Bookmarks {
                selected: new_total.saturating_sub(1),
            };
        }
        KeyCode::Char('d') | KeyCode::Delete => {
            app.delete_bookmark_or_loop_at(selected);
            let new_total = app
                .track_bookmarks
                .len()
                .saturating_add(app.track_loop_regions.len());
            app.overlay = Overlay::Bookmarks {
                selected: selected.min(new_total.saturating_sub(1)),
            };
        }
        KeyCode::Char('c') => {
            app.clear_ab_loop();
        }
        _ => {}
    }
}

fn setting_picker_overlay(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    let vim = app.vim_keys();
    let (setting, raw_selected) = match &app.overlay {
        Overlay::SettingPicker { setting, selected } => (*setting, *selected),
        _ => return,
    };
    let Some(options) = crate::ui::settings::enum_options(app, setting) else {
        app.overlay = Overlay::None;
        return;
    };
    let total = options.len();
    let selected = raw_selected.min(total.saturating_sub(1));
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.overlay = Overlay::None;
        }
        KeyCode::Up => {
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: selected.saturating_sub(1),
            };
        }
        KeyCode::Char('k') if vim => {
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: selected.saturating_sub(1),
            };
        }
        KeyCode::Down => {
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: (selected + 1).min(total.saturating_sub(1)),
            };
        }
        KeyCode::Char('j') if vim => {
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: (selected + 1).min(total.saturating_sub(1)),
            };
        }
        KeyCode::Home => {
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: 0,
            };
        }
        KeyCode::End => {
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: total.saturating_sub(1),
            };
        }
        KeyCode::F(5) if super::settings::refresh_setting_options(app, setting) => {
            let new_total =
                crate::ui::settings::enum_options(app, setting).map_or(0, |opts| opts.len());
            app.overlay = Overlay::SettingPicker {
                setting,
                selected: selected.min(new_total.saturating_sub(1)),
            };
            app.message = format!("Refreshed {}", crate::ui::settings::setting_label(setting));
        }
        KeyCode::Backspace if setting == crate::ui::settings::SettingId::VisualTabs => {
            app.hidden_visuals.clear();
            app.message = "All visualizer tabs enabled".to_owned();
        }
        KeyCode::Enter | KeyCode::Char(' ') => {
            if setting != crate::ui::settings::SettingId::VisualTabs {
                app.overlay = Overlay::None;
            }
            super::settings::apply_setting_index(app, setting, selected);
        }
        _ => {}
    }
}

fn seek(app: &mut App, text: &str) {
    let trimmed = text.trim();
    let seconds = match trimmed.split_once(':') {
        None => trimmed.parse::<f64>().ok(),
        Some((minutes, secs)) if !secs.contains(':') => minutes
            .parse::<u64>()
            .ok()
            .zip(secs.parse::<f64>().ok())
            .filter(|(_, s)| s.is_finite() && (0.0..60.0).contains(s))
            .map(|(m, s)| m as f64 * 60.0 + s),
        Some(_) => None,
    };
    if let Some(seconds) = seconds.filter(|s| s.is_finite() && *s >= 0.0) {
        let _ = app.seek_to(seconds);
    } else {
        app.message = "! ERROR Use seconds or mm:ss".to_owned();
    }
}

fn command_palette_overlay(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    let (mut query, mut selected) = match &app.overlay {
        Overlay::CommandPalette { query, selected } => (query.clone(), *selected),
        _ => return,
    };
    let items = app.palette_items(&query);
    let total = items.len();
    selected = selected.min(total.saturating_sub(1));
    match key.code {
        KeyCode::Esc => {
            app.overlay = Overlay::None;
        }
        KeyCode::Enter => {
            let chosen = items.get(selected).map(|(_, _, action)| action.clone());
            app.overlay = Overlay::None;
            if let Some(action) = chosen {
                app.execute_palette_action(action);
            }
        }
        KeyCode::Down | KeyCode::Tab => {
            if total > 0 {
                selected = (selected + 1) % total;
            }
            app.overlay = Overlay::CommandPalette { query, selected };
        }
        KeyCode::Up | KeyCode::BackTab => {
            if total > 0 {
                selected = if selected == 0 {
                    total - 1
                } else {
                    selected - 1
                };
            }
            app.overlay = Overlay::CommandPalette { query, selected };
        }
        KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if total > 0 {
                selected = (selected + 1) % total;
            }
            app.overlay = Overlay::CommandPalette { query, selected };
        }
        KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if total > 0 {
                selected = if selected == 0 {
                    total - 1
                } else {
                    selected - 1
                };
            }
            app.overlay = Overlay::CommandPalette { query, selected };
        }
        KeyCode::Home => {
            app.overlay = Overlay::CommandPalette { query, selected: 0 };
        }
        KeyCode::End => {
            app.overlay = Overlay::CommandPalette {
                query,
                selected: total.saturating_sub(1),
            };
        }
        _ => {
            let mut cursor = app.modal_cursor.min(query.len());
            if edit_text_key_with_cursor(&mut query, &mut cursor, key, 128, Some(64)) {
                app.modal_cursor = cursor;
                app.overlay = Overlay::CommandPalette { query, selected: 0 };
            }
        }
    }
}

fn abx_overlay(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.overlay = Overlay::None;
        }
        KeyCode::Char('1') => app.abx_listen(0),
        KeyCode::Char('2') => app.abx_listen(1),
        KeyCode::Char('3') => app.abx_listen(2),
        KeyCode::Char('a' | 'A') => app.abx_guess(false),
        KeyCode::Char('b' | 'B') => app.abx_guess(true),
        KeyCode::Char('r' | 'R') => {
            if let Overlay::Abx(st) = &mut app.overlay {
                st.trials = 0;
                st.correct = 0;
                st.last_result = None;
            }
        }
        _ => {}
    }
}
