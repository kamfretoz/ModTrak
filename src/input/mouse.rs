use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::settings as settings_keys;
use crate::app::{
    App, Focus, LoadMode, Overlay, PlaylistOp, ScrollbarDrag, SplitSource, TransportDrag,
};
use crate::files::Movement;
use crate::ui::{
    hit_map::FilterOwner,
    scroll,
    settings::{self, SettingId, SettingsRow},
};

fn seek_at_column(app: &mut App, bar: Rect, column: u16) {
    if bar.width <= 1 {
        return;
    }
    let clamped = column.clamp(bar.x, bar.right() - 1);
    let ratio = f64::from(clamped - bar.x) / f64::from(bar.width - 1);
    let target = app.controller.as_ref().and_then(|c| {
        let duration = c.current().duration.filter(|d| *d > 0.0)?;
        Some((duration * ratio.clamp(0.0, 1.0)).clamp(0.0, duration))
    });
    if let Some(target) = target {
        let _ = app.seek_to(target);
    }
}

fn volume_at_column(app: &mut App, slider: Rect, column: u16) {
    if slider.width <= 1 {
        return;
    }
    let clamped = column.clamp(slider.x, slider.right() - 1);
    let ratio = f32::from(clamped - slider.x) / f32::from(slider.width - 1);
    app.set_volume(ratio);
}

pub fn handle_mouse(app: &mut App, mouse: MouseEvent) {
    let pos = Position::new(mouse.column, mouse.row);
    if !matches!(app.overlay, Overlay::None) {
        app.queue_ui.dragging = None;
        app.transport_drag = None;
        app.scrollbar_drag = None;
        handle_overlay_mouse(app, mouse, pos);
        return;
    }

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => handle_left_click(app, mouse, pos),
        MouseEventKind::Down(MouseButton::Right) => handle_right_click(app, mouse, pos),
        MouseEventKind::Drag(MouseButton::Left) => handle_drag(app, mouse),
        MouseEventKind::Up(MouseButton::Left) => {
            app.queue_ui.dragging = None;
            app.transport_drag = None;
            app.scrollbar_drag = None;
        }
        MouseEventKind::ScrollUp => handle_scroll(app, pos, true),
        MouseEventKind::ScrollDown => handle_scroll(app, pos, false),
        _ => {}
    }
}

fn handle_right_click(app: &mut App, mouse: MouseEvent, pos: Position) {
    if app
        .hit_map
        .volume_area
        .is_some_and(|rect| rect.contains(pos))
    {
        app.toggle_mute();
        return;
    }
    if app
        .hit_map
        .theme_toggle
        .is_some_and(|rect| rect.contains(pos))
    {
        app.step_theme(false);
        return;
    }
    if let Some((_, ch)) = app.hit_map.timeline.as_ref().and_then(|thit| {
        thit.channel_headers
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
    }) {
        app.timeline.state.selected_channel = ch;
        app.toggle_channel_solo(ch);
        return;
    }
    if let Some((_, idx)) = app.hit_map.timeline.as_ref().and_then(|thit| {
        thit.sample_rows
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
    }) {
        app.timeline.state.selected_sample = idx;
        app.toggle_instrument_mute(idx);
        return;
    }
    if let Some(hit) = app.hit_map.playlists.filter(|h| h.area.contains(pos)) {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        if let Some(idx) = hit.row_at(mouse.column, mouse.row) {
            let name = app
                .playlists
                .filtered_entries()
                .nth(idx)
                .map(|entry| entry.name.clone());
            if let Some(name) = name {
                app.playlists.selected = Some(name.clone());
                app.playlist_action(name, PlaylistOp::Load(LoadMode::Append), false);
            }
        }
        return;
    }
    if let Some(hit) = app.hit_map.settings.filter(|h| h.area.contains(pos)) {
        app.commit_active_filters();
        if let Some(idx) = hit.row_at(mouse.column, mouse.row) {
            let visible = settings::visible_rows_for_app(app);
            if let Some(&(canon_idx, SettingsRow::Item(id))) = visible.get(idx) {
                app.settings_ui.selected = canon_idx;
                app.settings_ui.focus = crate::app::SettingsFocus::Items;
                if !matches!(
                    id,
                    SettingId::ResetDefaults
                        | SettingId::ClearTrackOverride
                        | SettingId::Soundfont
                        | SettingId::LibraryFolders
                        | SettingId::About
                ) {
                    settings_keys::apply_setting(app, id, false);
                    settings::ensure_valid_selection(app);
                }
            }
        }
    }
}

