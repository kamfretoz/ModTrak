use crate::app::{App, LoadMode, Overlay, PlaylistOp};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

pub(super) fn overlay(app: &mut App, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }
    match &mut app.overlay {
        Overlay::Recovery { settings } => {
            match key.code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    let settings = *settings;
                    app.recover_state(settings);
                }
                KeyCode::Esc | KeyCode::Char('n') => {
                    app.overlay = Overlay::None;
                    app.message = "! ERROR corrupt state retained; changes remain unsaved (reopen with Ctrl+S)".to_owned();
                }
                _ => {}
            }
        }
        Overlay::Overwrite { .. } => match key.code {
            KeyCode::Char('y') | KeyCode::Enter => {
                if let Overlay::Overwrite { name } = std::mem::take(&mut app.overlay) {
                    app.playlist_action(name, PlaylistOp::Save, true);
                }
            }
            KeyCode::Esc | KeyCode::Char('n') => app.overlay = Overlay::None,
            _ => {}
        },
        Overlay::DeletePlaylist { .. } => match key.code {
            KeyCode::Char('y') | KeyCode::Enter => {
                if let Overlay::DeletePlaylist { name } = std::mem::take(&mut app.overlay) {
                    app.delete_playlist(name);
                }
            }
            KeyCode::Esc | KeyCode::Char('n') => app.overlay = Overlay::None,
            _ => {}
        },
        Overlay::Playlist { .. } => {
            if key.code == KeyCode::Esc {
                app.overlay = Overlay::None;
                return;
            }
            if key.code == KeyCode::Enter {
                if let Overlay::Playlist { text, save } = std::mem::take(&mut app.overlay) {
                    if let Err(error) = crate::persistence::validate_playlist_name(&text) {
                        app.message = format!("! ERROR {error}");
                        app.overlay = Overlay::Playlist { text, save };
                    } else {
                        let op = if save {
                            PlaylistOp::Save
                        } else {
                            PlaylistOp::Load(LoadMode::Replace)
                        };
                        app.playlist_action(text, op, false);
                    }
                }
                return;
            }
            if let Overlay::Playlist { text, .. } = &mut app.overlay {
                super::text_edit::edit_text_key_with_cursor(
                    text,
                    &mut app.modal_cursor,
                    key,
                    usize::MAX,
                    Some(100),
                );
            }
        }
        Overlay::RenamePlaylist { .. } => {
            if key.code == KeyCode::Esc {
                app.overlay = Overlay::None;
                return;
            }
            if key.code == KeyCode::Enter {
                if let Overlay::RenamePlaylist { from, text } = std::mem::take(&mut app.overlay) {
                    if let Err(error) = crate::persistence::validate_playlist_name(&text) {
                        app.message = format!("! ERROR {error}");
                        app.overlay = Overlay::RenamePlaylist { from, text };
                    } else if text == from {
                        app.message = "Playlist name unchanged".to_owned();
                    } else {
                        app.rename_playlist(from, text);
                    }
                }
                return;
            }
            if let Overlay::RenamePlaylist { text, .. } = &mut app.overlay {
                super::text_edit::edit_text_key_with_cursor(
                    text,
                    &mut app.modal_cursor,
                    key,
                    usize::MAX,
                    Some(100),
                );
            }
        }
        Overlay::None
        | Overlay::Help { .. }
        | Overlay::Info { .. }
        | Overlay::Seek { .. }
        | Overlay::Bank(_)
        | Overlay::Export(_)
        | Overlay::Import(_)
        | Overlay::Clear
        | Overlay::OutputRecovery
        | Overlay::Error(_)
        | Overlay::LibrarySources(_)
        | Overlay::Logs(_)
        | Overlay::Bookmarks { .. }
        | Overlay::SettingPicker { .. }
        | Overlay::SettingText { .. }
        | Overlay::Subsongs(_)
        | Overlay::CommandPalette { .. }
        | Overlay::Abx(_)
        | Overlay::Stats => {}
    }
}
