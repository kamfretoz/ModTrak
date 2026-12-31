use crate::{
    app::{ActiveTab, App, Focus, Overlay},
    keymap::{Action, KeyContext},
};
use crossterm::event::{KeyEvent, KeyEventKind, KeyModifiers};

mod library_sources;
mod modals;
mod mouse;
mod navigation;
mod patterns;
mod playlist;
mod settings;
mod soundfont;
mod text_edit;
pub use mouse::handle_mouse;

/// Returns true when modifiers represent plain character input (including Windows AltGr = Ctrl+Alt).
pub(super) fn is_plain_text_char(modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    if cfg!(windows) && ctrl && alt {
        return true;
    }
    !ctrl && !alt
}

fn push_paste_bounded(dst: &mut String, text: &str, max_bytes: usize) {
    for c in text.chars() {
        if dst.len() + c.len_utf8() > max_bytes {
            break;
        }
        dst.push(c);
    }
}

pub fn handle_paste(app: &mut App, text: String) -> bool {
    if matches!(app.overlay, Overlay::None) && app.is_filter_editing() {
        let cleaned: String = text
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if app.active_tab == ActiveTab::Settings {
            let mut next = app.settings_ui.query.clone();
            push_paste_bounded(&mut next, &cleaned, 256);
            app.settings_ui.set_query(next);
        } else if app.is_playlists_focused() {
            let mut next = app.playlists.query.clone();
            push_paste_bounded(&mut next, &cleaned, 256);
            app.playlists.set_query(next);
        } else if app.focus == Focus::Queue {
            let mut next = app.queue_ui.query.clone();
            push_paste_bounded(&mut next, &cleaned, 256);
            app.update_queue_search(next);
        } else if app.library_mode && app.is_files_focused() {
            let mut next = app.library.query.clone();
            push_paste_bounded(&mut next, &cleaned, 256);
            app.library.set_query(next);
        } else if let Some(browser) = &mut app.browser {
            let mut next = browser.query.clone();
            push_paste_bounded(&mut next, &cleaned, 256);
            browser.search(next);
        }
        return true;
    }
    if let Overlay::LibrarySources(dialog) = &mut app.overlay {
        let Some(add) = &mut dialog.adding else {
            return false;
        };
        if add.focus == crate::app::library::AddFolderFocus::Path {
            let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
            push_paste_bounded(&mut add.path_text, &cleaned, 4096);
            add.path_dirty = true;
            dialog.error = None;
            app.modal_cursor = add.path_text.len();
            return true;
        }
        let filter_active = app
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .is_some_and(|p| p.filter_active);
        if filter_active {
            if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                let cleaned: String = text
                    .chars()
                    .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                    .filter(|c| !c.is_control())
                    .collect();
                let mut next = picker.query.clone();
                push_paste_bounded(&mut next, &cleaned, 256);
                picker.search(next);
            }
            return true;
        }
        let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
        if let Overlay::LibrarySources(dialog) = &mut app.overlay
            && let Some(add) = &mut dialog.adding
        {
            add.focus = crate::app::library::AddFolderFocus::Path;
            add.path_text.clear();
            push_paste_bounded(&mut add.path_text, &cleaned, 4096);
            add.path_dirty = true;
            dialog.error = None;
            app.modal_cursor = add.path_text.len();
        }
        return true;
    }
    match &mut app.overlay {
        Overlay::Seek { text: query } | Overlay::SettingText { text: query, .. } => {
            push_paste_bounded(query, &text, 4096);
            true
        }
        Overlay::Playlist { text: query, .. } | Overlay::RenamePlaylist { text: query, .. } => {
            let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
            for c in cleaned.chars() {
                if query.chars().count() >= 100 {
                    break;
                }
                query.push(c);
            }
            true
        }
        Overlay::Bank(dialog) => {
            if dialog.focus == crate::app::soundfont::Focus::Path {
                push_paste_bounded(&mut dialog.text, &text, 4096);
                dialog.phase = crate::app::soundfont::Phase::Idle;
                app.bank_validation = None;
            } else if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut())
                && picker.filter_active
            {
                let cleaned: String = text
                    .chars()
                    .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                    .filter(|c| !c.is_control())
                    .collect();
                let mut next = picker.query.clone();
                push_paste_bounded(&mut next, &cleaned, 256);
                picker.search(next);
            }
            true
        }
        Overlay::Import(dialog) => {
            if matches!(dialog.phase, crate::library::import::Phase::Edit) {
                if dialog.text.len() + text.len() <= crate::library::import::MAX_TEXT {
                    dialog.text.push_str(&text);
                } else {
                    dialog.error = Some("paste exceeds 1 MiB".to_owned());
                }
                true
            } else {
                false
            }
        }
        Overlay::Export(dialog) => {
            if matches!(
                dialog.phase,
                crate::app::export::Phase::Configure | crate::app::export::Phase::Error(_)
            ) {
                let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
                push_paste_bounded(&mut dialog.output_text, &cleaned, 4096);
                dialog.phase = crate::app::export::Phase::Configure;
                true
            } else {
                false
            }
        }
        Overlay::LibrarySources(_) => false,
        Overlay::Logs(logs) => {
            if logs.search_active {
                let cleaned: String = text
                    .chars()
                    .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                    .filter(|c| !c.is_control())
                    .collect();
                push_paste_bounded(&mut logs.query, &cleaned, 256);
                true
            } else {
                false
            }
        }
        Overlay::Subsongs(ui) => {
            if ui.filtering {
                let cleaned: String = text
                    .chars()
                    .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                    .filter(|c| !c.is_control())
                    .collect();
                push_paste_bounded(&mut ui.query, &cleaned, 128);
                ui.cursor = ui.query.len();
                ui.selected = 0;
                true
            } else {
                false
            }
        }
        Overlay::CommandPalette { query, selected } => {
            let cleaned = text.replace(['\r', '\n'], "");
            if !cleaned.is_empty() {
                push_paste_bounded(query, &cleaned, 128);
                app.modal_cursor = query.len();
                *selected = 0;
                true
            } else {
                false
            }
        }
        Overlay::None
        | Overlay::Help { .. }
        | Overlay::Info { .. }
        | Overlay::Clear
        | Overlay::DeletePlaylist { .. }
        | Overlay::Overwrite { .. }
        | Overlay::Recovery { .. }
        | Overlay::OutputRecovery
        | Overlay::Error(_)
        | Overlay::Bookmarks { .. }
        | Overlay::SettingPicker { .. }
        | Overlay::Abx(_)
        | Overlay::Stats => {
            app.paste_paths(text);
            true
        }
    }
}

