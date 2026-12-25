use crate::{
    app::{ActiveTab, App, Focus},
    files::Movement,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub(super) fn edit_text_key(
    buf: &mut String,
    key: KeyEvent,
    max_bytes: usize,
    max_chars: Option<usize>,
) -> bool {
    let mut end = buf.len();
    edit_text_impl(buf, &mut end, key, max_bytes, max_chars, false)
}

pub(super) fn edit_text_key_with_cursor(
    buf: &mut String,
    cursor: &mut usize,
    key: KeyEvent,
    max_bytes: usize,
    max_chars: Option<usize>,
) -> bool {
    edit_text_impl(buf, cursor, key, max_bytes, max_chars, true)
}

pub(super) fn edit_text_impl(
    buf: &mut String,
    cursor: &mut usize,
    key: KeyEvent,
    max_bytes: usize,
    max_chars: Option<usize>,
    allow_nav: bool,
) -> bool {
    if !allow_nav
        && (matches!(
            key.code,
            KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End | KeyCode::Delete
        ) || (key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('a' | 'e'))))
    {
        return false;
    }
    if let KeyCode::Char(c) = key.code {
        if !key.modifiers.contains(KeyModifiers::CONTROL)
            && !super::is_plain_text_char(key.modifiers)
        {
            return false;
        }
        if c.is_control() && !key.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
    }
    let evt = crossterm::event::Event::Key(key);
    let Some(req) = tui_input::backend::crossterm::to_input_request(&evt) else {
        return false;
    };
    let byte_cursor = buf.floor_char_boundary(*cursor);
    let char_cursor = buf[..byte_cursor].chars().count();
    let mut input = tui_input::Input::new(buf.clone()).with_cursor(char_cursor);
    let Some(resp) = input.handle(req) else {
        return false;
    };
    if !resp.value && !resp.cursor {
        return false;
    }
    let next_val = input.value();
    if next_val.len() > max_bytes || max_chars.is_some_and(|limit| next_val.chars().count() > limit)
    {
        return true;
    }
    *buf = next_val.to_owned();
    *cursor = buf
        .char_indices()
        .nth(input.cursor())
        .map_or(buf.len(), |(i, _)| i);
    true
}

