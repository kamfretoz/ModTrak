use crate::{
    app::{ActiveTab, App, Overlay},
    persistence::{self, LoadedQueue, NativePath, PlaylistListing, Settings, StartupTabChoice},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadMode {
    Replace,
    Append,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistOp {
    Save,
    Load(LoadMode),
}

#[derive(Default)]
pub struct Storage {
    pub settings: Settings,
    pub revision: u64,
    pub saved: u64,
    pub ready: bool,
    pub blocked_settings: bool,
    pub blocked_session: bool,
    pub pending_playlist: Option<(u64, String, PlaylistOp, u64)>,
    pub named_write_error: Option<(String, String)>,
    pub restore_bank_pending: bool,
    pub cli_paths: Vec<std::path::PathBuf>,
    pub startup_options: crate::cli::StartupOptions,
    pub pending_startup_play: bool,
    pub pending_subsong: Option<usize>,
    pub track_user_data: std::collections::HashMap<std::path::PathBuf, (bool, u64)>,
    last_committed_settings: Option<Settings>,
    last_committed_queue_ver: u64,
    next_request: u64,
}

impl App {
    pub fn current_settings(&self) -> Settings {
        let mut settings = self.storage.settings.clone();
        if let Some(controller) = &self.controller {
            settings.volume = self
                .sleep_timer
                .preserved_gain()
                .unwrap_or_else(|| controller.gain());
            settings.muted = controller.muted();
        }
        settings.repeat = self.queue.repeat().into();
        settings.shuffle = self.queue.shuffle();
        if self.track_override_active {
            let base = &self.global_baseline;
            settings.soundfont = base.bank.as_deref().map(NativePath::from_path);
            settings.extra_banks = self
                .extra_banks
                .iter()
                .map(|p| NativePath::from_path(p))
                .collect();
            settings.tracker_engine = base.tracker_engine;
            settings.midi_engine = base.midi_engine;
            settings.opl_bank = base.opl_bank;
            settings.midi_loop_policy = base.midi_loop_policy;
            settings.tracker_dsp = base.tracker_dsp.clone();
            settings.master_dsp = base.master_dsp.clone();
        } else {
            if let Some(bank) = &self.bank {
                settings.soundfont = Some(NativePath::from_path(bank));
            }
            settings.extra_banks = self
                .extra_banks
                .iter()
                .map(|p| NativePath::from_path(p))
                .collect();
            settings.tracker_engine = self.tracker_engine;
            settings.midi_engine = self.midi_engine;
            settings.opl_bank = self.opl_bank;
        settings.custom_opl_bank = self.custom_opl_bank.as_deref().map(NativePath::from_path);
            settings.midi_loop_policy = self.midi_loop_policy;
            settings.tracker_dsp = self.tracker_dsp.clone();
            settings.master_dsp = self.master_dsp.clone();
        }
        settings.visual = self.visual.into();
        settings.visual_cycle = self.visual_cycle;
        settings.visual_cycle_order = self.visual_cycle_order;
        settings.hidden_visuals = self
            .hidden_visuals
            .iter()
            .copied()
            .map(Into::into)
            .collect();
        settings.dash_panes = self.dash_panes;
        settings.theme = self.theme;
        settings.custom_theme = self.custom_theme.clone();
        settings.theme_overrides = self.theme_overrides.clone();
        settings.transparent_bg = self.transparent_bg;
        settings.reduced_motion = self.visual_state.reduced_motion;
        settings.ascii_mode = self.ascii_mode;
        settings.safe_glyphs = self.safe_glyphs;
        settings.graphics = self.graphics;
        settings.graphics_quality = self.graphics_quality;
        settings.visual_deck = self.visual_deck;
        settings.deck_center_mode = match self.deck_center_mode {
            crate::ui::fx::DeckCenterMode::Spectrum => {
                crate::persistence::DeckCenterChoice::Spectrum
            }
            crate::ui::fx::DeckCenterMode::Instruments => {
                crate::persistence::DeckCenterChoice::Instruments
            }
            crate::ui::fx::DeckCenterMode::PianoRoll => {
                crate::persistence::DeckCenterChoice::PianoRoll
            }
            crate::ui::fx::DeckCenterMode::Clock => crate::persistence::DeckCenterChoice::Clock,
            crate::ui::fx::DeckCenterMode::Off => crate::persistence::DeckCenterChoice::Off,
        };
        settings.deck_scope_mode = self.deck_scope_mode;
        settings.tracker_layout = match self.timeline.state.layout {
            crate::ui::timeline::TrackerLayout::Compact => {
                crate::persistence::TrackerLayoutChoice::Compact
            }
            crate::ui::timeline::TrackerLayout::Standard => {
                crate::persistence::TrackerLayoutChoice::Standard
            }
            crate::ui::timeline::TrackerLayout::Detailed => {
                crate::persistence::TrackerLayoutChoice::Detailed
            }
        };
        settings.pattern_hex_rows = self.pattern_hex_rows;
        settings.pattern_rows_per_beat = self.pattern_rows_per_beat;
        settings.pattern_rows_per_bar = self.pattern_rows_per_bar;
        settings.deck_panel_policy = self.deck_panel_policy;
        settings.info_panel = self.info_panel;
        settings.split_view = self.split_view;
        settings.show_hidden = self.browser.as_ref().is_some_and(|b| b.hidden);
        settings.scrolloff = self.scrolloff;
        settings.mouse_enabled = self.mouse_enabled;
        settings.keymap_mode = self.keymap_mode;
        settings.keybindings = self.keybindings.clone();
        settings.midi_cc_bindings = self.midi_cc_bindings.clone();
        settings.discord_rpc_enabled = self.discord_rpc_enabled;
        settings.discord_client_id = self.discord_client_id.clone();
        settings.scrobble_enabled = self.scrobble_enabled;
        settings.listenbrainz_token = self.listenbrainz_token.clone();
        settings.startup_tab = self.startup_tab;
        settings.transport_size = self.transport_size;
        settings.ui_density = self.ui_density;
        settings.buffer_frames = self.buffer_frames;
        settings.output_device = self.output_device.clone();
        settings.midi_out_port = self.midi_out_port.clone();
        settings.midi_in_port = self.midi_in_port.clone();
        settings.format_profiles = self.format_profiles.clone();
        settings.library_sources = self.library_sources.clone();
        settings.sid_silence_timeout_secs = self.sid_silence_timeout_secs;
        settings.chip_dsp = self.chip_dsp;
        settings.hvsc_root = self.hvsc_root.as_deref().map(NativePath::from_path);
        settings.library_show_filenames = self.library.show_filenames;
        settings.skip_short_subsongs = self.skip_short_subsongs;
        settings.allow_queue_duplicates = self.allow_queue_duplicates;
        settings.mpris_enabled = self.mpris_enabled;
        settings.desktop_alerts = self.desktop_alerts;
        settings.pause_when_unfocused = self.pause_when_unfocused;
        settings.show_logo = self.show_logo;
        if let Some(browser) = &self.browser {
            settings.last_directory = Some(NativePath::from_path(&browser.cwd));
        }
        let opts = &self.storage.startup_options;
        if opts.volume.is_some() {
            settings.volume = self.storage.settings.volume;
        }
        if opts.mute {
            settings.muted = self.storage.settings.muted;
        }
        if opts.repeat.is_some() {
            settings.repeat = self.storage.settings.repeat;
        }
        if opts.shuffle.is_some() {
            settings.shuffle = self.storage.settings.shuffle;
        }
        if opts.soundfont.is_some() {
            settings.soundfont = self.storage.settings.soundfont.clone();
        }
        if opts.visual.is_some() {
            settings.visual = self.storage.settings.visual;
        }
        if opts.theme.is_some() {
            settings.theme = self.storage.settings.theme;
        }
        if opts.graphics.is_some() {
            settings.graphics = self.storage.settings.graphics;
        }
        if opts.reduced_motion {
            settings.reduced_motion = self.storage.settings.reduced_motion;
        }
        if opts.ascii {
            settings.ascii_mode = self.storage.settings.ascii_mode;
        }
        if opts.safe_glyphs {
            settings.safe_glyphs = self.storage.settings.safe_glyphs;
        }
        if opts.no_mouse {
            settings.mouse_enabled = self.storage.settings.mouse_enabled;
        }
        if opts.no_mpris {
            settings.mpris_enabled = self.storage.settings.mpris_enabled;
        }
        if opts.buffer_frames.is_some() {
            settings.buffer_frames = self.storage.settings.buffer_frames;
        }
        if opts.device.is_some() {
            settings.output_device = self.storage.settings.output_device.clone();
        }
        if opts.tracker_engine.is_some() {
            settings.tracker_engine = self.storage.settings.tracker_engine;
        }
        if opts.midi_engine.is_some() {
            settings.midi_engine = self.storage.settings.midi_engine;
        }
        if opts.midi_out.is_some() {
            settings.midi_out_port = self.storage.settings.midi_out_port.clone();
        }
        if opts.midi_in.is_some() {
            settings.midi_in_port = self.storage.settings.midi_in_port.clone();
        }
        if opts.opl_bank.is_some() {
            settings.opl_bank = self.storage.settings.opl_bank;
        }
        settings
    }

    pub fn apply_startup_options(&mut self, options: crate::cli::StartupOptions) {
        self.storage.cli_paths = options.paths.clone();
        self.storage.pending_startup_play = options.play;
        self.storage.pending_subsong = options.subsong;
        self.storage.startup_options = options;
        self.apply_cli_session_overrides();
    }

    pub fn apply_cli_audio_overrides(&mut self) {
        if let Some(volume) = self.storage.startup_options.volume
            && let Some(controller) = &mut self.controller
        {
            controller.set_gain(volume);
        }
        if self.storage.startup_options.mute
            && let Some(controller) = &mut self.controller
        {
            controller.set_muted(true);
        }
        if let Some(bank) = self.storage.startup_options.soundfont.clone()
            && let Some(controller) = &self.controller
        {
            self.bank_request_id = self.bank_request_id.wrapping_add(1);
            let id = self.bank_request_id;
            if controller.validate_bank(id, bank.clone()) {
                self.bank_validation = Some((id, bank));
                self.storage.restore_bank_pending = true;
            }
        }
    }

    fn apply_cli_session_overrides(&mut self) {
        let buffer_frames = self.storage.startup_options.buffer_frames;
        let device = self.storage.startup_options.device.clone();
        let no_mpris = self.storage.startup_options.no_mpris;
        let no_mouse = self.storage.startup_options.no_mouse;
        let tracker_engine = self.storage.startup_options.tracker_engine;
        let midi_engine = self.storage.startup_options.midi_engine;
        let midi_out = self.storage.startup_options.midi_out.clone();
        let midi_in = self.storage.startup_options.midi_in.clone();
        let opl_bank = self.storage.startup_options.opl_bank;
        let ascii = self.storage.startup_options.ascii;
        let safe_glyphs = self.storage.startup_options.safe_glyphs;
        let reduced_motion = self.storage.startup_options.reduced_motion;
        let theme = self.storage.startup_options.theme;
        let graphics = self.storage.startup_options.graphics;
        let visual = self.storage.startup_options.visual;
        let tab = self.storage.startup_options.tab;
        let repeat = self.storage.startup_options.repeat;
        let shuffle = self.storage.startup_options.shuffle;
        let volume = self.storage.startup_options.volume;
        let mute = self.storage.startup_options.mute;

        if let Some(frames) = buffer_frames {
            self.buffer_frames = Some(frames);
        }
        if let Some(name) = device {
            let trimmed = name.trim();
            self.output_device = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if let Some(engine) = tracker_engine {
            self.tracker_engine = engine;
        }
        if let Some(engine) = midi_engine {
            self.midi_engine = engine;
        }
        if let Some(port) = midi_out {
            let trimmed = port.trim();
            self.midi_out_port = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if let Some(port) = midi_in {
            let trimmed = port.trim();
            self.midi_in_port = (!trimmed.is_empty()).then(|| trimmed.to_owned());
            self.reconnect_midi_input();
        }
        if let Some(bank) = opl_bank {
            let max_bank = crate::audio::registry::opl_bank_count();
            self.opl_bank = if max_bank > 0 {
                bank.min(max_bank - 1)
            } else {
                0
            };
        }
        if no_mpris {
            self.mpris_enabled = false;
        }
        if no_mouse {
            self.mouse_enabled = false;
        }
        if ascii {
            self.ascii_mode = true;
            self.visual_state.ascii = true;
        }
        if safe_glyphs {
            self.safe_glyphs = true;
            self.visual_state.safe_glyphs = true;
        }
        if reduced_motion {
            self.visual_state.reduced_motion = true;
        }
        if let Some(theme) = theme {
            self.theme = theme;
        }
        if let Some(graphics) = graphics {
            self.graphics = graphics;
        }
        if let Some(visual) = visual {
            self.set_visual(visual);
        }
        if let Some(tab) = tab {
            self.set_tab(tab);
        }
        if let Some(repeat) = repeat {
            self.queue.set_repeat(repeat);
        }
        if let Some(shuffle) = shuffle {
            self.queue.set_shuffle(shuffle);
        }
        if let Some(volume) = volume
            && let Some(controller) = &mut self.controller
        {
            controller.set_gain(volume);
        }
        if mute && let Some(controller) = &mut self.controller {
            controller.set_muted(true);
        }
    }

    fn apply_settings(&mut self, settings: &Settings, preserve_ascii: bool) {
        self.theme = settings.theme;
        self.custom_theme = settings.custom_theme.clone();
        self.theme_overrides = settings.theme_overrides.clone();
        self.apply_custom_theme();
        self.transparent_bg = settings.transparent_bg;
        self.ascii_mode = if preserve_ascii {
            self.ascii_mode | settings.ascii_mode
        } else {
            settings.ascii_mode
        };
        self.visual_state.ascii = self.ascii_mode;
        self.safe_glyphs = if preserve_ascii {
            self.safe_glyphs | settings.safe_glyphs
        } else {
            settings.safe_glyphs
        };
        self.visual_state.safe_glyphs = self.safe_glyphs;
        self.graphics = settings.graphics;
        self.graphics_quality = settings.graphics_quality;
        self.hidden_visuals = settings
            .hidden_visuals
            .iter()
            .copied()
            .map(Into::into)
            .collect();
        if !self.is_visual_enabled(self.visual)
            && let Some(first) = self.enabled_visuals().first().copied()
        {
            self.set_visual(first);
        }
        self.visual_state.reduced_motion = settings.reduced_motion;
        self.visual_deck = settings.visual_deck;
        self.visual_cycle = settings.visual_cycle;
        self.visual_cycle_order = settings.visual_cycle_order;
        self.dash_panes = settings.dash_panes;
        self.deck_center_mode = match settings.deck_center_mode {
            crate::persistence::DeckCenterChoice::Spectrum => {
                crate::ui::fx::DeckCenterMode::Spectrum
            }
            crate::persistence::DeckCenterChoice::Instruments => {
                crate::ui::fx::DeckCenterMode::Instruments
            }
            crate::persistence::DeckCenterChoice::PianoRoll => {
                crate::ui::fx::DeckCenterMode::PianoRoll
            }
            crate::persistence::DeckCenterChoice::Clock => crate::ui::fx::DeckCenterMode::Clock,
            crate::persistence::DeckCenterChoice::Off => crate::ui::fx::DeckCenterMode::Off,
        };
        self.deck_scope_mode = settings.deck_scope_mode;
        self.timeline.state.layout = match settings.tracker_layout {
            crate::persistence::TrackerLayoutChoice::Compact => {
                crate::ui::timeline::TrackerLayout::Compact
            }
            crate::persistence::TrackerLayoutChoice::Standard => {
                crate::ui::timeline::TrackerLayout::Standard
            }
            crate::persistence::TrackerLayoutChoice::Detailed => {
                crate::ui::timeline::TrackerLayout::Detailed
            }
        };
        self.pattern_hex_rows = settings.pattern_hex_rows;
        self.pattern_rows_per_beat = settings.pattern_rows_per_beat.clamp(1, 16);
        self.pattern_rows_per_bar = settings
            .pattern_rows_per_bar
            .clamp(self.pattern_rows_per_beat, 64);
        self.deck_panel_policy = settings.deck_panel_policy;
        self.info_panel = settings.info_panel;
        self.split_view = settings.split_view;
        self.scrolloff = settings.scrolloff.min(5);
        self.mouse_enabled = settings.mouse_enabled;
        self.keymap_mode = settings.keymap_mode;
        self.keybindings = settings.keybindings.clone();
        self.midi_cc_bindings = settings.midi_cc_bindings.clone();
        self.discord_rpc_enabled = settings.discord_rpc_enabled;
        self.discord_client_id = settings.discord_client_id.clone();
        self.scrobble_enabled = settings.scrobble_enabled;
        self.listenbrainz_token = settings.listenbrainz_token.clone();
        self.integrations.configure(
            self.discord_rpc_enabled,
            self.discord_client_id.clone(),
            self.scrobble_enabled,
            None,
        );
        self.rebuild_keymap();
        self.startup_tab = settings.startup_tab;
        self.transport_size = settings.transport_size;
        self.ui_density = settings.ui_density;
        self.buffer_frames = settings.buffer_frames;
        self.output_device = settings.output_device.clone();
        self.tracker_engine = settings.tracker_engine;
        self.midi_engine = settings.midi_engine;
        self.midi_out_port = settings.midi_out_port.clone();
        self.midi_in_port = settings.midi_in_port.clone();
        self.reconnect_midi_input();
        self.opl_bank = settings.opl_bank;
        self.custom_opl_bank = settings
            .custom_opl_bank
            .as_ref()
            .and_then(|p| p.on_host(None).ok().flatten());
        self.midi_loop_policy = settings.midi_loop_policy;
        self.tracker_dsp = settings.tracker_dsp.clone();
        self.master_dsp = settings.master_dsp.clone();
        self.chip_dsp = settings.chip_dsp;
        self.format_profiles = settings.format_profiles.clone();
        self.live_mix.dsp = self.tracker_dsp.clone();
        self.live_mix.master_dsp = self.master_dsp.clone();
        self.live_mix.chip_dsp = self.chip_dsp;
        self.live_mix.midi_loop_policy = self.midi_loop_policy;
        self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
        self.sync_live_mix();
        self.library_sources = settings.library_sources.clone();
        self.sid_silence_timeout_secs = settings.sid_silence_timeout_secs;
        self.hvsc_root = settings
            .hvsc_root
            .as_ref()
            .and_then(|p| p.on_host(None).ok().flatten());
        crate::audio::chip::set_hvsc_root(self.hvsc_root.clone());
        self.library.show_filenames = settings.library_show_filenames;
        self.skip_short_subsongs = settings.skip_short_subsongs;
        self.allow_queue_duplicates = settings.allow_queue_duplicates;
        self.mpris_enabled = settings.mpris_enabled;
        self.desktop_alerts = settings.desktop_alerts;
        self.pause_when_unfocused |= settings.pause_when_unfocused;
        self.show_logo = settings.show_logo;
        self.set_visual(settings.visual.into());
        self.queue.set_repeat(settings.repeat.into());
        self.queue.set_shuffle(settings.shuffle);
        self.global_baseline = self.capture_synth_dsp_baseline();
        if let Some(controller) = &mut self.controller {
            controller.set_gain(settings.volume);
            controller.set_muted(settings.muted);
        }
    }

    pub fn reset_settings(&mut self) {
        self.settings_ui.prev_settings = Some(self.current_settings());
        let defaults = Settings::default();
        self.apply_settings(&defaults, false);
        if let Some(browser) = &mut self.browser
            && browser.hidden != defaults.show_hidden
        {
            browser.toggle_hidden();
        }
        self.set_notice("Settings reset to defaults (u to undo)");
    }

    pub fn undo_reset_settings(&mut self) -> bool {
        let Some(prev) = self.settings_ui.prev_settings.take() else {
            return false;
        };
        self.apply_settings(&prev, false);
        if let Some(browser) = &mut self.browser
            && browser.hidden != prev.show_hidden
        {
            browser.toggle_hidden();
        }
        self.set_notice("Restored previous settings");
        self.commit_state();
        true
    }

    pub fn commit_state(&mut self) {
        if self.storage.startup_options.no_save
            || !self.storage.ready
            || self.storage.blocked_settings
            || self.storage.blocked_session
            || self.storage.restore_bank_pending
        {
            return;
        }
        let mut settings = self.current_settings();
        let queue_ver = self.queue.version();
        if self.storage.last_committed_settings.as_ref() == Some(&settings)
            && self.storage.last_committed_queue_ver == queue_ver
        {
            return;
        }
        if let Err(error) = settings.validate() {
            self.message = format!("! ERROR state remains unsaved: {error}");
            return;
        }
        self.storage.last_committed_settings = Some(settings.clone());
        self.storage.last_committed_queue_ver = queue_ver;
        self.storage.settings = settings.clone();
        self.storage.revision = self.storage.revision.saturating_add(1);
        if let Some(browser) = &self.browser {
            browser.save(self.storage.revision, settings, self.queue.clone());
        }
    }

    pub fn poll_storage(&mut self) -> bool {
        let Some(browser) = &mut self.browser else {
            return false;
        };
        if let Some((settings, session, track_user_data)) = browser.startup.take() {
            self.storage.track_user_data = track_user_data;
            self.handle_startup(settings, session);
            return true;
        }
        if let Some((revision, result)) = browser.saved.take() {
            match result {
                Ok(()) if revision == self.storage.revision => self.storage.saved = revision,
                Ok(()) => {}
                Err(error) => self.message = format!("! ERROR Could not save state: {error}"),
            }
            return true;
        }
        if let Some((settings, result)) = browser.recovered.take() {
            self.handle_recovered(settings, result);
            return true;
        }
        if let Some((id, result)) = browser.playlist_list.take() {
            self.handle_playlist_list(id, result);
            return true;
        }
        if let Some((_, name, result)) = browser.playlist_deleted.take() {
            self.overlay = Overlay::None;
            match result {
                Ok(()) => {
                    self.set_notice(format!("Deleted playlist {name}"));
                    if self.playlists.selected.as_deref() == Some(name.as_str()) {
                        self.playlists.selected = None;
                    }
                    if self.playlists.active.as_deref() == Some(name.as_str()) {
                        self.playlists.active = None;
                    }
                }
                Err(error) => self.message = format!("! ERROR delete playlist {name}: {error}"),
            }
            return true;
        }
        if let Some((_, from, to, result)) = browser.playlist_renamed.take() {
            self.overlay = Overlay::None;
            match result {
                Ok(()) => {
                    self.set_notice(format!("Renamed playlist {from} to {to}"));
                    if self.playlists.selected.as_deref() == Some(from.as_str()) {
                        self.playlists.selected = Some(to.clone());
                    }
                    if self.playlists.active.as_deref() == Some(from.as_str()) {
                        self.playlists.active = Some(to);
                    }
                }
                Err(error) => self.message = format!("! ERROR rename playlist {from}: {error}"),
            }
            return true;
        }
        if let Some((id, result)) = browser.playlist_result.take() {
            self.handle_playlist_result(id, result);
            return true;
        }
        if let Some((_, dest, result)) = browser.playlist_exported.take() {
            match result {
                Ok(()) => {
                    self.set_notice(format!("Exported playlist to {}", dest.display()));
                    if let Some(browser) = &mut self.browser
                        && dest.parent() == Some(browser.cwd.as_path())
                    {
                        browser.refresh();
                    }
                }
                Err(error) => self.message = format!("! ERROR export playlist: {error}"),
            }
            return true;
        }
        false
    }

    fn handle_startup(
        &mut self,
        settings: Result<Option<Settings>, String>,
        session: Result<Option<LoadedQueue>, String>,
    ) {
        match settings {
            Ok(Some(settings)) => {
                if self.storage.startup_options.soundfont.is_none()
                    && let Some(bank) = settings
                        .soundfont
                        .as_ref()
                        .and_then(|path| path.on_host(None).ok().flatten())
                    && let Some(controller) = &self.controller
                {
                    self.bank_request_id = self.bank_request_id.wrapping_add(1);
                    let id = self.bank_request_id;
                    if controller.validate_bank(id, bank.clone()) {
                        self.bank_validation = Some((id, bank));
                        self.storage.restore_bank_pending = true;
                    }
                }
                self.extra_banks = settings
                    .extra_banks
                    .iter()
                    .filter_map(|p| p.on_host(None).ok().flatten())
                    .collect();
                if let Some(controller) = &self.controller
                    && !self.extra_banks.is_empty()
                {
                    controller.set_extra_banks(self.extra_banks.clone());
                }
                self.apply_settings(&settings, true);
                self.init_library();
                if let Some(browser) = &mut self.browser {
                    browser.hidden = settings.show_hidden;
                }
                if self.storage.startup_options.tab.is_none()
                    && self.storage.cli_paths.is_empty()
                    && self.storage.startup_options.playlist.is_none()
                    && self.active_tab == ActiveTab::Library
                    && settings.startup_tab != StartupTabChoice::Library
                {
                    self.set_tab(settings.startup_tab.into());
                }
                self.storage.settings = settings;
                self.apply_cli_session_overrides();
                if self.storage.startup_options.mini {
                    self.mini_mode = true;
                }
                if self.storage.startup_options.device.is_none()
                    && self.output_device.is_some()
                    && self
                        .controller
                        .as_ref()
                        .is_some_and(|c| c.device_name() != self.output_device.as_deref())
                {
                    let target = self.output_device.clone();
                    self.switch_output_device(target);
                }
                if !self.storage.restore_bank_pending {
                    self.storage.settings.soundfont = None;
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.storage.blocked_settings = true;
                self.message = format!("! ERROR {error}; recovery required");
                self.overlay = Overlay::Recovery { settings: true };
            }
        }
        match session {
            Ok(Some(queue)) => {
                let has_playlist = self.storage.startup_options.playlist.is_some();
                let keep_session =
                    self.storage.cli_paths.is_empty() || self.storage.startup_options.append;
                if (!has_playlist && keep_session)
                    || (has_playlist && self.storage.startup_options.append)
                {
                    self.queue = queue;
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.storage.blocked_session = true;
                self.message = format!("! ERROR {error}; recovery required");
                if !self.storage.blocked_settings {
                    self.overlay = Overlay::Recovery { settings: false };
                }
            }
        }
        self.queue.set_repeat(
            self.storage
                .startup_options
                .repeat
                .unwrap_or_else(|| self.storage.settings.repeat.into()),
        );
        self.queue.set_shuffle(
            self.storage
                .startup_options
                .shuffle
                .unwrap_or(self.storage.settings.shuffle),
        );
        if let Some(path) = self
            .storage
            .settings
            .last_directory
            .as_ref()
            .and_then(|path| path.on_host(None).ok().flatten())
            && let Some(browser) = &mut self.browser
        {
            browser.navigate(path);
        }
        self.storage.ready = true;
        self.library.apply_user_data(&self.storage.track_user_data);
        let paths = std::mem::take(&mut self.storage.cli_paths);
        if !paths.is_empty() {
            let recursive = self.storage.startup_options.recursive;
            self.cli_import = self
                .browser
                .as_mut()
                .map(|browser| browser.import_cli_paths(paths, recursive));
        } else if let Some(name) = self.storage.startup_options.playlist.clone() {
            let mode = if self.storage.startup_options.append {
                LoadMode::Append
            } else {
                LoadMode::Replace
            };
            self.playlist_action(name, PlaylistOp::Load(mode), false);
        } else if self.storage.pending_startup_play {
            self.storage.pending_startup_play = false;
            if let Some(id) = self
                .queue
                .current()
                .or_else(|| self.queue.selected())
                .or_else(|| self.queue.entries().first().map(|e| e.id))
            {
                self.play_entry(id);
            }
        }
        if !self.storage.blocked_settings && !self.storage.blocked_session {
            self.commit_state();
        }
    }

    fn handle_recovered(&mut self, settings: bool, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if settings {
                    self.storage.blocked_settings = false;
                } else {
                    self.storage.blocked_session = false;
                }
                self.overlay = if self.storage.blocked_settings {
                    Overlay::Recovery { settings: true }
                } else if self.storage.blocked_session {
                    Overlay::Recovery { settings: false }
                } else {
                    Overlay::None
                };
                self.storage.last_committed_settings = None;
                self.commit_state();
                self.message = "Corrupt state backed up; saving fresh state...".to_owned();
            }
            Err(error) => self.message = format!("! ERROR recovery failed: {error}"),
        }
    }

    fn handle_playlist_list(&mut self, id: u64, result: Result<PlaylistListing, String>) {
        if id != 0 && id != self.playlists.request_id {
            return;
        }
        self.playlists.loading = false;
        match result {
            Ok(listing) => {
                self.playlists.entries = listing.entries;
                self.playlists.apply_sort();
                self.playlists.truncated = listing.truncated;
                self.playlists.error = None;
                let keep = self.playlists.selected.as_ref().is_some_and(|name| {
                    self.playlists
                        .entries
                        .iter()
                        .any(|entry| &entry.name == name)
                });
                if !keep {
                    self.playlists.selected = self
                        .playlists
                        .entries
                        .first()
                        .map(|entry| entry.name.clone());
                }
            }
            Err(error) => self.playlists.error = Some(error),
        }
    }

    fn handle_playlist_result(
        &mut self,
        id: u64,
        result: Result<Option<LoadedQueue>, persistence::Error>,
    ) {
        if self
            .storage
            .pending_playlist
            .as_ref()
            .is_none_or(|(pending, _, _, _)| *pending != id)
        {
            return;
        }
        let Some((_, name, op, requested_revision)) = self.storage.pending_playlist.take() else {
            return;
        };
        if matches!(op, PlaylistOp::Load(LoadMode::Replace))
            && requested_revision != self.storage.revision
        {
            self.message =
                "! ERROR Playlist load cancelled by newer queue edits; press Ctrl+O to retry"
                    .to_owned();
            return;
        }
        match (op, result) {
            (PlaylistOp::Load(LoadMode::Replace), Ok(Some(queue))) => {
                let action = self.queue.stop();
                self.execute(action, true);
                self.queue = queue;
                self.playlists.active = Some(name.clone());
                self.overlay = Overlay::None;
                self.set_notice(format!("Loaded playlist {name} (stopped)"));
                if self.storage.pending_startup_play {
                    self.storage.pending_startup_play = false;
                    if let Some(id) = self
                        .queue
                        .current()
                        .or_else(|| self.queue.selected())
                        .or_else(|| self.queue.entries().first().map(|e| e.id))
                    {
                        self.play_entry(id);
                    }
                }
                self.commit_state();
            }
            (PlaylistOp::Load(LoadMode::Append), Ok(Some(queue))) => {
                let prev_len = self.queue.entries().len();
                match self.queue.append_from(queue) {
                    Ok(added) => {
                        self.overlay = Overlay::None;
                        self.set_notice(format!("Appended {added} tracks from {name}"));
                        if self.storage.pending_startup_play {
                            self.storage.pending_startup_play = false;
                            if added > 0
                                && let Some(id) = self.queue.entries().get(prev_len).map(|e| e.id)
                            {
                                self.play_entry(id);
                            }
                        }
                        self.commit_state();
                    }
                    Err(error) => self.message = format!("! ERROR append playlist {name}: {error}"),
                }
            }
            (PlaylistOp::Save, Ok(None)) => {
                if self
                    .storage
                    .named_write_error
                    .as_ref()
                    .is_some_and(|(failed, _)| failed == &name)
                {
                    self.storage.named_write_error = None;
                }
                self.playlists.active = Some(name.clone());
                self.overlay = Overlay::None;
                self.set_notice(format!("Saved playlist {name}"));
            }
            (PlaylistOp::Save, Err(persistence::Error::Exists)) => {
                self.overlay = Overlay::Overwrite { name }
            }
            (op, Err(error)) => {
                if matches!(op, PlaylistOp::Save) {
                    self.storage.named_write_error = Some((name.clone(), error.to_string()));
                }
                self.message = format!("! ERROR playlist {name}: {error}");
            }
            (op, Ok(_)) => {
                if matches!(op, PlaylistOp::Save) {
                    self.storage.named_write_error =
                        Some((name, "unexpected playlist response".to_owned()));
                }
                self.message = "! ERROR unexpected playlist response".to_owned();
            }
        }
    }

    pub fn refresh_playlists(&mut self) {
        let Some(browser) = &self.browser else { return };
        self.storage.next_request = self.storage.next_request.saturating_add(1);
        let id = self.storage.next_request;
        self.playlists.request_id = id;
        self.playlists.loading = true;
        self.playlists.error = None;
        browser.playlist_list(id);
    }

    pub fn delete_playlist(&mut self, name: String) {
        let Some(browser) = &self.browser else { return };
        if self
            .storage
            .pending_playlist
            .as_ref()
            .is_some_and(|(_, _, op, _)| matches!(op, PlaylistOp::Save))
        {
            self.message =
                "! ERROR Playlist save in progress; wait a moment before deleting".to_owned();
            return;
        }
        self.storage.next_request = self.storage.next_request.saturating_add(1);
        let id = self.storage.next_request;
        self.playlists.request_id = id;
        browser.playlist_delete(id, name);
        self.message = "Deleting playlist...".to_owned();
    }

    pub fn rename_playlist(&mut self, from: String, to: String) {
        let Some(browser) = &self.browser else { return };
        if self
            .storage
            .pending_playlist
            .as_ref()
            .is_some_and(|(_, _, op, _)| matches!(op, PlaylistOp::Save))
        {
            self.message =
                "! ERROR Playlist save in progress; wait a moment before renaming".to_owned();
            return;
        }
        self.storage.next_request = self.storage.next_request.saturating_add(1);
        let id = self.storage.next_request;
        self.playlists.request_id = id;
        browser.playlist_rename(id, from, to);
        self.message = "Renaming playlist...".to_owned();
    }

    pub fn playlist_action(&mut self, name: String, op: PlaylistOp, overwrite: bool) {
        let Some(browser) = &self.browser else { return };
        if self
            .storage
            .pending_playlist
            .as_ref()
            .is_some_and(|(_, _, pending_op, _)| matches!(pending_op, PlaylistOp::Save))
        {
            self.message = "! ERROR Playlist save in progress; wait a moment".to_owned();
            return;
        }
        let save = matches!(op, PlaylistOp::Save);
        if save
            && self
                .storage
                .named_write_error
                .as_ref()
                .is_some_and(|(failed, _)| failed != &name)
        {
            self.message =
                "! ERROR Retry failed playlist save before saving under another name".to_owned();
            return;
        }
        self.storage.next_request = self.storage.next_request.saturating_add(1);
        let id = self.storage.next_request;
        self.storage.pending_playlist = Some((id, name.clone(), op, self.storage.revision));
        if save {
            self.playlists.request_id = id;
            browser.playlist_save(id, name, self.queue.clone(), overwrite);
        } else {
            browser.playlist_load(id, name);
        }
        self.message = "Playlist operation pending...".to_owned();
    }

    pub fn open_external_playlist(&mut self, path: std::path::PathBuf, mode: LoadMode) {
        let Some(browser) = &self.browser else { return };
        if self
            .storage
            .pending_playlist
            .as_ref()
            .is_some_and(|(_, _, op, _)| matches!(op, PlaylistOp::Save))
        {
            self.message = "! ERROR Playlist save in progress; wait a moment".to_owned();
            return;
        }
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "playlist".to_owned());
        self.storage.next_request = self.storage.next_request.saturating_add(1);
        let id = self.storage.next_request;
        self.storage.pending_playlist =
            Some((id, label, PlaylistOp::Load(mode), self.storage.revision));
        browser.playlist_load_external(id, path);
        self.message = "Loading playlist file...".to_owned();
    }

    pub fn export_selected_playlist(&mut self, name: String) {
        let Some(browser) = &self.browser else { return };
        if let Err(err) = persistence::validate_playlist_name(&name) {
            self.message = format!("! ERROR {err}");
            return;
        }
        let dest = browser.cwd.join(format!("{name}.m3u8"));
        self.storage.next_request = self.storage.next_request.saturating_add(1);
        let id = self.storage.next_request;
        browser.playlist_export_external(
            id,
            name,
            dest,
            crate::queue::m3u_pls::ExternalPlaylistFormat::M3u8,
            true,
        );
        self.message = "Exporting playlist...".to_owned();
    }

    pub fn recover_state(&mut self, settings: bool) {
        if let Some(browser) = &self.browser {
            browser.recover(settings);
        }
        self.message = "Backing up corrupt state...".to_owned();
    }

    pub fn pending_state(&self) -> bool {
        if self.storage.startup_options.no_save {
            return false;
        }
        !self.storage.ready
            || self.storage.blocked_settings
            || self.storage.blocked_session
            || self.storage.saved != self.storage.revision
            || self
                .storage
                .pending_playlist
                .as_ref()
                .is_some_and(|(_, _, op, _)| matches!(op, PlaylistOp::Save))
            || self.storage.named_write_error.is_some()
    }
}
