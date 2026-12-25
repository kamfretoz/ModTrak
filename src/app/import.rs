use super::{App, Overlay};
use crate::library::import::{Candidate, Dialog, Kind, Phase};

struct ImportBatchOutcome {
    added: usize,
    rejected: usize,
    first_error: Option<String>,
    remaining: Vec<Candidate>,
}

impl App {
    fn append_candidates(
        &mut self,
        candidates: Vec<Candidate>,
        open_single_dir: bool,
    ) -> ImportBatchOutcome {
        let mut outcome = ImportBatchOutcome {
            added: 0,
            rejected: 0,
            first_error: None,
            remaining: Vec::new(),
        };
        let single_directory = open_single_dir
            && candidates.len() == 1
            && matches!(candidates[0].kind, Kind::Directory);
        for candidate in candidates {
            match candidate.kind {
                Kind::File => {
                    if crate::queue::m3u_pls::is_playlist_extension(&candidate.path) {
                        self.open_external_playlist(candidate.path, super::LoadMode::Append);
                        outcome.added += 1;
                    } else if self.append_file(candidate.path, false) {
                        outcome.added += 1;
                    } else {
                        outcome.rejected += 1;
                        outcome
                            .first_error
                            .get_or_insert_with(|| self.message.clone());
                    }
                }
                Kind::Directory if single_directory => {
                    if let Some(browser) = &mut self.browser {
                        browser.navigate(candidate.path);
                    }
                }
                Kind::Directory | Kind::Error(_) => outcome.remaining.push(candidate),
            }
        }
        outcome
    }

    pub fn paste_paths(&mut self, text: String) {
        if text.len() > crate::library::import::MAX_TEXT {
            self.message = "! ERROR paste exceeds 1 MiB".to_owned();
            return;
        }
        self.cancel_import();
        self.overlay = Overlay::Import(Dialog::new(text));
        self.preview_import();
    }

    pub fn cancel_import(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.cancel_import();
        }
        self.overlay = Overlay::None;
    }

    pub fn preview_import(&mut self) {
        let (Some(browser), Overlay::Import(dialog)) = (&mut self.browser, &mut self.overlay)
        else {
            return;
        };
        dialog.candidates.clear();
        dialog.error = None;
        dialog.phase = Phase::Waiting(browser.import_text(dialog.text.clone(), dialog.mode));
    }

    pub fn poll_import(&mut self) -> bool {
        let Some((id, result)) = self
            .browser
            .as_mut()
            .and_then(|browser| browser.import_result.take())
        else {
            return false;
        };
        if self.cli_import == Some(id) {
            self.cli_import = None;
            self.handle_cli_import(result);
        } else if self.folder_import == Some(id) {
            self.folder_import = None;
            self.handle_folder_import(result);
        } else if let Overlay::Import(dialog) = &mut self.overlay {
            if !matches!(dialog.phase, Phase::Waiting(waiting) if waiting == id) {
                return false;
            }
            match result {
                Ok(candidates) => {
                    dialog.candidates = candidates;
                    dialog.selected = 0;
                    dialog.phase = Phase::Preview;
                }
                Err(error) => {
                    dialog.error = Some(error);
                    dialog.phase = Phase::Edit;
                }
            }
        }
        true
    }

    fn handle_cli_import(&mut self, result: Result<Vec<Candidate>, String>) {
        let should_play = self.storage.pending_startup_play;
        self.storage.pending_startup_play = false;
        let prev_len = self.queue.entries().len();
        match result {
            Ok(candidates) => {
                let outcome = self.append_candidates(candidates, true);
                if should_play
                    && outcome.added > 0
                    && let Some(id) = self
                        .queue
                        .entries()
                        .get(prev_len)
                        .or_else(|| self.queue.entries().first())
                        .map(|entry| entry.id)
                {
                    self.play_entry(id);
                }
                if !outcome.remaining.is_empty() {
                    let rem = outcome.remaining.len();
                    self.message = format!(
                        "! ERROR {rem} {} attention; {} added, {} rejected{}; select a directory then l to open",
                        if rem == 1 { "path needs" } else { "paths need" },
                        outcome.added,
                        outcome.rejected,
                        outcome
                            .first_error
                            .as_ref()
                            .map_or(String::new(), |reason| format!(
                                " ({})",
                                reason.trim_start_matches("! ERROR ")
                            )),
                    );
                    let mut dialog = Dialog::new(String::new());
                    dialog.phase = Phase::Preview;
                    dialog.candidates = outcome.remaining;
                    self.overlay = Overlay::Import(dialog);
                } else if let Some(reason) = outcome.first_error {
                    self.message = format!(
                        "! ERROR Added {} file{}; {} rejected: {}",
                        outcome.added,
                        if outcome.added == 1 { "" } else { "s" },
                        outcome.rejected,
                        reason.trim_start_matches("! ERROR "),
                    );
                }
            }
            Err(error) => self.message = format!("! ERROR {error}"),
        }
    }

    fn handle_folder_import(&mut self, result: Result<Vec<Candidate>, String>) {
        match result {
            Ok(candidates) => {
                let outcome = self.append_candidates(candidates, false);
                let s = if outcome.added == 1 { "" } else { "s" };
                self.message = if let Some(reason) = outcome.first_error {
                    format!(
                        "! ERROR Added {} file{s} from folder; {} rejected: {}",
                        outcome.added,
                        outcome.rejected,
                        reason.trim_start_matches("! ERROR "),
                    )
                } else if outcome.added == 0 {
                    "No supported files found in folder".to_owned()
                } else {
                    format!("Added {} file{s} from folder", outcome.added)
                };
            }
            Err(error) => self.message = format!("! ERROR {error}"),
        }
    }

    pub fn confirm_import(&mut self) {
        let Overlay::Import(dialog) = &mut self.overlay else {
            return;
        };
        if !matches!(dialog.phase, Phase::Preview) {
            return;
        }
        let candidates = std::mem::take(&mut dialog.candidates);
        let outcome = self.append_candidates(candidates, false);
        let remaining_count = outcome.remaining.len();
        if outcome.remaining.is_empty() {
            self.overlay = Overlay::None;
        } else if let Overlay::Import(dialog) = &mut self.overlay {
            dialog.candidates = outcome.remaining;
            dialog.selected = 0;
        }
        let s = if outcome.added == 1 { "" } else { "s" };
        let summary = if remaining_count == 0 {
            format!("Added {} file{s}", outcome.added)
        } else {
            format!(
                "Added {} file{s}; {remaining_count} unresolved {}",
                outcome.added,
                if remaining_count == 1 {
                    "entry"
                } else {
                    "entries"
                }
            )
        };
        self.message = if let Some(reason) = outcome.first_error {
            format!(
                "! ERROR {summary}; {} rejected: {}",
                outcome.rejected,
                reason.trim_start_matches("! ERROR ")
            )
        } else {
            summary
        };
    }

    pub fn open_import_directory(&mut self) {
        let Overlay::Import(dialog) = &self.overlay else {
            return;
        };
        let Some(path) = dialog
            .candidates
            .get(dialog.selected)
            .and_then(|candidate| {
                matches!(candidate.kind, Kind::Directory).then(|| candidate.path.clone())
            })
        else {
            return;
        };
        self.cancel_import();
        if let Some(browser) = &mut self.browser {
            browser.navigate(path);
        }
        self.message = "Opening directory in browser".to_owned();
    }
}
