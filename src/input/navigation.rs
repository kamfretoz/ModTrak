use crate::{
    app::{App, LoadMode, Overlay, PlaylistOp},
    files::Movement,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::modals::movement_from_key;

pub(super) fn browser(app: &mut App, key: KeyEvent) -> bool {
    if app.library_mode && app.is_files_focused() {
        return library(app, key);
    }
    let vim = app.vim_keys();
    let Some(browser) = &mut app.browser else {
        return false;
    };
    if let Some(movement) = movement_from_key(key, vim) {
        browser.move_selection(movement);
        return true;
    }
    if key.kind != KeyEventKind::Press {
        return false;
    }
    match key.code {
        KeyCode::Left | KeyCode::Backspace => browser.parent(),
        KeyCode::Char('h') if vim => browser.parent(),
        KeyCode::Right | KeyCode::Enter => {
            browser.open();
            if let Some(path) = browser.selected_file.take() {
                if crate::queue::m3u_pls::is_playlist_extension(&path) {
                    app.open_external_playlist(path, LoadMode::Replace);
                } else {
                    app.append_file(path, true);
                }
            }
        }
        KeyCode::Char('l') if vim => {
            browser.open();
            if let Some(path) = browser.selected_file.take() {
                if crate::queue::m3u_pls::is_playlist_extension(&path) {
                    app.open_external_playlist(path, LoadMode::Replace);
                } else {
                    app.append_file(path, true);
                }
            }
        }
        KeyCode::Char('a') => {
            if let Some(entry) = browser.selected().filter(|e| !e.parent).cloned() {
                if entry.directory {
                    let id = browser.import_directory(entry.path);
                    app.folder_import = Some(id);
                    app.message = "Scanning folder...".to_owned();
                } else if crate::queue::m3u_pls::is_playlist_extension(&entry.path) {
                    app.open_external_playlist(entry.path, LoadMode::Append);
                    if let Some(browser) = &mut app.browser {
                        browser.move_selection(Movement::Down);
                    }
                } else {
                    if app.append_file(entry.path, false)
                        && let Some(browser) = &mut app.browser
                    {
                        browser.move_selection(Movement::Down);
                    }
                }
            }
        }
        KeyCode::Char('~') => {
            if let Some(home) = directories::BaseDirs::new() {
                browser.navigate(home.home_dir().to_path_buf());
            }
        }
        #[cfg(windows)]
        KeyCode::Char('\\') => browser.navigate(std::path::PathBuf::new()),
        KeyCode::Char('.') => browser.toggle_hidden(),
        KeyCode::Char('S') => browser.cycle_sort(),
        KeyCode::Char('M') => {
            if let Some(entry) = browser
                .selected()
                .filter(|e| e.directory && !e.parent)
                .cloned()
            {
                if let Some(idx) = app.find_library_source_index(&entry.path) {
                    app.remove_library_source(idx);
                    app.set_notice(format!("Removed {} from Library", entry.name));
                } else {
                    let raw = entry.path.to_string_lossy().into_owned();
                    match app.add_library_source_path(&raw, true) {
                        Ok(true) => app.set_notice(format!("Added {} to Library", entry.name)),
                        Ok(false) => app.set_notice(format!("{} already in Library", entry.name)),
                        Err(err) => app.message = format!("! ERROR {err}"),
                    }
                }
            }
        }
        KeyCode::F(5) => browser.refresh(),
        _ => return false,
    }
    true
}

fn library(app: &mut App, key: KeyEvent) -> bool {
    if let Some(movement) = movement_from_key(key, app.vim_keys()) {
        let page = app.library.page_size.get().max(1) as isize;
        match movement {
            Movement::Up => app.library.move_selection(-1),
            Movement::Down => app.library.move_selection(1),
            Movement::PageUp => app.library.move_selection(-page),
            Movement::PageDown => app.library.move_selection(page),
            Movement::First => app.library.select_first(),
            Movement::Last => app.library.select_last(),
        }
        return true;
    }
    if key.kind != KeyEventKind::Press {
        return false;
    }
    match key.code {
        KeyCode::Enter | KeyCode::Right => {
            app.play_library_selected();
        }
        KeyCode::Char('l') if app.vim_keys() => {
            app.play_library_selected();
        }
        KeyCode::Char('a') => {
            if app.enqueue_library_selected() {
                app.library.move_selection(1);
            }
        }
        KeyCode::Char('A') => app.enqueue_all_library_filtered(),
        KeyCode::Char('P') => app.play_next_library_selected(),
        KeyCode::Char('o') => app.reveal_library_selected_in_files(),
        KeyCode::Char('F') => app.library.cycle_group(true),
        KeyCode::Char('[') => app.library.step_format_filter(false),
        KeyCode::Char(']') => app.library.step_format_filter(true),
        KeyCode::Char('*') => {
            if let Some((path, fav)) = app.library.toggle_favorite_selected() {
                app.storage
                    .track_user_data
                    .entry(path.clone())
                    .and_modify(|e| e.0 = fav)
                    .or_insert((fav, 0));
                if !app.storage.startup_options.no_save
                    && let Some(browser) = &app.browser
                {
                    browser.set_track_favorite(path, fav);
                }
                app.set_notice(if fav {
                    "Added to Favorites"
                } else {
                    "Removed from Favorites"
                });
            }
        }
        KeyCode::Char('S') => app.library.cycle_sort(),
        KeyCode::Char('N') => {
            app.library.toggle_show_filenames();
        }
        KeyCode::Char('e') => app.open_library_sources(),
        KeyCode::F(5) => {
            app.start_library_scan();
            app.message = "Rescanning library...".to_owned();
        }
        _ => return false,
    }
    true
}

pub(super) fn queue(app: &mut App, key: KeyEvent) -> bool {
    if key.kind == KeyEventKind::Press
        && key.modifiers.contains(KeyModifiers::SHIFT)
        && matches!(key.code, KeyCode::Up | KeyCode::Down)
    {
        if let Some(id) = app.queue.selected() {
            app.queue
                .move_by(id, if key.code == KeyCode::Down { 1 } else { -1 });
        }
        return true;
    }
    let vim = app.vim_keys();
    let entries = app.queue.entries();
    let current = entries
        .iter()
        .position(|entry| Some(entry.id) == app.queue.selected())
        .unwrap_or(0);
    if let Some(movement) = movement_from_key(key, vim) {
        let page = app.queue_ui.page_size.get().max(1);
        let index = movement.apply(current, entries.len(), page);
        if let Some(id) = entries.get(index).map(|entry| entry.id) {
            app.queue.select(id);
        }
        return true;
    }
    if key.kind != KeyEventKind::Press {
        return false;
    }
    match key.code {
        KeyCode::Enter => {
            if let Some(id) = app.queue.selected() {
                app.play_entry(id);
            }
        }
        KeyCode::Char('J' | 'K') if vim => {
            if let Some(id) = app.queue.selected() {
                app.queue.move_by(
                    id,
                    if key.code == KeyCode::Char('J') {
                        1
                    } else {
                        -1
                    },
                );
            }
        }
        KeyCode::Char('P') => app.play_next_selected(),
        KeyCode::Char('.') => app.jump_to_playing(),
        KeyCode::Delete | KeyCode::Char('d') => app.remove_selected_from_queue(),
        KeyCode::Char('u') => app.undo_queue(),
        KeyCode::Char('X') => app.prune_unavailable_from_queue(),
        KeyCode::Char('>') => {
            if !app.queue_ui.query.is_empty() {
                app.step_queue_match(true);
            }
        }
        KeyCode::Char('<') => {
            if !app.queue_ui.query.is_empty() {
                app.step_queue_match(false);
            }
        }
        KeyCode::F(3) => {
            if !app.queue_ui.query.is_empty() {
                app.step_queue_match(!key.modifiers.contains(KeyModifiers::SHIFT));
            }
        }
        KeyCode::Char('c') => app.overlay = Overlay::Clear,
        _ => return false,
    }
    true
}

pub(super) fn playlists(app: &mut App, key: KeyEvent) -> bool {
    if let Some(movement) = movement_from_key(key, app.vim_keys()) {
        app.playlists.move_selection(movement);
        return true;
    }
    if key.kind != KeyEventKind::Press {
        return false;
    }
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return false;
    }
    let selected = app.playlists.resolved_selection();
    match key.code {
        KeyCode::F(5) => app.refresh_playlists(),
        KeyCode::Char('S') => {
            app.playlists.cycle_sort();
        }
        KeyCode::Enter => {
            if let Some(name) = selected {
                app.load_playlist_replace(name);
            }
        }
        KeyCode::Char('a') => {
            if let Some(name) = selected {
                app.playlist_action(name, PlaylistOp::Load(LoadMode::Append), false);
            }
        }
        KeyCode::Char('e') => {
            if let Some(name) = selected {
                app.overlay = Overlay::RenamePlaylist {
                    from: name.clone(),
                    text: name,
                };
            }
        }
        KeyCode::Char('E') => {
            if let Some(name) = selected {
                app.export_selected_playlist(name);
            }
        }
        KeyCode::Char('U') => {
            if let Some(name) = selected {
                app.overlay = Overlay::Overwrite { name };
            }
        }
        KeyCode::Delete | KeyCode::Char('d') => {
            if let Some(name) = selected {
                app.overlay = Overlay::DeletePlaylist { name };
            }
        }
        _ => return false,
    }
    true
}
