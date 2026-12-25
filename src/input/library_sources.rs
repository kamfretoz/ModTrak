use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::{
    app::{App, Overlay, library::AddFolderFocus},
    files::Movement,
};

pub(super) fn handle(app: &mut App, key: KeyEvent) {
    let is_adding = matches!(&app.overlay, Overlay::LibrarySources(d) if d.adding.is_some());
    if is_adding {
        handle_adding(app, key);
        return;
    }

    let confirm_delete = match &app.overlay {
        Overlay::LibrarySources(d) => d.confirm_delete,
        _ => return,
    };
    if let Some(idx) = confirm_delete {
        if key.kind == KeyEventKind::Press {
            match key.code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    app.remove_library_source(idx);
                    if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                        dialog.confirm_delete = None;
                        if dialog.selected >= app.library_sources.len() {
                            dialog.selected = app.library_sources.len().saturating_sub(1);
                        }
                    }
                }
                KeyCode::Esc | KeyCode::Char('n') => {
                    if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                        dialog.confirm_delete = None;
                    }
                }
                _ => {}
            }
        }
        return;
    }

    if key.kind != KeyEventKind::Press {
        return;
    }

    match key.code {
        KeyCode::Esc => {
            app.close_library_sources();
        }
        KeyCode::Up => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.selected = dialog.selected.saturating_sub(1);
            }
        }
        KeyCode::Char('k') if app.vim_keys() => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.selected = dialog.selected.saturating_sub(1);
            }
        }
        KeyCode::Down => {
            let len = app.library_sources.len();
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && len > 0
            {
                dialog.selected = (dialog.selected + 1).min(len - 1);
            }
        }
        KeyCode::Char('j') if app.vim_keys() => {
            let len = app.library_sources.len();
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && len > 0
            {
                dialog.selected = (dialog.selected + 1).min(len - 1);
            }
        }
        KeyCode::Home => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.selected = 0;
            }
        }
        KeyCode::End => {
            let len = app.library_sources.len();
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && len > 0
            {
                dialog.selected = len - 1;
            }
        }
        KeyCode::PageUp => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.selected = dialog.selected.saturating_sub(8);
            }
        }
        KeyCode::PageDown => {
            let len = app.library_sources.len();
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && len > 0
            {
                dialog.selected = (dialog.selected + 8).min(len - 1);
            }
        }
        KeyCode::Char('a') | KeyCode::Char('o') => {
            app.open_library_folder_picker();
        }
        KeyCode::Char(' ') | KeyCode::Char('r') => {
            let selected = match &app.overlay {
                Overlay::LibrarySources(dialog) => dialog.selected,
                _ => return,
            };
            if !app.library_sources.is_empty() {
                app.toggle_library_source_recursive(selected);
            }
        }
        KeyCode::Char('d') | KeyCode::Delete => {
            if !app.library_sources.is_empty()
                && let Overlay::LibrarySources(dialog) = &mut app.overlay
            {
                dialog.confirm_delete = Some(dialog.selected);
            }
        }
        KeyCode::Char('R') => {
            app.start_library_scan();
            app.message = "Rescanning library...".to_owned();
        }
        _ => {}
    }
}

fn handle_adding(app: &mut App, key: KeyEvent) {
    let focus = match &app.overlay {
        Overlay::LibrarySources(d) => match &d.adding {
            Some(add) => add.focus,
            None => return,
        },
        _ => return,
    };

    let editing_filter = focus == AddFolderFocus::Browse
        && app
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .is_some_and(|p| p.filter_active);

    if editing_filter {
        match key.code {
            KeyCode::Up => app.move_library_picker(Movement::Up),
            KeyCode::Down => app.move_library_picker(Movement::Down),
            KeyCode::PageUp => app.move_library_picker(Movement::PageUp),
            KeyCode::PageDown => app.move_library_picker(Movement::PageDown),
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.move_library_picker(Movement::Up);
            }
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.move_library_picker(Movement::Down);
            }
            KeyCode::Enter if key.kind == KeyEventKind::Press => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
            }
            KeyCode::Esc if key.kind == KeyEventKind::Press => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.cancel_filter();
                }
            }
            KeyCode::Tab | KeyCode::BackTab if key.kind == KeyEventKind::Press => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
                let cursor = match &mut app.overlay {
                    Overlay::LibrarySources(dialog) => {
                        dialog.error = None;
                        if let Some(add) = &mut dialog.adding {
                            add.focus = AddFolderFocus::Path;
                            Some(add.path_text.len())
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(pos) = cursor {
                    app.modal_cursor = pos;
                }
            }
            _ => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    let mut next = picker.query.clone();
                    if super::text_edit::edit_text_key(&mut next, key, 256, None) {
                        picker.search(next);
                    }
                }
            }
        }
        return;
    }

    match focus {
        AddFolderFocus::Browse => handle_browse_key(app, key),
        AddFolderFocus::Path => handle_path_key(app, key),
    }
}