fn scroll_list_to_row(app: &mut App, target: ScrollbarDrag, row: u16) {
    match target {
        ScrollbarDrag::Browser => {
            let Some(hit) = app.hit_map.browser else {
                return;
            };
            if app.library_mode {
                let cur = app.library.selected_filtered_index().unwrap_or(0);
                let next = scroll::jump_to_row_with(
                    hit,
                    row,
                    cur,
                    &app.library.scroll_offset,
                    app.scrolloff,
                );
                app.library.select_filtered_index(next);
            } else if let Some(browser) = &mut app.browser {
                let visible = browser.visible();
                let cur = browser
                    .selected()
                    .and_then(|sel| visible.iter().position(|e| e.path == sel.path))
                    .unwrap_or(0);
                let next =
                    scroll::jump_to_row_with(hit, row, cur, &browser.scroll_offset, app.scrolloff);
                browser.select_visible(next);
            }
        }
        ScrollbarDrag::Queue => {
            let Some(hit) = app.hit_map.queue else {
                return;
            };
            let entries = app.queue.entries();
            if entries.is_empty() {
                return;
            }
            let cur = entries
                .iter()
                .position(|entry| Some(entry.id) == app.queue.selected())
                .unwrap_or(0);
            let next = scroll::jump_to_row_with(hit, row, cur, &app.queue_scroll, app.scrolloff);
            if let Some(id) = entries.get(next).map(|entry| entry.id) {
                app.queue.select(id);
            }
        }
        ScrollbarDrag::Playlists => {
            let Some(hit) = app.hit_map.playlists else {
                return;
            };
            let filtered: Vec<String> = app
                .playlists
                .filtered_entries()
                .map(|entry| entry.name.clone())
                .collect();
            if filtered.is_empty() {
                return;
            }
            let cur = app
                .playlists
                .selected
                .as_ref()
                .and_then(|sel| filtered.iter().position(|name| name == sel))
                .unwrap_or(0);
            let next = scroll::jump_to_row_with(
                hit,
                row,
                cur,
                &app.playlists.scroll_offset,
                app.scrolloff,
            );
            if let Some(name) = filtered.get(next) {
                app.playlists.selected = Some(name.clone());
            }
        }
    }
}

fn handle_drag(app: &mut App, mouse: MouseEvent) {
    if let Some(target) = app.scrollbar_drag {
        scroll_list_to_row(app, target, mouse.row);
        return;
    }
    if let Some(drag) = app.transport_drag {
        match drag {
            TransportDrag::Seek => {
                if let Some(bar) = app.hit_map.seek_bar {
                    seek_at_column(app, bar, mouse.column);
                }
            }
            TransportDrag::Volume => {
                if let Some(slider) = app.hit_map.volume_slider {
                    volume_at_column(app, slider, mouse.column);
                }
            }
        }
        return;
    }
    let Some(drag_id) = app.queue_ui.dragging else {
        return;
    };
    let Some(hit) = app.hit_map.queue else {
        return;
    };
    let len = app.queue.entries().len();
    if len == 0 || hit.rows_area.height == 0 {
        return;
    }
    let clamped_row = mouse
        .row
        .clamp(hit.rows_area.y, hit.rows_area.bottom().saturating_sub(1));
    let rel = usize::from(clamped_row - hit.rows_area.y);
    let target = hit.offset.saturating_add(rel).min(len - 1);
    if app.queue.move_to(drag_id, target) {
        let _ = app.queue.select(drag_id);
        app.hit_map.last_click = None;
    }
}

