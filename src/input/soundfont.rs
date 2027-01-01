use crate::{
    app::{
        App, Overlay,
        soundfont::{Focus, Phase},
    },
    files::Movement,
};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub(super) fn handle(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    if key.code == KeyCode::F(2) {
        let preview = app.pending_entry.and_then(|id| {
            app.queue
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| entry.path.clone())
        });
        app.cancel_bank();
        app.timeline.preview_path = preview;
        app.open_timeline();
        return;
    }

    let editing_filter = matches!(&app.overlay, Overlay::Bank(dialog) if dialog.focus == Focus::Browse)
        && app
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .is_some_and(|p| p.filter_active);

    if editing_filter {
        match key.code {
            KeyCode::Up => app.move_bank(Movement::Up),
            KeyCode::Down => app.move_bank(Movement::Down),
            KeyCode::PageUp => app.move_bank(Movement::PageUp),
            KeyCode::PageDown => app.move_bank(Movement::PageDown),
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.move_bank(Movement::Up)
            }
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                app.move_bank(Movement::Down)
            }
            KeyCode::Enter => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
            }
            KeyCode::Esc => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.cancel_filter();
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                    picker.commit_filter();
                }
                if let Overlay::Bank(dialog) = &mut app.overlay {
                    dialog.focus = Focus::Path;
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

    if key.code == KeyCode::Esc {
        let has_browse_filter = matches!(&app.overlay, Overlay::Bank(dialog) if dialog.focus == Focus::Browse)
            && app
                .browser
                .as_ref()
                .and_then(|b| b.picker.as_ref())
                .is_some_and(|p| !p.query.is_empty());
        if has_browse_filter {
            if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                picker.clear_filter();
            }
        } else {
            app.cancel_bank();
        }
        return;
    }

    let Some((focus, kind)) = (match &app.overlay {
        Overlay::Bank(dialog) => Some((dialog.focus, dialog.kind)),
        _ => None,
    }) else {
        return;
    };

    if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
        if let Overlay::Bank(dialog) = &mut app.overlay {
            dialog.focus = match dialog.focus {
                Focus::Browse => Focus::Path,
                Focus::Path => Focus::Browse,
            };
        }
        return;
    }

    match focus {
        Focus::Browse => {
            let vim = app.vim_keys();
            let no_mods = super::is_plain_text_char(key.modifiers);
            match key.code {
                KeyCode::Enter | KeyCode::Right => app.submit_bank_browse(),
                KeyCode::Char('l') if vim && no_mods => app.submit_bank_browse(),
                KeyCode::Char(' ') if no_mods && kind.spec().picks_dirs() => {
                    app.submit_bank_current_dir();
                }
                KeyCode::Char('+' | '=') if kind.spec().stackable => {
                    if let Some(entry) = app
                        .browser
                        .as_ref()
                        .and_then(|b| b.picker.as_ref())
                        .and_then(|p| p.selected())
                        .filter(|e| !e.directory)
                        .map(|e| e.path.clone())
                        && !app.extra_banks.contains(&entry)
                        && app.extra_banks.len() < 4
                    {
                        app.extra_banks.push(entry);
                        if let Some(c) = &app.controller {
                            c.set_extra_banks(app.extra_banks.clone());
                        }
                        app.commit_state();
                    }
                }
                KeyCode::Char('-') if kind.spec().stackable => {
                    if !app.extra_banks.is_empty() {
                        app.extra_banks.clear();
                        if let Some(c) = &app.controller {
                            c.set_extra_banks(Vec::new());
                        }
                        app.commit_state();
                    }
                }
                KeyCode::Char('/') if no_mods => {
                    if let Some(picker) = app.browser.as_mut().and_then(|b| b.picker.as_mut()) {
                        picker.start_filter();
                    }
                }
                KeyCode::Backspace | KeyCode::Left => {
                    app.bank_validation = None;
                    if let Overlay::Bank(dialog) = &mut app.overlay {
                        dialog.phase = Phase::Idle;
                    }
                    if let Some(browser) = &mut app.browser {
                        browser.picker_parent();
                    }
                }
                KeyCode::Char('h') if vim && no_mods => {
                    app.bank_validation = None;
                    if let Overlay::Bank(dialog) = &mut app.overlay {
                        dialog.phase = Phase::Idle;
                    }
                    if let Some(browser) = &mut app.browser {
                        browser.picker_parent();
                    }
                }
                KeyCode::Char('~') => {
                    app.bank_validation = None;
                    if let Overlay::Bank(dialog) = &mut app.overlay {
                        dialog.phase = Phase::Idle;
                    }
                    if let Some(browser) = &mut app.browser {
                        browser.picker_home();
                    }
                }
                KeyCode::Char('s') if no_mods && kind.spec().system_dirs => {
                    app.bank_validation = None;
                    if let Overlay::Bank(dialog) = &mut app.overlay {
                        dialog.phase = Phase::Idle;
                    }
                    if let Some(browser) = &mut app.browser {
                        browser.picker_system_dir();
                    }
                }
                #[cfg(windows)]
                KeyCode::Char('d') if no_mods => {
                    app.bank_validation = None;
                    if let Overlay::Bank(dialog) = &mut app.overlay {
                        dialog.phase = Phase::Idle;
                    }
                    if let Some(browser) = &mut app.browser {
                        browser.picker_navigate(std::path::PathBuf::new());
                    }
                }
                KeyCode::Up => app.move_bank(Movement::Up),
                KeyCode::Char('k') if vim => app.move_bank(Movement::Up),
                KeyCode::Down => app.move_bank(Movement::Down),
                KeyCode::Char('j') if vim => app.move_bank(Movement::Down),
                KeyCode::Home => app.move_bank(Movement::First),
                KeyCode::End => app.move_bank(Movement::Last),
                KeyCode::Char('G') if vim => app.move_bank(Movement::Last),
                KeyCode::PageUp => app.move_bank(Movement::PageUp),
                KeyCode::PageDown => app.move_bank(Movement::PageDown),
                KeyCode::Char('u') if vim && key.modifiers.contains(KeyModifiers::CONTROL) => {
                    app.move_bank(Movement::PageUp);
                }
                KeyCode::Char('d') if vim && key.modifiers.contains(KeyModifiers::CONTROL) => {
                    app.move_bank(Movement::PageDown);
                }
                _ => {}
            }
        }
        Focus::Path => match key.code {
            KeyCode::Enter => app.submit_bank_text(),
            _ => {
                if let Overlay::Bank(dialog) = &mut app.overlay
                    && super::text_edit::edit_text_key_with_cursor(
                        &mut dialog.text,
                        &mut app.modal_cursor,
                        key,
                        4096,
                        None,
                    )
                {
                    dialog.phase = Phase::Idle;
                    app.bank_validation = None;
                }
            }
        },
    }
}