fn handle_browse_key(app: &mut App, key: KeyEvent) {
    let vim = app.vim_keys();
    let no_mods = super::is_plain_text_char(key.modifiers);
    let press = key.kind == KeyEventKind::Press;

    match key.code {
        KeyCode::Esc if press => {
            let has_filter = app
                .browser
                .as_ref()
                .and_then(|b| b.picker.as_ref())
                .is_some_and(|p| !p.query.is_empty());
            if has_filter {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.clear_filter();
                }
            } else {
                app.close_library_folder_picker();
            }
        }
        KeyCode::Tab | KeyCode::BackTab if press => {
            let cursor = match &mut app.overlay {
                Overlay::LibrarySources(dialog) => {
                    dialog.error = None;
                    if let Some(add) = &mut dialog.adding {
                        add.focus = AddFolderFocus::Path;
                        Some(add.path_text.len())
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(pos) = cursor {
                app.modal_cursor = pos;
            }
        }
        KeyCode::Enter | KeyCode::Right if press => app.open_library_picker_selected(),
        KeyCode::Char('l') if vim && no_mods && press => app.open_library_picker_selected(),
        KeyCode::Backspace | KeyCode::Left if press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.error = None;
            }
            if let Some(browser) = &mut app.browser {
                browser.picker_parent();
            }
        }
        KeyCode::Char('h') if vim && no_mods && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.error = None;
            }
            if let Some(browser) = &mut app.browser {
                browser.picker_parent();
            }
        }
        KeyCode::Char('/') if no_mods && press => {
            if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                picker.start_filter();
            }
        }
        KeyCode::Char('a') if no_mods && press => {
            app.add_library_picker_current();
        }
        KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && let Some(add) = &mut dialog.adding
            {
                add.recursive = !add.recursive;
            }
        }
        KeyCode::Char('r') if no_mods && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && let Some(add) = &mut dialog.adding
            {
                add.recursive = !add.recursive;
            }
        }
        KeyCode::Char(' ') if no_mods && press => {
            app.toggle_library_picker_selected();
        }
        KeyCode::Char('~') if press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.error = None;
            }
            if let Some(browser) = &mut app.browser {
                browser.picker_home();
            }
        }
        KeyCode::Char('m') if no_mods && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.error = None;
            }
            if let Some(browser) = &mut app.browser {
                browser.picker_music_dir();
            }
        }
        KeyCode::Char('.') if no_mods && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.error = None;
            }
            if let Some(browser) = &mut app.browser {
                browser.picker_toggle_hidden();
            }
        }
        #[cfg(windows)]
        KeyCode::Char('d') if no_mods && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                dialog.error = None;
            }
            if let Some(browser) = &mut app.browser {
                browser.picker_navigate(std::path::PathBuf::new());
            }
        }
        KeyCode::Up => app.move_library_picker(Movement::Up),
        KeyCode::Char('k') if vim && no_mods => app.move_library_picker(Movement::Up),
        KeyCode::Down => app.move_library_picker(Movement::Down),
        KeyCode::Char('j') if vim && no_mods => app.move_library_picker(Movement::Down),
        KeyCode::Home => app.move_library_picker(Movement::First),
        KeyCode::End => app.move_library_picker(Movement::Last),
        KeyCode::Char('G') if vim => app.move_library_picker(Movement::Last),
        KeyCode::PageUp => app.move_library_picker(Movement::PageUp),
        KeyCode::PageDown => app.move_library_picker(Movement::PageDown),
        KeyCode::Char('u') if vim && key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.move_library_picker(Movement::PageUp);
        }
        KeyCode::Char('d') if vim && key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.move_library_picker(Movement::PageDown);
        }
        _ => {}
    }
}

fn handle_path_key(app: &mut App, key: KeyEvent) {
    let press = key.kind == KeyEventKind::Press;
    match key.code {
        KeyCode::Esc if press => app.close_library_folder_picker(),
        KeyCode::Tab | KeyCode::BackTab if press => {
            if app.browser.is_some()
                && let Overlay::LibrarySources(dialog) = &mut app.overlay
            {
                dialog.error = None;
                if let Some(add) = &mut dialog.adding {
                    add.focus = AddFolderFocus::Browse;
                }
            }
        }
        KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) && press => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && let Some(add) = &mut dialog.adding
            {
                add.recursive = !add.recursive;
            }
        }
        KeyCode::Enter if press => {
            let (raw, recursive) = match &app.overlay {
                Overlay::LibrarySources(d) => match &d.adding {
                    Some(add) => (add.path_text.clone(), add.recursive),
                    None => return,
                },
                _ => return,
            };
            match app.add_library_source_path(&raw, recursive) {
                Ok(true) => {
                    if let Some(browser) = &mut app.browser {
                        browser.close_picker();
                    }
                    if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                        dialog.adding = None;
                        dialog.error = None;
                        dialog.selected = app.library_sources.len().saturating_sub(1);
                    }
                    app.message = "Added library folder".to_owned();
                }
                Ok(false) => {
                    if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                        dialog.error = Some("Folder already in Library".to_owned());
                    }
                }
                Err(err) => {
                    if let Overlay::LibrarySources(dialog) = &mut app.overlay {
                        dialog.error = Some(err);
                    }
                }
            }
        }
        _ => {
            if let Overlay::LibrarySources(dialog) = &mut app.overlay
                && let Some(add) = &mut dialog.adding
                && super::text_edit::edit_text_key_with_cursor(
                    &mut add.path_text,
                    &mut app.modal_cursor,
                    key,
                    4096,
                    None,
                )
            {
                add.path_dirty = true;
                dialog.error = None;
            }
        }
    }
}