fn handle_overlay_mouse(app: &mut App, mouse: MouseEvent, pos: Position) {
    if matches!(app.overlay, Overlay::Bank(_)) {
        handle_bank_mouse(app, mouse, pos);
        return;
    }
    if matches!(&app.overlay, Overlay::LibrarySources(d) if d.adding.is_some()) {
        handle_library_add_mouse(app, mouse, pos);
        return;
    }
    match mouse.kind {
        MouseEventKind::ScrollUp => match &mut app.overlay {
            Overlay::Info { vertical, .. } => *vertical = vertical.saturating_sub(1),
            Overlay::Help { scroll, .. } => *scroll = scroll.saturating_sub(1),
            Overlay::Logs(logs) => {
                logs.follow = false;
                logs.scroll = logs.scroll.saturating_sub(3);
            }
            Overlay::LibrarySources(dialog)
                if dialog.adding.is_none() && dialog.confirm_delete.is_none() =>
            {
                dialog.selected = dialog.selected.saturating_sub(1);
            }
            Overlay::Import(dialog)
                if matches!(dialog.phase, crate::library::import::Phase::Preview) =>
            {
                dialog.selected = dialog.selected.saturating_sub(1);
            }
            _ => {}
        },
        MouseEventKind::ScrollDown => {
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
            match &mut app.overlay {
                Overlay::Info { vertical, .. } => {
                    *vertical = vertical.saturating_add(1).min(info_max);
                }
                Overlay::Help { scroll } => {
                    *scroll = scroll.saturating_add(1).min(help_max);
                }
                Overlay::Logs(logs) => {
                    logs.scroll = logs.scroll.saturating_add(3);
                }
                Overlay::LibrarySources(dialog)
                    if dialog.adding.is_none() && dialog.confirm_delete.is_none() =>
                {
                    if !app.library_sources.is_empty() {
                        dialog.selected = (dialog.selected + 1).min(app.library_sources.len() - 1);
                    }
                }
                Overlay::Import(dialog)
                    if matches!(dialog.phase, crate::library::import::Phase::Preview) =>
                {
                    dialog.selected =
                        (dialog.selected + 1).min(dialog.candidates.len().saturating_sub(1));
                }
                _ => {}
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if let Overlay::Logs(logs) = &mut app.overlay
                && let Some(logs_hit) = &app.hit_map.logs
                && let Some((_, idx)) = logs_hit.tabs.iter().find(|(rect, _)| rect.contains(pos))
            {
                logs.filter = crate::platform::logging::LogFilter::from_index(*idx);
                logs.follow = true;
                return;
            }
            if let Overlay::Import(dialog) = &mut app.overlay
                && matches!(dialog.phase, crate::library::import::Phase::Preview)
                && let Some(list) = app.hit_map.import_list
                && list.rows_area.contains(pos)
            {
                let idx = list.offset + usize::from(pos.y - list.rows_area.y) / 2;
                if idx < list.len {
                    dialog.selected = idx;
                    if app
                        .hit_map
                        .is_double_click(std::time::Instant::now(), pos.x, pos.y)
                        && matches!(
                            dialog.candidates.get(idx).map(|c| &c.kind),
                            Some(crate::library::import::Kind::Directory)
                        )
                    {
                        app.open_import_directory();
                    }
                    return;
                }
            }
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && dialog.adding.is_none()
                && dialog.confirm_delete.is_none()
                && let Some(list) = app.hit_map.library_sources
                && let Some(idx) = list.row_at(pos.x, pos.y)
            {
                let already_selected = dialog.selected == idx;
                dialog.selected = idx;
                let clicked_badge = pos.x < list.rows_area.x.saturating_add(17);
                let double = app.hit_map.is_double_click(Instant::now(), pos.x, pos.y);
                if (already_selected && clicked_badge) || double {
                    app.toggle_library_source_recursive(idx);
                }
                return;
            }
            let dismissible = matches!(
                app.overlay,
                Overlay::Info { .. }
                    | Overlay::Help { .. }
                    | Overlay::Logs(_)
                    | Overlay::LibrarySources(crate::app::library::LibrarySourcesDialog {
                        adding: None,
                        confirm_delete: None,
                        ..
                    })
                    | Overlay::Clear
                    | Overlay::DeletePlaylist { .. }
                    | Overlay::Overwrite { .. }
            );
            if dismissible
                && app
                    .hit_map
                    .overlay_box
                    .is_some_and(|rect| !rect.contains(pos))
            {
                app.overlay = Overlay::None;
            }
        }
        _ => {}
    }
}

fn handle_bank_mouse(app: &mut App, mouse: MouseEvent, pos: Position) {
    let Some(bhit) = app.hit_map.bank else {
        return;
    };
    match mouse.kind {
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            if bhit.modal.contains(pos) {
                let movement = if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                    Movement::Up
                } else {
                    Movement::Down
                };
                app.move_bank(movement);
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if !bhit.modal.contains(pos) {
                app.cancel_bank();
                return;
            }
            if bhit.browse_tab.contains(pos) {
                if let Overlay::Bank(dialog) = &mut app.overlay {
                    dialog.focus = crate::app::soundfont::Focus::Browse;
                }
                return;
            }
            if bhit.path_tab.contains(pos) || bhit.path_input.contains(pos) {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
                if let Overlay::Bank(dialog) = &mut app.overlay {
                    dialog.focus = crate::app::soundfont::Focus::Path;
                }
                return;
            }
            if let Some(fhit) = bhit.filter_bar.filter(|f| f.bar.contains(pos)) {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    if fhit.clear.is_some_and(|r| r.contains(pos)) {
                        picker.clear_filter();
                    } else {
                        picker.start_filter();
                        if let Overlay::Bank(dialog) = &mut app.overlay {
                            dialog.focus = crate::app::soundfont::Focus::Browse;
                        }
                    }
                }
                return;
            }
            if let Some(lhit) = bhit.list.filter(|l| l.area.contains(pos)) {
                if let Overlay::Bank(dialog) = &mut app.overlay {
                    dialog.focus = crate::app::soundfont::Focus::Browse;
                }
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
                if let Some(idx) = lhit.row_at(mouse.column, mouse.row) {
                    let selected = app
                        .browser
                        .as_mut()
                        .and_then(|b| b.picker.as_mut())
                        .is_some_and(|p| p.select_visible(idx));
                    if selected
                        && app
                            .hit_map
                            .is_double_click(Instant::now(), mouse.column, mouse.row)
                    {
                        app.submit_bank_browse();
                    }
                }
            }
        }
        _ => {}
    }
}