pub fn handle_key(app: &mut App, key: KeyEvent) {
    if key.kind == KeyEventKind::Release {
        return;
    }
    app.queue_ui.dragging = None;
    if matches!(
        app.keymap.resolve_in(KeyContext::Global, key),
        Some(Action::QuitImmediately)
    ) {
        app.quitting = true;
        return;
    }
    if !matches!(app.overlay, Overlay::None) {
        if matches!(app.overlay, Overlay::Bank(_)) {
            soundfont::handle(app, key);
        } else {
            modals::overlay(app, key);
        }
        return;
    }
    app.modal_cursor = usize::MAX;
    if app.is_filter_editing() {
        text_edit::inline_filter(app, key);
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::CONTROL
        && matches!(key.code, crossterm::event::KeyCode::Char('p' | 'P'))
    {
        app.open_command_palette();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::CONTROL
        && matches!(key.code, crossterm::event::KeyCode::Char('m' | 'M'))
    {
        app.mini_mode = !app.mini_mode;
        return;
    }
    if key.kind == KeyEventKind::Press
        && !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        && matches!(key.code, crossterm::event::KeyCode::Char(':'))
    {
        app.open_command_palette();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, crossterm::event::KeyCode::Char('p' | 'P'))
    {
        app.export_vfd_snapshot();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, crossterm::event::KeyCode::Char('r' | 'R'))
    {
        app.toggle_live_recording();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, crossterm::event::KeyCode::Char('l' | 'L'))
    {
        app.play_feeling_lucky();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, crossterm::event::KeyCode::Char('d' | 'D'))
    {
        app.toggle_discovery_radio();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, crossterm::event::KeyCode::Char('k' | 'K'))
    {
        app.keep_discovery_track();
        return;
    }
    if key.kind == KeyEventKind::Press
        && key.modifiers == KeyModifiers::ALT
        && matches!(key.code, crossterm::event::KeyCode::Char('x' | 'X'))
    {
        app.open_abx_overlay();
        return;
    }
    if key.kind == KeyEventKind::Press
        && let Some(action) = app.keymap.resolve_in(KeyContext::Global, key)
        && is_pre_tab_global(action)
    {
        dispatch_action(app, action);
        return;
    }
    if app.active_tab == ActiveTab::Timeline && patterns::handle(app, key) {
        return;
    }
    if app.active_tab == ActiveTab::Settings && settings::handle(app, key) {
        return;
    }
    if key.kind == KeyEventKind::Press
        && app.active_tab == ActiveTab::Visualizer
        && let Some(action) = app.keymap.resolve_in(KeyContext::Visualizer, key)
    {
        dispatch_action(app, action);
        return;
    }
    if key.kind == KeyEventKind::Press
        && let Some(action) = app.keymap.resolve_in(KeyContext::Global, key)
        && is_post_tab_global_handled(app, action)
    {
        dispatch_action(app, action);
        return;
    }
    if app.active_tab.is_library() {
        let handled = if app.is_playlists_focused() {
            navigation::playlists(app, key)
        } else {
            match app.focus {
                Focus::Browser => navigation::browser(app, key),
                Focus::Queue => navigation::queue(app, key),
            }
        };
        if handled {
            return;
        }
    }
    if key.kind == KeyEventKind::Press
        && let Some(action) = app.keymap.resolve_in(KeyContext::Playback, key)
    {
        dispatch_action(app, action);
    }
}

const fn is_pre_tab_global(action: Action) -> bool {
    matches!(
        action,
        Action::TogglePatterns
            | Action::TabLibrary
            | Action::TabVisualizer
            | Action::TabPatterns
            | Action::TabSettings
            | Action::ToggleSplit
            | Action::ToggleEngineAb
            | Action::CycleEngineAbSlotB
            | Action::PinPreferredEngine
            | Action::SaveTrackOverride
            | Action::ClearTrackOverride
            | Action::ToggleGd3Language
            | Action::ToggleOrderLoop
            | Action::CycleTrackerEngine
    )
}

fn is_post_tab_global_handled(app: &App, action: Action) -> bool {
    match action {
        Action::StartFilter | Action::ToggleLibraryMode => app.active_tab.is_library(),
        _ => true,
    }
}

fn dispatch_action(app: &mut App, action: Action) {
    match action {
        Action::QuitImmediately | Action::Quit => app.quitting = true,
        Action::ToggleHelp => app.overlay = Overlay::Help { scroll: 0 },
        Action::OpenLogs => app.overlay = Overlay::Logs(crate::app::LogsUi::default()),
        Action::TabLibrary => app.set_tab(ActiveTab::Library),
        Action::TabVisualizer => app.set_tab(ActiveTab::Visualizer),
        Action::TabPatterns => app.set_tab(ActiveTab::Timeline),
        Action::TabSettings => app.set_tab(ActiveTab::Settings),
        Action::TogglePatterns => {
            if app.active_tab == ActiveTab::Timeline {
                app.close_timeline();
            } else {
                app.open_timeline();
            }
        }
        Action::ToggleVisualizer => {
            if app.active_tab == ActiveTab::Visualizer {
                app.set_tab(app.last_library_tab);
            } else {
                app.set_tab(ActiveTab::Visualizer);
            }
        }
        Action::ToggleSplit => app.toggle_split(),
        Action::CycleFocusNext => app.cycle_focus(false),
        Action::CycleFocusPrev => app.cycle_focus(true),
        Action::SavePlaylist => {
            if app.storage.blocked_settings {
                app.overlay = Overlay::Recovery { settings: true };
            } else if app.storage.blocked_session {
                app.overlay = Overlay::Recovery { settings: false };
            } else {
                app.overlay = Overlay::Playlist {
                    text: String::new(),
                    save: true,
                };
            }
        }
        Action::LoadPlaylist => {
            app.overlay = Overlay::Playlist {
                text: String::new(),
                save: false,
            };
        }
        Action::StartFilter => {
            if app.is_playlists_focused() {
                app.playlists.start_filter();
            } else if app.focus == Focus::Browser {
                if app.library_mode && app.is_files_focused() {
                    app.library.start_filter();
                } else if let Some(browser) = &mut app.browser {
                    browser.start_filter();
                }
            } else {
                app.start_queue_search();
            }
        }
        Action::ToggleLibraryMode => app.toggle_library_mode(),
        Action::ImportPaths => {
            app.overlay = Overlay::Import(crate::library::import::Dialog::new(String::new()));
        }
        Action::OpenInfo => {
            app.overlay = Overlay::Info {
                horizontal: 0,
                vertical: 0,
            };
            app.prepare_info();
        }
        Action::ToggleInfoPanel => {
            app.info_panel = !app.info_panel;
            app.commit_state();
        }
        Action::VisualNext => {
            app.step_visual(true);
            app.set_tab(ActiveTab::Visualizer);
        }
        Action::VisualPrev => {
            app.step_visual(false);
            app.set_tab(ActiveTab::Visualizer);
        }
        Action::CycleDeckPanel => {
            if app.deck_panel_policy != crate::persistence::DeckPanelPolicy::KeyHints {
                app.deck_center_mode = app.deck_center_mode.next();
            }
        }
        Action::ToggleFreeze => app.set_frozen(!app.frozen),
        Action::ToggleZenMode => app.zen_mode = !app.zen_mode,
        Action::ToggleReducedMotion => {
            app.visual_state.reduced_motion = !app.visual_state.reduced_motion;
            if app.visual_state.reduced_motion {
                app.add_highlight = None;
            }
        }
        Action::CycleTimerPreset => app.step_timer_preset(true),
        Action::CycleTheme => app.step_theme(true),
        Action::OpenSoundFont => app.open_bank(),
        Action::OpenBookmarks => app.open_bookmarks_overlay(),
        Action::OpenExport => app.open_export(),
        Action::GoToTime => {
            app.overlay = Overlay::Seek {
                text: String::new(),
            };
        }
        Action::RetryOutput => app.retry_audio(),
        Action::ToggleEngineAb => app.toggle_engine_ab(),
        Action::CycleEngineAbSlotB => app.cycle_engine_ab_slot_b(),
        Action::PinPreferredEngine => app.toggle_pin_preferred_engine(),
        Action::SaveTrackOverride => app.save_current_track_override(),
        Action::ClearTrackOverride => app.clear_current_track_override(),
        Action::ToggleGd3Language => {
            app.timeline.state.gd3_prefer_jp = !app.timeline.state.gd3_prefer_jp;
            app.message = if app.timeline.state.gd3_prefer_jp {
                "GD3 metadata: Japanese (JP)".to_owned()
            } else {
                "GD3 metadata: English (EN)".to_owned()
            };
        }
        Action::ToggleOrderLoop => app.toggle_order_loop(),
        Action::CycleTrackerEngine => app.cycle_tracker_engine_hot(),
        Action::Cancel => {
            if app.is_playlists_focused() && !app.playlists.query.is_empty() {
                app.playlists.clear_filter();
            } else if app.is_queue_focused() && !app.queue_ui.query.is_empty() {
                app.clear_queue_search();
            } else if app.active_tab.is_library()
                && app.focus == Focus::Browser
                && app.library_mode
                && app.is_files_focused()
            {
                if app.library.scan.active {
                    app.cancel_library_scan();
                } else if !app.library.query.is_empty() {
                    app.library.clear_filter();
                }
            } else if app.active_tab.is_library()
                && app.focus == Focus::Browser
                && app.browser.as_ref().is_some_and(|b| b.has_active_filter())
            {
                if let Some(browser) = &mut app.browser {
                    browser.clear_filter();
                }
            } else if app.active_tab == ActiveTab::Settings && !app.settings_ui.query.is_empty() {
                app.settings_ui.clear_filter();
                crate::ui::settings::ensure_valid_selection(app);
            } else if app.active_tab == ActiveTab::Settings
                && (app.settings_ui.focus == crate::app::SettingsFocus::Items
                    || app
                        .hit_map
                        .settings_nav
                        .as_ref()
                        .is_some_and(|h| h.narrow_drill))
            {
                app.settings_ui.drill_in = false;
                app.settings_ui.focus = crate::app::SettingsFocus::Categories;
            } else if matches!(app.active_tab, ActiveTab::Visualizer | ActiveTab::Settings) {
                app.set_tab(app.last_library_tab);
            }
        }
        // Playback
        Action::PlayPause => app.play_pause(),
        Action::NextTrack => app.next_track(),
        Action::PrevTrack => app.previous_track(),
        Action::Stop => app.stop(),
        Action::SeekBack => app.seek_by(-5.0),
        Action::SeekForward => app.seek_by(5.0),
        Action::SetLoopA => app.set_loop_a(),
        Action::SetLoopB => app.set_loop_b(),
        Action::ClearAbLoop => app.clear_ab_loop(),
        Action::PrevSubsong => app.select_subsong(false),
        Action::NextSubsong => app.select_subsong(true),
        Action::OpenSubsongs => app.open_subsongs_overlay(),
        Action::VolumeDown => app.adjust_volume(-0.05),
        Action::VolumeUp => app.adjust_volume(0.05),
        Action::ToggleMute => app.toggle_mute(),
        Action::CycleRepeat => app.queue.cycle_repeat(),
        Action::ToggleShuffle => app.queue.toggle_shuffle(),
        Action::MidiPanic => app.midi_panic(),
        // Visualizer
        Action::VisualizerPrev => app.step_visual(false),
        Action::VisualizerNext => app.step_visual(true),
        Action::ToggleDeck => app.visual_deck = !app.visual_deck,
        Action::VisualChannelNext => app.cycle_visual_channel(true),
        Action::VisualChannelPrev => app.cycle_visual_channel(false),
        Action::VisualChannelAll => app.visual_channel = None,
        Action::ToggleScopeTrigger => {
            app.visual_trigger = !app.visual_trigger;
        }
        Action::CycleScopeScale => {
            app.visual_scale = match app.visual_scale {
                1 => 2,
                2 => 4,
                _ => 1,
            };
        }
        Action::SpectrumRangeUp => {
            app.visual_range = app.visual_range.next();
        }
        Action::SpectrumRangeDown => {
            app.visual_range = app.visual_range.prev();
        }
        Action::ToggleSpectrumSplit => match app.visual {
            crate::app::Visual::Scope => {
                app.visual_scope_mode = app.visual_scope_mode.next();
            }
            crate::app::Visual::Spectrum => {
                app.visual_spectrum_mode = app.visual_spectrum_mode.next();
            }
            crate::app::Visual::Vfd => {
                app.visual_vfd_mode = app.visual_vfd_mode.next();
            }
            crate::app::Visual::Levels => {
                app.visual_levels_mode = app.visual_levels_mode.next();
            }
            _ => {
                app.visual_spectrum_mode = app.visual_spectrum_mode.next();
            }
        },
        Action::DumpFmPatch => app.dump_selected_fm_patch(),
    }
}