pub(super) fn inline_filter(app: &mut App, key: KeyEvent) {
    let settings = app.active_tab == ActiveTab::Settings;
    let playlists = !settings && app.is_playlists_focused();
    let queue = !settings && !playlists && app.focus == Focus::Queue;
    let library = !settings && !playlists && !queue && app.library_mode && app.is_files_focused();
    match key.code {
        KeyCode::Up => {
            if settings {
                app.settings_ui.selected =
                    crate::ui::settings::step_visible_item(app, app.settings_ui.selected, true);
            } else if playlists {
                app.playlists.move_selection(Movement::Up);
            } else if queue {
                app.step_queue_match(false);
            } else if library {
                app.library.move_selection(-1);
            } else if let Some(browser) = &mut app.browser {
                browser.move_selection(Movement::Up);
            }
            return;
        }
        KeyCode::Down => {
            if settings {
                app.settings_ui.selected =
                    crate::ui::settings::step_visible_item(app, app.settings_ui.selected, false);
            } else if playlists {
                app.playlists.move_selection(Movement::Down);
            } else if queue {
                app.step_queue_match(true);
            } else if library {
                app.library.move_selection(1);
            } else if let Some(browser) = &mut app.browser {
                browser.move_selection(Movement::Down);
            }
            return;
        }
        KeyCode::PageUp => {
            if settings {
                let page = app.settings_ui.page_size.get().max(1);
                let mut pos = app.settings_ui.selected;
                for _ in 0..page {
                    pos = crate::ui::settings::step_visible_item(app, pos, true);
                }
                app.settings_ui.selected = pos;
            } else if playlists {
                app.playlists.move_selection(Movement::PageUp);
            } else if queue {
                let entries = app.queue.entries();
                let current = entries
                    .iter()
                    .position(|e| Some(e.id) == app.queue.selected())
                    .unwrap_or(0);
                let page = app.queue_ui.page_size.get().max(1);
                let index = Movement::PageUp.apply(current, entries.len(), page);
                if let Some(id) = entries.get(index).map(|e| e.id) {
                    app.queue.select(id);
                }
            } else if library {
                let page = app.library.page_size.get().max(1);
                app.library.move_selection(-(page as isize));
            } else if let Some(browser) = &mut app.browser {
                browser.move_selection(Movement::PageUp);
            }
            return;
        }
        KeyCode::PageDown => {
            if settings {
                let page = app.settings_ui.page_size.get().max(1);
                let mut pos = app.settings_ui.selected;
                for _ in 0..page {
                    pos = crate::ui::settings::step_visible_item(app, pos, false);
                }
                app.settings_ui.selected = pos;
            } else if playlists {
                app.playlists.move_selection(Movement::PageDown);
            } else if queue {
                let entries = app.queue.entries();
                let current = entries
                    .iter()
                    .position(|e| Some(e.id) == app.queue.selected())
                    .unwrap_or(0);
                let page = app.queue_ui.page_size.get().max(1);
                let index = Movement::PageDown.apply(current, entries.len(), page);
                if let Some(id) = entries.get(index).map(|e| e.id) {
                    app.queue.select(id);
                }
            } else if library {
                let page = app.library.page_size.get().max(1);
                app.library.move_selection(page as isize);
            } else if let Some(browser) = &mut app.browser {
                browser.move_selection(Movement::PageDown);
            }
            return;
        }
        KeyCode::F(3) if queue => {
            app.step_queue_match(true);
            return;
        }
        KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if settings {
                app.settings_ui.selected =
                    crate::ui::settings::step_visible_item(app, app.settings_ui.selected, true);
            } else if playlists {
                app.playlists.move_selection(Movement::Up);
            } else if queue {
                app.step_queue_match(false);
            } else if library {
                app.library.move_selection(-1);
            } else if let Some(browser) = &mut app.browser {
                browser.move_selection(Movement::Up);
            }
            return;
        }
        KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if settings {
                app.settings_ui.selected =
                    crate::ui::settings::step_visible_item(app, app.settings_ui.selected, false);
            } else if playlists {
                app.playlists.move_selection(Movement::Down);
            } else if queue {
                app.step_queue_match(true);
            } else if library {
                app.library.move_selection(1);
            } else if let Some(browser) = &mut app.browser {
                browser.move_selection(Movement::Down);
            }
            return;
        }
        KeyCode::Esc if key.kind == KeyEventKind::Press => {
            if settings {
                app.settings_ui.cancel_filter();
            } else if playlists {
                app.playlists.cancel_filter();
            } else if queue {
                app.cancel_queue_search();
            } else if library {
                app.library.cancel_filter();
            } else if let Some(browser) = &mut app.browser {
                browser.cancel_filter();
            }
            return;
        }
        KeyCode::Enter
            if key.kind == KeyEventKind::Press && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            if settings {
                app.settings_ui.commit_filter();
            } else if playlists {
                app.playlists.commit_filter();
            } else if queue {
                app.commit_queue_search();
            } else if library {
                app.library.apply_filter();
                app.play_library_selected();
            } else if let Some(browser) = &mut app.browser {
                browser.commit_filter();
                browser.open();
                if let Some(path) = browser.selected_file.take() {
                    app.append_file(path, true);
                }
            }
            return;
        }
        KeyCode::Enter if key.kind == KeyEventKind::Press => {
            if settings {
                app.settings_ui.commit_filter();
            } else if playlists {
                app.playlists.commit_filter();
            } else if queue {
                app.commit_queue_search();
            } else if library {
                app.library.apply_filter();
            } else if let Some(browser) = &mut app.browser {
                browser.commit_filter();
            }
            return;
        }
        _ => {}
    }

    let mut query = if settings {
        app.settings_ui.query.clone()
    } else if playlists {
        app.playlists.query.clone()
    } else if queue {
        app.queue_ui.query.clone()
    } else if library {
        app.library.query.clone()
    } else if let Some(browser) = &app.browser {
        browser.query.clone()
    } else {
        return;
    };

    let changed = edit_text_key(&mut query, key, 256, None);

    if changed {
        if settings {
            app.settings_ui.set_query(query);
            crate::ui::settings::ensure_valid_selection(app);
        } else if playlists {
            app.playlists.set_query(query);
        } else if queue {
            app.update_queue_search(query);
        } else if library {
            app.library.set_query(query);
        } else if let Some(browser) = &mut app.browser {
            browser.search(query);
        }
    }
}