fn handle_library_add_mouse(app: &mut App, mouse: MouseEvent, pos: Position) {
    let Some(hit) = app.hit_map.library_add else {
        return;
    };
    match mouse.kind {
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            if hit.modal.contains(pos) {
                let movement = if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                    Movement::Up
                } else {
                    Movement::Down
                };
                app.move_library_picker(movement);
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if !hit.modal.contains(pos) {
                let in_browse = matches!(
                    &app.overlay,
                    Overlay::LibrarySources(d)
                        if d.adding
                            .as_ref()
                            .is_some_and(|a| a.focus == crate::app::library::AddFolderFocus::Browse)
                );
                if in_browse {
                    app.close_library_folder_picker();
                }
                return;
            }
            if hit.browse_tab.contains(pos) {
                if app.browser.is_some()
                    && let Overlay::LibrarySources(dialog) = &mut app.overlay
                {
                    dialog.error = None;
                    if let Some(add) = &mut dialog.adding {
                        add.focus = crate::app::library::AddFolderFocus::Browse;
                    }
                }
                return;
            }
            if hit.path_tab.contains(pos) || hit.path_input.contains(pos) {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
                let cursor = match &mut app.overlay {
                    Overlay::LibrarySources(dialog) => {
                        dialog.error = None;
                        if let Some(add) = &mut dialog.adding {
                            add.focus = crate::app::library::AddFolderFocus::Path;
                            Some(add.path_text.len())
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(c) = cursor {
                    app.modal_cursor = c;
                }
                return;
            }
            if hit.mode_toggle.contains(pos) {
                if let Overlay::LibrarySources(dialog) = &mut app.overlay
                    && let Some(add) = &mut dialog.adding
                {
                    add.recursive = !add.recursive;
                }
                return;
            }
            if hit.add_button.contains(pos) {
                app.add_library_picker_current();
                return;
            }
            if let Some(fhit) = hit.filter_bar.filter(|f| f.bar.contains(pos)) {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    if fhit.clear.is_some_and(|r| r.contains(pos)) {
                        picker.clear_filter();
                    } else {
                        picker.start_filter();
                        if let Overlay::LibrarySources(dialog) = &mut app.overlay
                            && let Some(add) = &mut dialog.adding
                        {
                            add.focus = crate::app::library::AddFolderFocus::Browse;
                        }
                    }
                }
                return;
            }
            if let Some(lhit) = hit.list.filter(|l| l.area.contains(pos)) {
                if let Overlay::LibrarySources(dialog) = &mut app.overlay
                    && let Some(add) = &mut dialog.adding
                {
                    add.focus = crate::app::library::AddFolderFocus::Browse;
                }
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
                if let Some(idx) = lhit.row_at(mouse.column, mouse.row) {
                    let selected = app
                        .browser
                        .as_mut()
                        .and_then(|b| b.picker.as_mut())
                        .is_some_and(|p| p.select_visible(idx));
                    if selected {
                        if pos.x < lhit.rows_area.x.saturating_add(6) {
                            app.toggle_library_picker_selected();
                        } else if app.hit_map.is_double_click(
                            Instant::now(),
                            mouse.column,
                            mouse.row,
                        ) {
                            app.open_library_picker_selected();
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn handle_left_click(app: &mut App, mouse: MouseEvent, pos: Position) {
    app.queue_ui.dragging = None;
    app.transport_drag = None;
    app.scrollbar_drag = None;
    if let Some((_, tab)) = app
        .hit_map
        .tabs
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .copied()
    {
        app.set_tab(tab);
        return;
    }
    if app
        .hit_map
        .theme_toggle
        .is_some_and(|rect| rect.contains(pos))
    {
        app.step_theme(true);
        return;
    }
    if app
        .hit_map
        .help_button
        .is_some_and(|rect| rect.contains(pos))
    {
        app.commit_active_filters();
        app.overlay = Overlay::Help { scroll: 0 };
        return;
    }
    if let Some((_, mode)) = app
        .hit_map
        .visual_modes
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .copied()
    {
        app.set_visual(mode);
        return;
    }
    if let Some((_, slot)) = app
        .hit_map
        .dash_headers
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .copied()
    {
        if let Some(pane) = app.dash_panes.get_mut(slot) {
            *pane = pane.step(true);
            app.message = format!("Dashboard pane: {}", pane.label());
        }
        return;
    }
    if app
        .hit_map
        .visual_split_toggle
        .is_some_and(|rect| rect.contains(pos))
    {
        match app.visual {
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
            crate::app::Visual::Demoscene => {
                app.visual_demoscene_mode = app.visual_demoscene_mode.next();
            }
            _ => {}
        }
        return;
    }
    if app
        .hit_map
        .frozen_badge
        .is_some_and(|rect| rect.contains(pos))
        && app.frozen
    {
        app.set_frozen(false);
        return;
    }
    if app
        .hit_map
        .deck_scope
        .is_some_and(|rect| rect.contains(pos))
    {
        app.deck_scope_mode = app.deck_scope_mode.next();
        app.commit_state();
        return;
    }
    if let Some((rect, key_label)) = app
        .hit_map
        .hint_buttons
        .iter()
        .find(|(rect, _)| rect.contains(pos))
        .cloned()
        && let Some(key_event) = parse_hint_key(&key_label, pos.x, rect)
    {
        super::handle_key(app, key_event);
        return;
    }
    if app
        .hit_map
        .deck_center
        .is_some_and(|rect| rect.contains(pos))
    {
        app.deck_center_mode = app.deck_center_mode.next();
        return;
    }
    if app
        .hit_map
        .prev_track
        .is_some_and(|rect| rect.contains(pos))
    {
        app.previous_track();
        return;
    }
    if app
        .hit_map
        .play_toggle
        .is_some_and(|rect| rect.contains(pos))
    {
        app.play_pause();
        return;
    }
    if app
        .hit_map
        .next_track
        .is_some_and(|rect| rect.contains(pos))
    {
        app.next_track();
        return;
    }
    if app
        .hit_map
        .shuffle_badge
        .is_some_and(|rect| rect.contains(pos))
    {
        app.queue.toggle_shuffle();
        return;
    }
    if app
        .hit_map
        .repeat_badge
        .is_some_and(|rect| rect.contains(pos))
    {
        app.queue.cycle_repeat();
        return;
    }
    if let Some(slider) = app
        .hit_map
        .volume_slider
        .filter(|rect| rect.contains(pos) && rect.width > 1)
    {
        volume_at_column(app, slider, mouse.column);
        app.transport_drag = Some(TransportDrag::Volume);
        return;
    }
    if app
        .hit_map
        .volume_area
        .is_some_and(|rect| rect.contains(pos))
    {
        app.toggle_mute();
        return;
    }
    if app
        .hit_map
        .time_toggle
        .is_some_and(|rect| rect.contains(pos))
    {
        app.transport_remaining = !app.transport_remaining;
        return;
    }
    if let Some(bar) = app
        .hit_map
        .seek_bar
        .filter(|rect| rect.contains(pos) && rect.width > 1)
    {
        seek_at_column(app, bar, mouse.column);
        app.transport_drag = Some(TransportDrag::Seek);
        return;
    }

    if app
        .hit_map
        .info_panel_close
        .is_some_and(|rect| rect.contains(pos))
    {
        app.info_panel = false;
        app.commit_state();
        return;
    }

    if let Some(fhit) = app
        .hit_map
        .filter_bars
        .iter()
        .find(|h| h.bar.contains(pos))
        .copied()
    {
        if fhit.clear.is_some_and(|rect| rect.contains(pos)) {
            match fhit.owner {
                FilterOwner::Files => {
                    if app.library_mode && app.is_files_focused() {
                        app.library.clear_filter();
                    } else if let Some(browser) = &mut app.browser {
                        browser.clear_filter();
                    }
                }
                FilterOwner::Queue => app.clear_queue_search(),
                FilterOwner::Playlists => app.playlists.clear_filter(),
                FilterOwner::Settings => app.settings_ui.clear_filter(),
                FilterOwner::Soundfont | FilterOwner::LibraryPicker => {}
            }
        } else {
            match fhit.owner {
                FilterOwner::Files => {
                    app.focus = Focus::Browser;
                    app.sync_tab_from_focus();
                    if app.library_mode && app.is_files_focused() {
                        app.library.start_filter();
                    } else if let Some(browser) = &mut app.browser {
                        browser.start_filter();
                    }
                }
                FilterOwner::Queue => {
                    app.focus = Focus::Queue;
                    app.sync_tab_from_focus();
                    app.start_queue_search();
                }
                FilterOwner::Playlists => {
                    app.focus = Focus::Browser;
                    app.sync_tab_from_focus();
                    app.playlists.start_filter();
                }
                FilterOwner::Settings => app.settings_ui.start_filter(),
                FilterOwner::Soundfont | FilterOwner::LibraryPicker => {}
            }
        }
        return;
    }

    if app
        .hit_map
        .browser_strip
        .mode_library
        .is_some_and(|r| r.contains(pos))
    {
        app.set_library_source(SplitSource::Files, true);
        return;
    }
    if app
        .hit_map
        .browser_strip
        .mode_files
        .is_some_and(|r| r.contains(pos))
    {
        app.set_library_source(SplitSource::Files, false);
        return;
    }
    if app
        .hit_map
        .browser_strip
        .mode_playlists
        .is_some_and(|r| r.contains(pos))
    {
        app.set_library_source(SplitSource::Playlists, false);
        return;
    }
    if let Some((_, group)) = app
        .hit_map
        .browser_strip
        .group_tabs
        .iter()
        .find(|(r, _)| r.contains(pos))
        .copied()
    {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        if app.hit_map.browser_strip.group_tabs.len() == 1 {
            app.library.cycle_group(true);
        } else {
            app.library.set_group(group);
        }
        return;
    }
    if app
        .hit_map
        .browser_strip
        .format_prev
        .is_some_and(|r| r.contains(pos))
    {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        app.library.step_format_filter(false);
        return;
    }
    if app
        .hit_map
        .browser_strip
        .format_next
        .is_some_and(|r| r.contains(pos))
    {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        app.library.step_format_filter(true);
        return;
    }
    if let Some((_, fmt)) = app
        .hit_map
        .browser_strip
        .format_chips
        .iter()
        .find(|(r, _)| r.contains(pos))
        .cloned()
    {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        app.library.set_format_filter(fmt);
        return;
    }
    if let Some((_, path)) = app
        .hit_map
        .browser_strip
        .breadcrumbs
        .iter()
        .find(|(r, _)| r.contains(pos))
        .cloned()
    {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        if let Some(browser) = &mut app.browser {
            browser.navigate(path);
        }
        return;
    }

    if let Some(hit) = app.hit_map.browser.filter(|h| h.area.contains(pos)) {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        if hit.is_on_scrollbar(mouse.column, mouse.row) {
            app.hit_map.last_click = None;
            app.scrollbar_drag = Some(ScrollbarDrag::Browser);
            scroll_list_to_row(app, ScrollbarDrag::Browser, mouse.row);
            return;
        }
        if let Some(idx) = hit.row_at(mouse.column, mouse.row) {
            if app.library_mode {
                app.library.select_filtered_index(idx);
                if app
                    .hit_map
                    .is_double_click(Instant::now(), mouse.column, mouse.row)
                {
                    app.play_library_selected();
                }
            } else if let Some(browser) = &mut app.browser
                && browser.select_visible(idx)
                && app
                    .hit_map
                    .is_double_click(Instant::now(), mouse.column, mouse.row)
            {
                browser.open();
                if let Some(path) = browser.selected_file.take() {
                    app.append_file(path, true);
                }
            }
        }
        return;
    }

    if let Some(hit) = app.hit_map.queue.filter(|h| h.area.contains(pos)) {
        app.commit_active_filters();
        app.focus = Focus::Queue;
        app.sync_tab_from_focus();
        if hit.is_on_scrollbar(mouse.column, mouse.row) {
            app.hit_map.last_click = None;
            app.scrollbar_drag = Some(ScrollbarDrag::Queue);
            scroll_list_to_row(app, ScrollbarDrag::Queue, mouse.row);
            return;
        }
        if let Some(idx) = hit.row_at(mouse.column, mouse.row)
            && let Some(id) = app.queue.entries().get(idx).map(|entry| entry.id)
        {
            app.queue.select(id);
            if app
                .hit_map
                .is_double_click(Instant::now(), mouse.column, mouse.row)
            {
                app.play_entry(id);
            } else {
                app.queue_ui.dragging = Some(id);
            }
        }
        return;
    }

    if let Some(hit) = app.hit_map.playlists.filter(|h| h.area.contains(pos)) {
        app.commit_active_filters();
        app.focus = Focus::Browser;
        app.sync_tab_from_focus();
        if hit.is_on_scrollbar(mouse.column, mouse.row) {
            app.hit_map.last_click = None;
            app.scrollbar_drag = Some(ScrollbarDrag::Playlists);
            scroll_list_to_row(app, ScrollbarDrag::Playlists, mouse.row);
            return;
        }
        if let Some(idx) = hit.row_at(mouse.column, mouse.row) {
            let name = app
                .playlists
                .filtered_entries()
                .nth(idx)
                .map(|entry| entry.name.clone());
            if let Some(name) = name {
                app.playlists.selected = Some(name.clone());
                if app
                    .hit_map
                    .is_double_click(Instant::now(), mouse.column, mouse.row)
                {
                    app.load_playlist_replace(name);
                }
            }
        }
        return;
    }

    if let Some(thit) = app.hit_map.timeline.clone() {
        if thit.follow_badge.is_some_and(|rect| rect.contains(pos)) {
            app.timeline.state.toggle_follow();
            return;
        }
        if let Some((_, subview)) = thit
            .midi_subview_tabs
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.timeline.state.midi_subview = subview;
            app.timeline.state.note_scroll = 0;
            app.timeline.state.note_offset.set(0);
            return;
        }
        if let Some((_, subview)) = thit
            .subview_tabs
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.timeline.state.subview = subview;
            if subview != crate::ui::timeline::TrackerSubView::Pattern {
                app.ensure_module_assets();
            }
            return;
        }
        if let Some((_, order_idx)) = thit
            .orders
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.timeline.state.select_order(order_idx);
            return;
        }
        if let Some((_, ch)) = thit
            .channel_headers
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.timeline.state.selected_channel = ch;
            app.toggle_channel_mute(ch);
            return;
        }
        if let Some((_, idx)) = thit
            .sample_rows
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.timeline.state.selected_sample = idx;
            if app
                .hit_map
                .is_double_click(Instant::now(), mouse.column, mouse.row)
            {
                app.audition_current_sample(60);
            }
            return;
        }
        if let Some((_, note)) = thit
            .piano_keys
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.audition_current_sample(note);
            return;
        }
    }

    if let Some(nav) = app.hit_map.settings_nav.clone() {
        if let Some((_, cat)) = nav
            .categories
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.commit_active_filters();
            app.settings_ui.set_category(cat);
            app.settings_ui.drill_in = true;
            settings::ensure_valid_selection(app);
            return;
        }
        if let Some((_, sub_idx)) = nav
            .subtabs
            .iter()
            .find(|(rect, _)| rect.contains(pos))
            .copied()
        {
            app.commit_active_filters();
            app.settings_ui.set_subtab(sub_idx);
            app.settings_ui.focus = crate::app::SettingsFocus::Items;
            settings::ensure_valid_selection(app);
            return;
        }
    }

    if let Some(hit) = app.hit_map.settings.filter(|h| h.area.contains(pos)) {
        app.commit_active_filters();
        app.settings_ui.focus = crate::app::SettingsFocus::Items;
        if let Some(idx) = hit.row_at(mouse.column, mouse.row) {
            let visible = settings::visible_rows_for_app(app);
            if let Some(&(canon_idx, SettingsRow::Item(id))) = visible.get(idx) {
                app.settings_ui.selected = canon_idx;
                if app
                    .hit_map
                    .is_double_click(Instant::now(), mouse.column, mouse.row)
                {
                    settings_keys::apply_setting(app, id, true);
                    settings::ensure_valid_selection(app);
                }
            }
        }
    }
}

fn handle_scroll(app: &mut App, pos: Position, up: bool) {
    if app.hit_map.nav_bar.is_some_and(|rect| rect.contains(pos)) {
        let target = if up {
            app.active_tab.prev()
        } else {
            app.active_tab.next()
        };
        app.set_tab(target);
        return;
    }
    if app.hit_map.seek_bar.is_some_and(|rect| rect.contains(pos)) {
        app.seek_by(if up { 5.0 } else { -5.0 });
        return;
    }
    if app
        .hit_map
        .volume_area
        .is_some_and(|rect| rect.contains(pos))
    {
        app.adjust_volume(if up { 0.05 } else { -0.05 });
        return;
    }
    if app.active_tab == crate::app::ActiveTab::Visualizer
        && app
            .hit_map
            .visual_plot
            .is_some_and(|rect| rect.contains(pos))
    {
        app.step_visual(!up);
        return;
    }
    if app.active_tab == crate::app::ActiveTab::Timeline
        && app
            .hit_map
            .timeline
            .as_ref()
            .is_some_and(|t| t.body.contains(pos))
    {
        let midi = app
            .timeline
            .target
            .as_ref()
            .is_some_and(|(p, _)| crate::library::import::is_midi_extension(p));
        if midi && app.timeline.state.midi_scrollable() {
            if up {
                app.timeline.state.note_scroll = app.timeline.state.note_scroll.saturating_sub(3);
            } else {
                app.timeline.state.note_scroll = app.timeline.state.note_scroll.saturating_add(3);
            }
        } else if midi {
            app.timeline.state.scroll_pitch(if up { 3 } else { -3 });
        } else if app.timeline.state.subview == crate::ui::timeline::TrackerSubView::Samples {
            let max_idx = app
                .timeline
                .assets
                .as_ref()
                .map_or(0, |a| a.samples.len().saturating_sub(1));
            app.timeline.state.selected_sample = if up {
                app.timeline.state.selected_sample.saturating_sub(1)
            } else {
                app.timeline.state.selected_sample.saturating_add(1).min(max_idx)
            };
        } else {
            app.timeline.state.browse_rows(if up { -3 } else { 3 });
        }
        return;
    }
    if app
        .hit_map
        .info_panel_area
        .is_some_and(|rect| rect.contains(pos))
    {
        let cur = app.info_panel_scroll.get();
        let next = if up {
            cur.saturating_sub(3)
        } else {
            cur.saturating_add(3).min(app.hit_map.info_panel_max_scroll)
        };
        app.info_panel_scroll.set(next);
        return;
    }
    if let Some(hit) = app.hit_map.browser.filter(|h| h.area.contains(pos)) {
        if app.library_mode {
            let cur = app.library.selected_filtered_index().unwrap_or(0);
            let next =
                scroll::wheel_step_with(hit, cur, up, &app.library.scroll_offset, app.scrolloff);
            app.library.select_filtered_index(next);
        } else if let Some(browser) = &mut app.browser {
            let visible = browser.visible();
            let cur = browser
                .selected()
                .and_then(|sel| visible.iter().position(|e| e.path == sel.path))
                .unwrap_or(0);
            let next = scroll::wheel_step_with(hit, cur, up, &browser.scroll_offset, app.scrolloff);
            browser.select_visible(next);
        }
        return;
    }
    if let Some(hit) = app.hit_map.queue.filter(|h| h.area.contains(pos)) {
        let entries = app.queue.entries();
        if entries.is_empty() {
            return;
        }
        let cur = entries
            .iter()
            .position(|entry| Some(entry.id) == app.queue.selected())
            .unwrap_or(0);
        let next = scroll::wheel_step_with(hit, cur, up, &app.queue_scroll, app.scrolloff);
        if let Some(id) = entries.get(next).map(|entry| entry.id) {
            app.queue.select(id);
        }
        return;
    }
    if let Some(hit) = app.hit_map.playlists.filter(|h| h.area.contains(pos)) {
        let filtered: Vec<String> = app
            .playlists
            .filtered_entries()
            .map(|entry| entry.name.clone())
            .collect();
        if filtered.is_empty() {
            return;
        }
        let cur = app
            .playlists
            .selected
            .as_ref()
            .and_then(|sel| filtered.iter().position(|name| name == sel))
            .unwrap_or(0);
        let next =
            scroll::wheel_step_with(hit, cur, up, &app.playlists.scroll_offset, app.scrolloff);
        if let Some(name) = filtered.get(next) {
            app.playlists.selected = Some(name.clone());
        }
        return;
    }
    if app
        .hit_map
        .settings_nav
        .as_ref()
        .is_some_and(|h| h.categories_area.is_some_and(|r| r.contains(pos)))
    {
        let next = app.settings_ui.category.step(!up);
        app.settings_ui.set_category(next);
        settings::ensure_valid_selection(app);
        return;
    }
    if app.hit_map.settings.is_some_and(|h| h.area.contains(pos)) {
        app.settings_ui.selected = settings::step_visible_item(app, app.settings_ui.selected, up);
    }
}

fn parse_hint_key(label: &str, click_x: u16, rect: ratatui::layout::Rect) -> Option<KeyEvent> {
    let primary = label.split(" or ").next().unwrap_or(label).trim();
    if let Some((left, right)) = primary.split_once('/') {
        let on_right = click_x >= rect.x.saturating_add(rect.width / 2);
        let chosen = if on_right { right } else { left };
        if let Some(ev) = parse_single_hint_key(chosen) {
            return Some(ev);
        }
        return parse_single_hint_key(left);
    }
    parse_single_hint_key(primary)
}

fn parse_single_hint_key(tok: &str) -> Option<KeyEvent> {
    let tok = tok.trim();
    let code = match tok {
        "Space" => KeyCode::Char(' '),
        "Enter" | "↵" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Bksp" => KeyCode::Backspace,
        "←" | "<-" => KeyCode::Left,
        "→" | "->" => KeyCode::Right,
        "↑" | "Up" => KeyCode::Up,
        "↓" | "Dn" => KeyCode::Down,
        "PgUp" => KeyCode::PageUp,
        "PgDn" => KeyCode::PageDown,
        "F5" => KeyCode::F(5),
        "F6" => KeyCode::F(6),
        s if s.starts_with('^') && s.len() == 2 => {
            let ch = s.chars().nth(1)?.to_ascii_lowercase();
            return Some(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL));
        }
        s if s.starts_with("Alt+") && s.len() == 5 => {
            let ch = s.chars().nth(4)?.to_ascii_lowercase();
            return Some(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::ALT));
        }
        s if s.chars().count() == 1 => KeyCode::Char(s.chars().next()?),
        _ => return None,
    };
    Some(KeyEvent::new(code, KeyModifiers::NONE))
}
