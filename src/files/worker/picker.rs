use std::path::{Path, PathBuf};

use super::{PickerAction, PickerMode, PickerRequest, Reply, load};
use crate::files::picker;

pub(super) struct WorkerPicker {
    process_cwd: PathBuf,
    filter: Option<fn(&Path, bool) -> bool>,
    hidden: bool,
}

impl WorkerPicker {
    pub(super) fn new(process_cwd: PathBuf) -> Self {
        Self {
            process_cwd,
            filter: None,
            hidden: false,
        }
    }

    pub(super) fn execute(&mut self, request: PickerRequest) -> Reply {
        let id = request.id;
        match request.action {
            PickerAction::Start {
                accepted,
                library,
                mode,
            } => {
                self.hidden = false;
                let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
                let music = user_music_dir();
                let base = match mode {
                    PickerMode::SoundFont => [
                        accepted.as_deref().and_then(Path::parent),
                        library.as_deref(),
                        Some(self.process_cwd.as_path()),
                    ]
                    .into_iter()
                    .flatten()
                    .find(|path| path.is_absolute() && path.is_dir())
                    .unwrap_or(self.process_cwd.as_path()),
                    PickerMode::Directory => [
                        library.as_deref(),
                        music.as_deref(),
                        home.as_deref(),
                        Some(self.process_cwd.as_path()),
                    ]
                    .into_iter()
                    .flatten()
                    .find(|path| path.is_absolute() && path.is_dir())
                    .unwrap_or(self.process_cwd.as_path()),
                };
                let filter_fn: fn(&Path, bool) -> bool = match mode {
                    PickerMode::SoundFont => supported_bank,
                    PickerMode::Directory => directories_only,
                };
                self.filter = Some(filter_fn);
                let result = load(base, self.hidden, filter_fn);
                Reply::PickerListing { id, result }
            }
            PickerAction::Navigate(path) => {
                let result = self
                    .filter
                    .ok_or_else(|| std::io::Error::other("picker not open"))
                    .and_then(|keep| load(&path, self.hidden, keep));
                Reply::PickerListing { id, result }
            }
            PickerAction::Home => {
                let result = directories::BaseDirs::new()
                    .map(|dirs| dirs.home_dir().to_path_buf())
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "Home directory unavailable",
                        )
                    })
                    .and_then(|home| {
                        self.filter
                            .ok_or_else(|| std::io::Error::other("picker not open"))
                            .and_then(|keep| load(&home, self.hidden, keep))
                    });
                Reply::PickerListing { id, result }
            }
            PickerAction::SystemDir { current } => {
                let dirs = system_soundfont_dirs();
                let result = if dirs.is_empty() {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "No standard SoundFont folder found",
                    ))
                } else {
                    let cur_canon =
                        std::fs::canonicalize(&current).unwrap_or_else(|_| current.clone());
                    let next_idx = dirs
                        .iter()
                        .position(|dir| {
                            std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone()) == cur_canon
                        })
                        .map_or(0, |idx| (idx + 1) % dirs.len());
                    let target = &dirs[next_idx];
                    self.filter
                        .ok_or_else(|| std::io::Error::other("picker not open"))
                        .and_then(|keep| load(target, self.hidden, keep))
                };
                Reply::PickerListing { id, result }
            }
            PickerAction::MusicDir => {
                let result = user_music_dir()
                    .ok_or_else(|| {
                        std::io::Error::new(std::io::ErrorKind::NotFound, "No Music folder found")
                    })
                    .and_then(|dir| {
                        self.filter
                            .ok_or_else(|| std::io::Error::other("picker not open"))
                            .and_then(|keep| load(&dir, self.hidden, keep))
                    });
                Reply::PickerListing { id, result }
            }
            PickerAction::ToggleHidden { current, hidden } => {
                self.hidden = hidden;
                let result = self
                    .filter
                    .ok_or_else(|| std::io::Error::other("picker not open"))
                    .and_then(|keep| load(&current, self.hidden, keep));
                Reply::PickerListing { id, result }
            }
            PickerAction::Text { text, base } => {
                let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
                Reply::PickerCandidate {
                    id,
                    result: picker::resolve(&text, &base, home.as_deref()),
                }
            }
            PickerAction::Pick { path, base } => Reply::PickerCandidate {
                id,
                result: picker::picked(&path, &base),
            },
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_soundfont_dirs_from(
    home: Option<&Path>,
    data_dir: Option<&Path>,
    data_local_dir: Option<&Path>,
    program_data: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        dirs.push(home.join("Documents").join("SoundFonts"));
    }
    if let Some(data_dir) = data_dir {
        dirs.push(data_dir.join("soundfonts"));
    }
    if let Some(data_local_dir) = data_local_dir {
        dirs.push(data_local_dir.join("soundfonts"));
    }
    let pd = program_data
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    dirs.push(pd.join("soundfonts"));
    dirs.push(PathBuf::from(r"C:\soundfonts"));
    dirs
}

fn system_soundfont_dirs() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let base_dirs = directories::BaseDirs::new();
    if let Some(dirs) = &base_dirs {
        let home = dirs.home_dir();
        candidates.push(home.join(".local/share/soundfonts"));
        candidates.push(home.join(".soundfonts"));
        candidates.push(home.join("SoundFonts"));
        candidates.push(home.join("Music/SoundFonts"));
        #[cfg(target_os = "macos")]
        candidates.push(home.join("Library/Audio/Sounds/Banks"));
    }
    #[cfg(windows)]
    {
        let program_data = std::env::var_os("ProgramData").map(PathBuf::from);
        candidates.extend(windows_soundfont_dirs_from(
            base_dirs.as_ref().map(|d| d.home_dir()),
            base_dirs.as_ref().map(|d| d.data_dir()),
            base_dirs.as_ref().map(|d| d.data_local_dir()),
            program_data.as_deref(),
        ));
    }
    #[cfg(unix)]
    {
        candidates.push(PathBuf::from("/usr/share/sounds/sf2"));
        candidates.push(PathBuf::from("/usr/share/sounds/sf3"));
        candidates.push(PathBuf::from("/usr/share/soundfonts"));
        candidates.push(PathBuf::from("/usr/local/share/soundfonts"));
        candidates.push(PathBuf::from("/usr/local/share/sounds/sf2"));
        candidates.push(PathBuf::from("/usr/local/share/sounds/sf3"));
    }
    #[cfg(target_os = "macos")]
    candidates.push(PathBuf::from("/Library/Audio/Sounds/Banks"));

    let mut out = Vec::new();
    let mut seen = Vec::new();
    for dir in candidates {
        if dir.is_dir() {
            let key = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            if !seen.contains(&key) {
                seen.push(key);
                out.push(dir);
            }
        }
    }
    out
}

fn user_music_dir() -> Option<PathBuf> {
    let audio = directories::UserDirs::new().and_then(|u| u.audio_dir().map(Path::to_path_buf));
    let home_music = directories::BaseDirs::new().map(|d| d.home_dir().join("Music"));
    [audio, home_music]
        .into_iter()
        .flatten()
        .find(|dir| dir.is_dir())
}

fn supported_bank(path: &Path, is_dir: bool) -> bool {
    is_dir
        || path.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("sf2") || ext.eq_ignore_ascii_case("sf3")
                })
}

fn directories_only(_path: &Path, is_dir: bool) -> bool {
    is_dir
}
