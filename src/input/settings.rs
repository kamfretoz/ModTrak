use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::{
    app::{App, SettingsFocus},
    persistence::Settings,
    ui::settings::{
        SettingId, ensure_valid_selection, first_visible_item, is_item_visible, last_visible_item,
        setting_at_row, setting_label, step_visible_item,
    },
};

const BUFFER_OPTIONS: &[Option<u32>] = &[None, Some(512), Some(1024), Some(2048), Some(4096)];
const SID_SILENCE_OPTIONS: &[Option<u16>] = &[None, Some(5), Some(10), Some(15), Some(30)];

fn step_page(app: &App, mut pos: usize, up: bool, page: usize) -> usize {
    for _ in 0..page.max(1) {
        pos = step_visible_item(app, pos, up);
    }
    pos
}

pub(super) fn handle(app: &mut App, key: KeyEvent) -> bool {
    if key.kind != KeyEventKind::Press {
        return false;
    }
    let vim = app.vim_keys();
    let filtering = !app.settings_ui.query.is_empty();
    let narrow_cats = app
        .hit_map
        .settings_nav
        .as_ref()
        .is_some_and(|h| !h.narrow_drill && h.list.is_none());

    match key.code {
        KeyCode::Char('/') if super::is_plain_text_char(key.modifiers) => {
            app.settings_ui.start_filter();
            return true;
        }
        KeyCode::Char('u') if super::is_plain_text_char(key.modifiers) => {
            if app.undo_reset_settings() {
                return true;
            }
            return false;
        }
        KeyCode::Tab if !filtering && !narrow_cats => {
            app.settings_ui.focus = match app.settings_ui.focus {
                SettingsFocus::Categories => SettingsFocus::Items,
                SettingsFocus::Items => SettingsFocus::Categories,
            };
            return true;
        }
        KeyCode::BackTab if !filtering && !narrow_cats => {
            app.settings_ui.focus = match app.settings_ui.focus {
                SettingsFocus::Categories => SettingsFocus::Items,
                SettingsFocus::Items => SettingsFocus::Categories,
            };
            return true;
        }
        KeyCode::Char('[') if super::is_plain_text_char(key.modifiers) && !filtering => {
            let next = app.settings_ui.category.step(false);
            app.settings_ui.set_category(next);
            ensure_valid_selection(app);
            return true;
        }
        KeyCode::Char(']') if super::is_plain_text_char(key.modifiers) && !filtering => {
            let next = app.settings_ui.category.step(true);
            app.settings_ui.set_category(next);
            ensure_valid_selection(app);
            return true;
        }
        KeyCode::Left if key.modifiers.contains(KeyModifiers::CONTROL) && !filtering => {
            app.settings_ui.step_subtab(false);
            ensure_valid_selection(app);
            return true;
        }
        KeyCode::Right if key.modifiers.contains(KeyModifiers::CONTROL) && !filtering => {
            app.settings_ui.step_subtab(true);
            ensure_valid_selection(app);
            return true;
        }
        KeyCode::Char('{') if super::is_plain_text_char(key.modifiers) && !filtering => {
            app.settings_ui.step_subtab(false);
            ensure_valid_selection(app);
            return true;
        }
        KeyCode::Char('}') if super::is_plain_text_char(key.modifiers) && !filtering => {
            app.settings_ui.step_subtab(true);
            ensure_valid_selection(app);
            return true;
        }
        KeyCode::F(5) => {
            app.refresh_output_devices();
            app.message = format!(
                "Refreshed {} audio / {} MIDI out / {} MIDI in ports",
                app.available_devices.len(),
                app.midi_out_ports.len(),
                app.midi_in_ports.len()
            );
            return true;
        }
        _ => {}
    }

    // Category rail focus (or narrow category picker)
    if !filtering && (app.settings_ui.focus == SettingsFocus::Categories || narrow_cats) {
        match key.code {
            KeyCode::Up => {
                let next = app.settings_ui.category.step(false);
                app.settings_ui.set_category(next);
                ensure_valid_selection(app);
                return true;
            }
            KeyCode::Char('k') if vim => {
                let next = app.settings_ui.category.step(false);
                app.settings_ui.set_category(next);
                ensure_valid_selection(app);
                return true;
            }
            KeyCode::Down => {
                let next = app.settings_ui.category.step(true);
                app.settings_ui.set_category(next);
                ensure_valid_selection(app);
                return true;
            }
            KeyCode::Char('j') if vim => {
                let next = app.settings_ui.category.step(true);
                app.settings_ui.set_category(next);
                ensure_valid_selection(app);
                return true;
            }
            KeyCode::Home => {
                app.settings_ui
                    .set_category(crate::app::SettingsCategory::ALL[0]);
                ensure_valid_selection(app);
                return true;
            }
            KeyCode::End => {
                if let Some(&last) = crate::app::SettingsCategory::ALL.last() {
                    app.settings_ui.set_category(last);
                    ensure_valid_selection(app);
                }
                return true;
            }
            KeyCode::Char('G') if vim => {
                if let Some(&last) = crate::app::SettingsCategory::ALL.last() {
                    app.settings_ui.set_category(last);
                    ensure_valid_selection(app);
                }
                return true;
            }
            KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') => {
                app.settings_ui.focus = SettingsFocus::Items;
                app.settings_ui.drill_in = true;
                ensure_valid_selection(app);
                return true;
            }
            KeyCode::Char('l') if vim => {
                app.settings_ui.focus = SettingsFocus::Items;
                app.settings_ui.drill_in = true;
                ensure_valid_selection(app);
                return true;
            }
            _ => return false,
        }
    }

    let current = if is_item_visible(app, app.settings_ui.selected) {
        app.settings_ui.selected
    } else {
        first_visible_item(app)
    };
    let page = app.settings_ui.page_size.get().max(1);

    match key.code {
        KeyCode::Up => {
            app.settings_ui.selected = step_visible_item(app, current, true);
            return true;
        }
        KeyCode::Char('k') if vim => {
            app.settings_ui.selected = step_visible_item(app, current, true);
            return true;
        }
        KeyCode::Down => {
            app.settings_ui.selected = step_visible_item(app, current, false);
            return true;
        }
        KeyCode::Char('j') if vim => {
            app.settings_ui.selected = step_visible_item(app, current, false);
            return true;
        }
        KeyCode::Home => {
            app.settings_ui.selected = first_visible_item(app);
            return true;
        }
        KeyCode::End => {
            app.settings_ui.selected = last_visible_item(app);
            return true;
        }
        KeyCode::Char('G') if vim => {
            app.settings_ui.selected = last_visible_item(app);
            return true;
        }
        KeyCode::PageUp => {
            app.settings_ui.selected = step_page(app, current, true, page);
            return true;
        }
        KeyCode::PageDown => {
            app.settings_ui.selected = step_page(app, current, false, page);
            return true;
        }
        KeyCode::Char('u') if vim && key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.settings_ui.selected = step_page(app, current, true, page);
            return true;
        }
        KeyCode::Char('d') if vim && key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.settings_ui.selected = step_page(app, current, false, page);
            return true;
        }
        _ => {}
    }

    let Some(id) = setting_at_row(current) else {
        return false;
    };
    if !is_item_visible(app, current) {
        return false;
    }
    match key.code {
        KeyCode::Backspace => {
            reset_single_setting(app, id);
            ensure_valid_selection(app);
            true
        }
        KeyCode::Left => {
            if !matches!(
                id,
                SettingId::ResetDefaults
                    | SettingId::ClearTrackOverride
                    | SettingId::Soundfont
                    | SettingId::LibraryFolders
                    | SettingId::About
            ) {
                apply_setting(app, id, false);
                ensure_valid_selection(app);
            }
            true
        }
        KeyCode::Char('h') if vim => {
            if !matches!(
                id,
                SettingId::ResetDefaults
                    | SettingId::ClearTrackOverride
                    | SettingId::Soundfont
                    | SettingId::LibraryFolders
                    | SettingId::About
            ) {
                apply_setting(app, id, false);
                ensure_valid_selection(app);
            }
            true
        }
        KeyCode::Right => {
            if !matches!(
                id,
                SettingId::ResetDefaults
                    | SettingId::ClearTrackOverride
                    | SettingId::Soundfont
                    | SettingId::LibraryFolders
                    | SettingId::About
            ) {
                apply_setting(app, id, true);
                ensure_valid_selection(app);
            }
            true
        }
        KeyCode::Char('l') if vim => {
            if !matches!(
                id,
                SettingId::ResetDefaults
                    | SettingId::ClearTrackOverride
                    | SettingId::Soundfont
                    | SettingId::LibraryFolders
                    | SettingId::About
            ) {
                apply_setting(app, id, true);
                ensure_valid_selection(app);
            }
            true
        }
        KeyCode::Enter | KeyCode::Char(' ') => {
            if !open_setting_picker(app, id) {
                apply_setting(app, id, true);
            }
            ensure_valid_selection(app);
            true
        }
        _ => false,
    }
}

pub fn reset_single_setting(app: &mut App, id: SettingId) {
    let d = Settings::default();
    match id {
        SettingId::Theme => {
            app.theme = d.theme;
            app.custom_theme = None;
            app.theme_overrides = None;
            app.apply_custom_theme();
        }
        SettingId::TransparentBg => app.transparent_bg = d.transparent_bg,
        SettingId::UiDensity => app.ui_density = d.ui_density,
        SettingId::TransportSize => app.transport_size = d.transport_size,
        SettingId::AsciiMode => {
            app.ascii_mode = d.ascii_mode;
            app.visual_state.ascii = d.ascii_mode;
            if app.visual == crate::app::Visual::Vfd && !app.vfd_available() {
                app.set_visual(crate::app::Visual::Spectrum);
            }
        }
        SettingId::SafeGlyphs => {
            app.safe_glyphs = d.safe_glyphs;
            app.visual_state.safe_glyphs = d.safe_glyphs;
        }
        SettingId::ReducedMotion => {
            app.visual_state.reduced_motion = d.reduced_motion;
            if d.reduced_motion {
                app.add_highlight = None;
            }
        }
        SettingId::VisualDeck => app.visual_deck = d.visual_deck,
        SettingId::DeckPanel => app.deck_panel_policy = d.deck_panel_policy,
        SettingId::DeckScope => app.deck_scope_mode = d.deck_scope_mode,
        SettingId::ShowLogo => app.show_logo = d.show_logo,
        SettingId::InfoPanel => app.info_panel = d.info_panel,
        SettingId::StartupTab => app.startup_tab = d.startup_tab,
        SettingId::SplitView => app.split_view = d.split_view,
        SettingId::ShowHidden => {
            if let Some(browser) = &mut app.browser
                && browser.hidden != d.show_hidden
            {
                browser.toggle_hidden();
            }
        }
        SettingId::Scrolloff => app.scrolloff = d.scrolloff,
        SettingId::MouseEnabled => app.mouse_enabled = d.mouse_enabled,
        SettingId::KeymapMode => {
            app.keymap_mode = d.keymap_mode;
            app.rebuild_keymap();
        }
        SettingId::Repeat => app.queue.set_repeat(d.repeat.into()),
        SettingId::Shuffle => app.queue.set_shuffle(d.shuffle),
        SettingId::OutputDevice => {
            if app.output_device != d.output_device {
                app.switch_output_device(d.output_device);
                return;
            }
        }
        SettingId::BufferFrames => {
            if app.buffer_frames != d.buffer_frames {
                app.buffer_frames = d.buffer_frames;
                app.message = "Output buffer reset to Auto; press R to reopen audio".to_owned();
                return;
            }
        }
        SettingId::TrackerEngine => {
            if app.tracker_engine != d.tracker_engine {
                app.tracker_engine = d.tracker_engine;
                app.file_info_cache.clear();
                let _ = app.reload_current_for_engine_change(true);
            }
        }
        SettingId::StereoSeparation => {
            app.tracker_dsp.stereo_separation = d.tracker_dsp.stereo_separation;
            app.live_mix.dsp.stereo_separation = d.tracker_dsp.stereo_separation;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::Interpolation => {
            app.tracker_dsp.interpolation = d.tracker_dsp.interpolation;
            app.live_mix.dsp.interpolation = d.tracker_dsp.interpolation;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::DitherMode => {
            app.tracker_dsp.dither = d.tracker_dsp.dither;
            app.live_mix.dsp.dither = d.tracker_dsp.dither;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::AmigaFilter => {
            app.tracker_dsp.amiga_filter = d.tracker_dsp.amiga_filter;
            app.live_mix.dsp.amiga_filter = d.tracker_dsp.amiga_filter;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::LedFilter => {
            app.tracker_dsp.led_filter = d.tracker_dsp.led_filter;
            app.live_mix.dsp.led_filter = d.tracker_dsp.led_filter;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::TimingMode => {
            app.tracker_dsp.timing = d.tracker_dsp.timing;
            app.live_mix.dsp.timing = d.tracker_dsp.timing;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::VolumeRamping => {
            app.tracker_dsp.volume_ramping = d.tracker_dsp.volume_ramping;
            app.live_mix.dsp.volume_ramping = d.tracker_dsp.volume_ramping;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::LoopPolicy => {
            app.tracker_dsp.loop_policy = d.tracker_dsp.loop_policy;
            app.live_mix.dsp.loop_policy = d.tracker_dsp.loop_policy;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::LoopCount => {
            app.tracker_dsp.loop_count = d.tracker_dsp.loop_count;
            app.live_mix.dsp.loop_count = d.tracker_dsp.loop_count;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::FadeoutSecs => {
            app.tracker_dsp.fadeout_secs = d.tracker_dsp.fadeout_secs;
            app.live_mix.dsp.fadeout_secs = d.tracker_dsp.fadeout_secs;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::PatternHexRows => {
            app.pattern_hex_rows = d.pattern_hex_rows;
        }
        SettingId::PatternRowsPerBeat => {
            app.pattern_rows_per_beat = d.pattern_rows_per_beat;
        }
        SettingId::PatternRowsPerBar => {
            app.pattern_rows_per_bar = d.pattern_rows_per_bar;
        }
        SettingId::MidiLoopPolicy => {
            app.midi_loop_policy = d.midi_loop_policy;
            app.sync_loop_live_mix();
        }
        SettingId::SidSilenceTimeout => {
            app.sid_silence_timeout_secs = d.sid_silence_timeout_secs;
        }
        SettingId::SkipShortSubsongs => {
            app.skip_short_subsongs = d.skip_short_subsongs;
        }
        SettingId::SidClock => {
            app.chip_dsp.sid_clock = d.chip_dsp.sid_clock;
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::SidFilter => {
            app.chip_dsp.sid_filter = d.chip_dsp.sid_filter;
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::SnesEchoMute => {
            app.chip_dsp.snes_echo_mute = d.chip_dsp.snes_echo_mute;
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::NesClock => {
            app.chip_dsp.nes_clock = d.chip_dsp.nes_clock;
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::HvscRoot => {
            app.hvsc_root = None;
            crate::audio::chip::set_hvsc_root(None);
            app.message = "Cleared HVSC root".to_owned();
        }
        SettingId::CrossfadeSecs => {
            app.master_dsp.crossfade_secs = d.master_dsp.crossfade_secs;
            sync_master_dsp(app);
        }
        SettingId::AllowQueueDuplicates => {
            app.allow_queue_duplicates = d.allow_queue_duplicates;
        }
        SettingId::LoudnessNorm => {
            app.master_dsp.loudness_norm = d.master_dsp.loudness_norm;
            sync_master_dsp(app);
        }
        SettingId::TargetLufs => {
            app.master_dsp.target_lufs = d.master_dsp.target_lufs;
            sync_master_dsp(app);
        }
        SettingId::MasterEq => {
            app.master_dsp.eq_enabled = d.master_dsp.eq_enabled;
            sync_master_dsp(app);
        }
        SettingId::MasterEqLow => {
            app.master_dsp.eq_low_db = d.master_dsp.eq_low_db;
            sync_master_dsp(app);
        }
        SettingId::MasterEqMid => {
            app.master_dsp.eq_mid_db = d.master_dsp.eq_mid_db;
            sync_master_dsp(app);
        }
        SettingId::MasterEqHigh => {
            app.master_dsp.eq_high_db = d.master_dsp.eq_high_db;
            sync_master_dsp(app);
        }
        SettingId::MasterReverb => {
            app.master_dsp.reverb_mix = d.master_dsp.reverb_mix;
            sync_master_dsp(app);
        }
        SettingId::MasterChorus => {
            app.master_dsp.chorus_mix = d.master_dsp.chorus_mix;
            sync_master_dsp(app);
        }
        SettingId::MasterStereoSwap => {
            app.master_dsp.stereo_swap = d.master_dsp.stereo_swap;
            sync_master_dsp(app);
        }
        SettingId::MasterBs2b => {
            app.master_dsp.bs2b = d.master_dsp.bs2b;
            sync_master_dsp(app);
        }
        SettingId::MasterColorProfile => {
            app.master_dsp.color_profile = d.master_dsp.color_profile;
            sync_master_dsp(app);
        }
        SettingId::MasterVarispeed => {
            app.master_dsp.varispeed = d.master_dsp.varispeed;
            sync_master_dsp(app);
        }
        SettingId::MasterVinylBrake => {
            app.master_dsp.vinyl_brake = d.master_dsp.vinyl_brake;
            sync_master_dsp(app);
        }
        SettingId::MidiEngine => {
            if app.midi_engine != d.midi_engine {
                app.midi_engine = d.midi_engine;
                let _ = app.reload_current_for_engine_change(false);
            }
        }
        SettingId::MidiOutPort => {
            if app.midi_out_port != d.midi_out_port {
                app.midi_out_port = d.midi_out_port;
                let _ = app.reload_current_for_engine_change(false);
            }
        }
        SettingId::MidiInPort => {
            if app.midi_in_port != d.midi_in_port {
                app.midi_in_port = d.midi_in_port;
                app.reconnect_midi_input();
            }
        }
        SettingId::OplBank => {
            if app.opl_bank != d.opl_bank {
                app.opl_bank = d.opl_bank;
                let _ = app.reload_current_for_engine_change(false);
            }
        }
        SettingId::CustomOplBank => {
            if app.custom_opl_bank.take().is_some() {
                let _ = app.reload_current_for_engine_change(false);
                app.message = "Cleared custom OPL bank".to_owned();
            }
            return;
        }
        SettingId::MidiCcBindings => {
            let count = app.midi_cc_bindings.len();
            app.midi_cc_bindings.clear();
            app.message = format!("Cleared {count} MIDI CC binding(s)");
            return;
        }
        SettingId::LibraryFolders => {
            app.message = "Open Library Folders (Enter) to manage folders".to_owned();
            return;
        }
        SettingId::Soundfont => {
            app.bank = None;
            app.storage.settings.soundfont = None;
            app.message = "Cleared SoundFont selection".to_owned();
            return;
        }
        SettingId::MprisEnabled => app.mpris_enabled = d.mpris_enabled,
        SettingId::DiscordRpcEnabled => {
            app.discord_rpc_enabled = d.discord_rpc_enabled;
            app.integrations.configure(
                app.discord_rpc_enabled,
                app.discord_client_id.clone(),
                app.scrobble_enabled,
                None,
            );
        }
        SettingId::DiscordClientId => {
            app.discord_client_id = None;
            app.integrations.configure(
                app.discord_rpc_enabled,
                None,
                app.scrobble_enabled,
                None,
            );
            app.message = "Cleared Discord Client ID".to_owned();
        }
        SettingId::ScrobbleEnabled => {
            app.scrobble_enabled = d.scrobble_enabled;
            app.integrations.configure(
                app.discord_rpc_enabled,
                app.discord_client_id.clone(),
                app.scrobble_enabled,
                None,
            );
        }
        SettingId::ListenBrainzToken => {
            app.listenbrainz_token = None;
            app.message = "Cleared ListenBrainz token".to_owned();
        }
        SettingId::SleepTimer => app.set_timer_preset(crate::app::timer::TimerPreset::Off),
        SettingId::DesktopAlerts => app.desktop_alerts = d.desktop_alerts,
        SettingId::PauseWhenUnfocused => app.pause_when_unfocused = d.pause_when_unfocused,
        SettingId::VisualMode => app.set_visual(d.visual.into()),
        SettingId::VisualTabs => app.hidden_visuals.clear(),
        SettingId::VisualCycle => {
            app.visual_cycle = d.visual_cycle;
            app.visual_cycle_last = None;
        }
        SettingId::VisualCycleOrder => app.visual_cycle_order = d.visual_cycle_order,
        SettingId::DashPane0 => app.dash_panes[0] = d.dash_panes[0],
        SettingId::DashPane1 => app.dash_panes[1] = d.dash_panes[1],
        SettingId::DashPane2 => app.dash_panes[2] = d.dash_panes[2],
        SettingId::DashPane3 => app.dash_panes[3] = d.dash_panes[3],
        SettingId::Graphics => {
            app.graphics = d.graphics;
            if app.visual == crate::app::Visual::Vfd && !app.vfd_available() {
                app.set_visual(crate::app::Visual::Spectrum);
            }
        }
        SettingId::GraphicsQuality => app.graphics_quality = d.graphics_quality,
        SettingId::ClearTrackOverride => {
            app.clear_current_track_override();
            return;
        }
        SettingId::About | SettingId::ResetDefaults => return,
    }
    app.message = format!("Reset {} to default", setting_label(id));
}

pub fn apply_setting(app: &mut App, id: SettingId, forward: bool) {
    match id {
        SettingId::Theme => {
            app.theme = app.theme.step(forward);
            app.custom_theme = None;
            app.apply_custom_theme();
        }
        SettingId::TransparentBg => app.transparent_bg = !app.transparent_bg,
        SettingId::UiDensity => app.ui_density = app.ui_density.step(forward),
        SettingId::TransportSize => app.transport_size = app.transport_size.step(forward),
        SettingId::AsciiMode => {
            app.ascii_mode = !app.ascii_mode;
            app.visual_state.ascii = app.ascii_mode;
            if app.visual == crate::app::Visual::Vfd && !app.vfd_available() {
                app.set_visual(crate::app::Visual::Spectrum);
            }
        }
        SettingId::SafeGlyphs => {
            app.safe_glyphs = !app.safe_glyphs;
            app.visual_state.safe_glyphs = app.safe_glyphs;
        }
        SettingId::ReducedMotion => {
            app.visual_state.reduced_motion = !app.visual_state.reduced_motion;
            if app.visual_state.reduced_motion {
                app.add_highlight = None;
            }
        }
        SettingId::VisualDeck => app.visual_deck = !app.visual_deck,
        SettingId::DeckPanel => {
            app.deck_panel_policy = app.deck_panel_policy.step(forward);
            if matches!(
                app.deck_panel_policy,
                crate::persistence::DeckPanelPolicy::MiniVisualizer
                    | crate::persistence::DeckPanelPolicy::Auto
            ) && app.deck_center_mode == crate::ui::fx::DeckCenterMode::Off
            {
                app.deck_center_mode = crate::ui::fx::DeckCenterMode::Spectrum;
            }
        }
        SettingId::DeckScope => app.deck_scope_mode = app.deck_scope_mode.step(forward),
        SettingId::ShowLogo => app.show_logo = !app.show_logo,
        SettingId::InfoPanel => app.info_panel = !app.info_panel,
        SettingId::StartupTab => app.startup_tab = app.startup_tab.step(forward),
        SettingId::SplitView => app.split_view = !app.split_view,
        SettingId::ShowHidden => {
            if let Some(browser) = &mut app.browser {
                browser.toggle_hidden();
            }
        }
        SettingId::Scrolloff => {
            app.scrolloff = if forward {
                (app.scrolloff + 1).min(5)
            } else {
                app.scrolloff.saturating_sub(1)
            };
        }
        SettingId::MouseEnabled => app.mouse_enabled = !app.mouse_enabled,
        SettingId::KeymapMode => {
            app.keymap_mode = app.keymap_mode.step();
            app.rebuild_keymap();
        }
        SettingId::Repeat => app.queue.step_repeat(forward),
        SettingId::Shuffle => app.queue.toggle_shuffle(),
        SettingId::MprisEnabled => app.mpris_enabled = !app.mpris_enabled,
        SettingId::DiscordRpcEnabled => {
            app.discord_rpc_enabled = !app.discord_rpc_enabled;
            app.integrations.configure(
                app.discord_rpc_enabled,
                app.discord_client_id.clone(),
                app.scrobble_enabled,
                None,
            );
        }
        SettingId::DiscordClientId => {
            let text = app.discord_client_id.clone().unwrap_or_default();
            app.modal_cursor = text.len();
            app.overlay = crate::app::Overlay::SettingText {
                setting: SettingId::DiscordClientId,
                text,
                masked: false,
            };
        }
        SettingId::ScrobbleEnabled => {
            app.scrobble_enabled = !app.scrobble_enabled;
            app.integrations.configure(
                app.discord_rpc_enabled,
                app.discord_client_id.clone(),
                app.scrobble_enabled,
                None,
            );
        }
        SettingId::ListenBrainzToken => {
            app.modal_cursor = 0;
            app.overlay = crate::app::Overlay::SettingText {
                setting: SettingId::ListenBrainzToken,
                text: String::new(),
                masked: true,
            };
        }
        SettingId::SleepTimer => app.step_timer_preset(forward),
        SettingId::DesktopAlerts => app.desktop_alerts = !app.desktop_alerts,
        SettingId::PauseWhenUnfocused => app.pause_when_unfocused = !app.pause_when_unfocused,
        SettingId::OutputDevice => {
            app.refresh_output_devices();
            let mut options: Vec<Option<String>> =
                Vec::with_capacity(app.available_devices.len() + 1);
            options.push(None);
            for dev in &app.available_devices {
                options.push(Some(dev.clone()));
            }
            let idx = options
                .iter()
                .position(|opt| opt == &app.output_device)
                .unwrap_or(0);
            let next = if forward {
                (idx + 1) % options.len()
            } else {
                (idx + options.len() - 1) % options.len()
            };
            app.switch_output_device(options[next].clone());
        }
        SettingId::BufferFrames => {
            let idx = BUFFER_OPTIONS
                .iter()
                .position(|&v| v == app.buffer_frames)
                .unwrap_or(0);
            let next = if forward {
                (idx + 1) % BUFFER_OPTIONS.len()
            } else {
                (idx + BUFFER_OPTIONS.len() - 1) % BUFFER_OPTIONS.len()
            };
            app.buffer_frames = BUFFER_OPTIONS[next];
            app.message = "Output buffer updated; press R to reopen audio".to_owned();
        }
        SettingId::LibraryFolders => app.open_library_sources(),
        SettingId::Soundfont => app.open_bank(),
        SettingId::TrackerEngine => {
            let engines = crate::audio::registry::available_tracker_engines();
            if !engines.is_empty() {
                let idx = engines
                    .iter()
                    .position(|&e| e == app.tracker_engine)
                    .unwrap_or(0);
                let next = if forward {
                    (idx + 1) % engines.len()
                } else {
                    (idx + engines.len() - 1) % engines.len()
                };
                app.tracker_engine = engines[next];
                app.file_info_cache.clear();
                if !app.reload_current_for_engine_change(true) {
                    app.message = format!("Tracker engine: {}", app.tracker_engine.label());
                }
            }
        }
        SettingId::StereoSeparation => {
            let cur = app.tracker_dsp.stereo_separation;
            let next = if forward {
                (cur + 10).min(200)
            } else {
                cur.saturating_sub(10)
            };
            app.tracker_dsp.stereo_separation = next;
            app.live_mix.dsp.stereo_separation = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::Interpolation => {
            let next = app.tracker_dsp.interpolation.step(forward);
            app.tracker_dsp.interpolation = next;
            app.live_mix.dsp.interpolation = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::DitherMode => {
            let next = app.tracker_dsp.dither.step(forward);
            app.tracker_dsp.dither = next;
            app.live_mix.dsp.dither = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::AmigaFilter => {
            let next = app.tracker_dsp.amiga_filter.step(forward);
            app.tracker_dsp.amiga_filter = next;
            app.live_mix.dsp.amiga_filter = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::LedFilter => {
            let next = app.tracker_dsp.led_filter.step(forward);
            app.tracker_dsp.led_filter = next;
            app.live_mix.dsp.led_filter = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::TimingMode => {
            let next = app.tracker_dsp.timing.step(forward);
            app.tracker_dsp.timing = next;
            app.live_mix.dsp.timing = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::VolumeRamping => {
            let cur = app.tracker_dsp.volume_ramping;
            let next = if forward {
                (cur + 1).min(10)
            } else {
                (cur - 1).max(-1)
            };
            app.tracker_dsp.volume_ramping = next;
            app.live_mix.dsp.volume_ramping = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::LoopPolicy => {
            let next = app.tracker_dsp.loop_policy.step(forward);
            app.tracker_dsp.loop_policy = next;
            app.live_mix.dsp.loop_policy = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::LoopCount => {
            let cur = app.tracker_dsp.loop_count;
            let next = if forward {
                (cur + 1).min(10)
            } else {
                cur.saturating_sub(1).max(1)
            };
            app.tracker_dsp.loop_count = next;
            app.live_mix.dsp.loop_count = next;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::FadeoutSecs => {
            let cur = (app.tracker_dsp.fadeout_secs * 2.0).round() as i32;
            let next = if forward {
                (cur + 1).min(30)
            } else {
                (cur - 1).max(0)
            };
            let secs = next as f32 / 2.0;
            app.tracker_dsp.fadeout_secs = secs;
            app.live_mix.dsp.fadeout_secs = secs;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::PatternHexRows => {
            app.pattern_hex_rows = !app.pattern_hex_rows;
        }
        SettingId::PatternRowsPerBeat => {
            let cur = app.pattern_rows_per_beat;
            let next = if forward {
                (cur + 1).min(16)
            } else {
                cur.saturating_sub(1).max(1)
            };
            app.pattern_rows_per_beat = next;
            if app.pattern_rows_per_bar < next {
                app.pattern_rows_per_bar = next;
            }
        }
        SettingId::PatternRowsPerBar => {
            let cur = app.pattern_rows_per_bar;
            let min_bar = app.pattern_rows_per_beat.max(1);
            let next = if forward {
                (cur + 4).min(64)
            } else {
                cur.saturating_sub(4).max(min_bar)
            };
            app.pattern_rows_per_bar = next;
        }
        SettingId::MidiLoopPolicy => {
            app.midi_loop_policy = app.midi_loop_policy.step(forward);
            app.sync_loop_live_mix();
        }
        SettingId::SidSilenceTimeout => {
            let idx = SID_SILENCE_OPTIONS
                .iter()
                .position(|&v| v == app.sid_silence_timeout_secs)
                .unwrap_or(0);
            let next = if forward {
                (idx + 1) % SID_SILENCE_OPTIONS.len()
            } else {
                (idx + SID_SILENCE_OPTIONS.len() - 1) % SID_SILENCE_OPTIONS.len()
            };
            app.sid_silence_timeout_secs = SID_SILENCE_OPTIONS[next];
        }
        SettingId::SkipShortSubsongs => {
            app.skip_short_subsongs = !app.skip_short_subsongs;
        }
        SettingId::SidClock => {
            app.chip_dsp.sid_clock = app.chip_dsp.sid_clock.step(forward);
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::SidFilter => {
            app.chip_dsp.sid_filter = !app.chip_dsp.sid_filter;
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::SnesEchoMute => {
            app.chip_dsp.snes_echo_mute = !app.chip_dsp.snes_echo_mute;
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::NesClock => {
            app.chip_dsp.nes_clock = app.chip_dsp.nes_clock.step(forward);
            app.live_mix.chip_dsp = app.chip_dsp;
            app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
            app.sync_live_mix();
        }
        SettingId::HvscRoot => {
            let text = app
                .hvsc_root
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            app.modal_cursor = text.len();
            app.overlay = crate::app::Overlay::SettingText {
                setting: SettingId::HvscRoot,
                text,
                masked: false,
            };
        }
        SettingId::CrossfadeSecs => {
            let cur = app.master_dsp.crossfade_secs;
            let next = if forward {
                (cur + 0.5).min(10.0)
            } else {
                (cur - 0.5).max(0.0)
            };
            app.master_dsp.crossfade_secs = (next * 2.0).round() / 2.0;
            sync_master_dsp(app);
        }
        SettingId::AllowQueueDuplicates => {
            app.allow_queue_duplicates = !app.allow_queue_duplicates;
        }
        SettingId::LoudnessNorm => {
            app.master_dsp.loudness_norm = !app.master_dsp.loudness_norm;
            sync_master_dsp(app);
            if app.master_dsp.loudness_norm && app.live_mix.track_loudness_lufs.is_none() {
                app.request_current_loudness_refresh();
            }
        }
        SettingId::TargetLufs => {
            let cur = app.master_dsp.target_lufs.round();
            let next = if forward {
                (cur + 1.0).min(-6.0)
            } else {
                (cur - 1.0).max(-24.0)
            };
            app.master_dsp.target_lufs = next;
            sync_master_dsp(app);
        }
        SettingId::MasterEq => {
            app.master_dsp.eq_enabled = !app.master_dsp.eq_enabled;
            sync_master_dsp(app);
        }
        SettingId::MasterEqLow => {
            let cur = app.master_dsp.eq_low_db.round();
            app.master_dsp.eq_low_db = if forward {
                (cur + 1.0).min(12.0)
            } else {
                (cur - 1.0).max(-12.0)
            };
            sync_master_dsp(app);
        }
        SettingId::MasterEqMid => {
            let cur = app.master_dsp.eq_mid_db.round();
            app.master_dsp.eq_mid_db = if forward {
                (cur + 1.0).min(12.0)
            } else {
                (cur - 1.0).max(-12.0)
            };
            sync_master_dsp(app);
        }
        SettingId::MasterEqHigh => {
            let cur = app.master_dsp.eq_high_db.round();
            app.master_dsp.eq_high_db = if forward {
                (cur + 1.0).min(12.0)
            } else {
                (cur - 1.0).max(-12.0)
            };
            sync_master_dsp(app);
        }
        SettingId::MasterReverb => {
            let pct = (app.master_dsp.reverb_mix * 100.0).round() as i32;
            let next = if forward {
                (pct + 5).min(100)
            } else {
                (pct - 5).max(0)
            };
            app.master_dsp.reverb_mix = next as f32 / 100.0;
            sync_master_dsp(app);
        }
        SettingId::MasterChorus => {
            let pct = (app.master_dsp.chorus_mix * 100.0).round() as i32;
            let next = if forward {
                (pct + 5).min(100)
            } else {
                (pct - 5).max(0)
            };
            app.master_dsp.chorus_mix = next as f32 / 100.0;
            sync_master_dsp(app);
        }
        SettingId::MasterStereoSwap => {
            app.master_dsp.stereo_swap = !app.master_dsp.stereo_swap;
            sync_master_dsp(app);
        }
        SettingId::MasterBs2b => {
            app.master_dsp.bs2b = app.master_dsp.bs2b.step(forward);
            sync_master_dsp(app);
        }
        SettingId::MasterColorProfile => {
            app.master_dsp.color_profile = app.master_dsp.color_profile.step(forward);
            sync_master_dsp(app);
        }
        SettingId::MasterVarispeed => {
            let cur = (app.master_dsp.varispeed * 20.0).round() as i32;
            let next = if forward {
                (cur + 1).min(40)
            } else {
                (cur - 1).max(10)
            };
            app.master_dsp.varispeed = next as f32 / 20.0;
            sync_master_dsp(app);
        }
        SettingId::MasterVinylBrake => {
            app.master_dsp.vinyl_brake = !app.master_dsp.vinyl_brake;
            sync_master_dsp(app);
        }
        SettingId::MidiEngine => {
            let engines = crate::audio::registry::available_midi_engines();
            if !engines.is_empty() {
                let idx = engines
                    .iter()
                    .position(|&e| e == app.midi_engine)
                    .unwrap_or(0);
                let next = if forward {
                    (idx + 1) % engines.len()
                } else {
                    (idx + engines.len() - 1) % engines.len()
                };
                app.midi_engine = engines[next];
                if !app.reload_current_for_engine_change(false) {
                    app.message = format!("MIDI engine: {}", app.midi_engine.label());
                }
            }
        }
        SettingId::MidiOutPort => {
            app.refresh_midi_ports();
            let mut options: Vec<Option<String>> = Vec::with_capacity(app.midi_out_ports.len() + 1);
            options.push(None);
            for p in &app.midi_out_ports {
                options.push(Some(p.clone()));
            }
            let idx = options
                .iter()
                .position(|opt| opt == &app.midi_out_port)
                .unwrap_or(0);
            let next = if forward {
                (idx + 1) % options.len()
            } else {
                (idx + options.len() - 1) % options.len()
            };
            app.midi_out_port = options[next].clone();
            if !app.reload_current_for_engine_change(false) {
                app.message = format!(
                    "MIDI Out Port: {}",
                    app.midi_out_port.as_deref().unwrap_or("First Available")
                );
            }
        }
        SettingId::MidiInPort => {
            app.refresh_midi_ports();
            let mut options: Vec<Option<String>> = Vec::with_capacity(app.midi_in_ports.len() + 1);
            options.push(None);
            for p in &app.midi_in_ports {
                options.push(Some(p.clone()));
            }
            let idx = options
                .iter()
                .position(|opt| opt == &app.midi_in_port)
                .unwrap_or(0);
            let next = if forward {
                (idx + 1) % options.len()
            } else {
                (idx + options.len() - 1) % options.len()
            };
            app.midi_in_port = options[next].clone();
            app.reconnect_midi_input();
            app.message = format!(
                "MIDI In Port: {}",
                app.midi_in
                    .connected_port()
                    .or(app.midi_in_port.as_deref())
                    .unwrap_or("Disabled")
            );
        }
        SettingId::OplBank => {
            let count = crate::audio::registry::opl_bank_count();
            if count > 0 {
                app.opl_bank = if forward {
                    (app.opl_bank + 1) % count
                } else if app.opl_bank == 0 {
                    count - 1
                } else {
                    app.opl_bank - 1
                };
                if !app.reload_current_for_engine_change(false) {
                    let name =
                        crate::audio::registry::opl_bank_name(app.opl_bank).unwrap_or("OPL3 Bank");
                    app.message = format!("OPL3 FM Bank {}: {name}", app.opl_bank);
                }
            }
        }
        SettingId::CustomOplBank => {
            let text = app
                .custom_opl_bank
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            app.modal_cursor = text.len();
            app.overlay = crate::app::Overlay::SettingText {
                setting: SettingId::CustomOplBank,
                text,
                masked: false,
            };
        }
        SettingId::MidiCcBindings => {
            if !app.midi_cc_bindings.is_empty() {
                let count = app.midi_cc_bindings.len();
                app.midi_cc_bindings.clear();
                app.message = format!("Cleared {count} MIDI CC binding(s)");
            } else {
                app.message = "No MIDI CC bindings learned yet".to_owned();
            }
        }
        SettingId::VisualMode => app.step_visual(forward),
        SettingId::VisualTabs => {
            let _ = open_setting_picker(app, SettingId::VisualTabs);
        }
        SettingId::VisualCycle => {
            app.visual_cycle = app.visual_cycle.step(forward);
            app.visual_cycle_last = None;
        }
        SettingId::VisualCycleOrder => {
            app.visual_cycle_order = app.visual_cycle_order.toggle();
        }
        SettingId::DashPane0 => app.dash_panes[0] = app.dash_panes[0].step(forward),
        SettingId::DashPane1 => app.dash_panes[1] = app.dash_panes[1].step(forward),
        SettingId::DashPane2 => app.dash_panes[2] = app.dash_panes[2].step(forward),
        SettingId::DashPane3 => app.dash_panes[3] = app.dash_panes[3].step(forward),
        SettingId::Graphics => {
            app.graphics = app.graphics.step(forward);
            if app.visual == crate::app::Visual::Vfd && !app.vfd_available() {
                app.set_visual(crate::app::Visual::Spectrum);
            }
        }
        SettingId::GraphicsQuality => {
            app.graphics_quality = app.graphics_quality.step(forward);
        }
        SettingId::About => app.overlay = crate::app::Overlay::Help { scroll: 0 },
        SettingId::ClearTrackOverride => app.clear_current_track_override(),
        SettingId::ResetDefaults => app.reset_settings(),
    }
}

fn sync_master_dsp(app: &mut App) {
    app.live_mix.master_dsp = app.master_dsp.clone();
    app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
    app.sync_live_mix();
}

pub(super) fn refresh_setting_options(app: &mut App, id: SettingId) -> bool {
    match id {
        SettingId::OutputDevice => {
            app.refresh_output_devices();
            true
        }
        SettingId::MidiOutPort | SettingId::MidiInPort => {
            app.refresh_midi_ports();
            true
        }
        _ => false,
    }
}

pub fn open_setting_picker(app: &mut App, id: SettingId) -> bool {
    let _ = refresh_setting_options(app, id);
    let Some(options) = crate::ui::settings::enum_options(app, id) else {
        return false;
    };
    if options.is_empty() {
        return false;
    }
    let selected = options.iter().position(|(_, cur, _)| *cur).unwrap_or(0);
    app.overlay = crate::app::Overlay::SettingPicker {
        setting: id,
        selected,
    };
    true
}

pub(super) fn apply_setting_index(app: &mut App, id: SettingId, idx: usize) {
    use modtrak_audio_core::{
        AmigaFilterMode, InterpolationMode, LedFilterMode, LoopEndPolicy, MidiLoopPolicy,
        TimingMode,
    };
    match id {
        SettingId::Theme => {
            const THEMES: &[crate::persistence::Theme] = &[
                crate::persistence::Theme::Classic,
                crate::persistence::Theme::RetroWave,
                crate::persistence::Theme::Vaporwave,
                crate::persistence::Theme::Cyberpunk,
                crate::persistence::Theme::VfdPhosphor,
            ];
            if let Some(&theme) = THEMES.get(idx) {
                app.theme = theme;
                app.custom_theme = None;
                app.apply_custom_theme();
            }
        }
        SettingId::UiDensity => {
            const VALS: &[crate::persistence::UiDensity] = &[
                crate::persistence::UiDensity::Compact,
                crate::persistence::UiDensity::Normal,
                crate::persistence::UiDensity::Relaxed,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.ui_density = v;
            }
        }
        SettingId::TransportSize => {
            const VALS: &[crate::persistence::TransportSize] = &[
                crate::persistence::TransportSize::Auto,
                crate::persistence::TransportSize::Compact,
                crate::persistence::TransportSize::Standard,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.transport_size = v;
            }
        }
        SettingId::DeckPanel => {
            const VALS: &[crate::persistence::DeckPanelPolicy] = &[
                crate::persistence::DeckPanelPolicy::KeyHints,
                crate::persistence::DeckPanelPolicy::Auto,
                crate::persistence::DeckPanelPolicy::MiniVisualizer,
                crate::persistence::DeckPanelPolicy::Telemetry,
                crate::persistence::DeckPanelPolicy::Off,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.deck_panel_policy = v;
                if matches!(
                    v,
                    crate::persistence::DeckPanelPolicy::MiniVisualizer
                        | crate::persistence::DeckPanelPolicy::Auto
                ) && app.deck_center_mode == crate::ui::fx::DeckCenterMode::Off
                {
                    app.deck_center_mode = crate::ui::fx::DeckCenterMode::Spectrum;
                }
            }
        }
        SettingId::DeckScope => {
            if let Some(&v) = crate::persistence::DeckScopeMode::ALL.get(idx) {
                app.deck_scope_mode = v;
            }
        }
        SettingId::VisualMode => {
            let modes = app.enabled_visuals();
            if let Some(&v) = modes.get(idx) {
                app.set_visual(v);
            }
        }
        SettingId::VisualTabs => {
            let modes: Vec<_> = crate::app::Visual::ALL
                .into_iter()
                .filter(|&v| v != crate::app::Visual::Vfd || app.vfd_available())
                .collect();
            if let Some(&v) = modes.get(idx) {
                app.toggle_visual_visible(v);
            }
        }
        SettingId::VisualCycle => {
            if let Some(&v) = crate::persistence::VisualCycle::ALL.get(idx) {
                app.visual_cycle = v;
                app.visual_cycle_last = None;
            }
        }
        SettingId::VisualCycleOrder => {
            if let Some(&v) = crate::persistence::VisualCycleOrder::ALL.get(idx) {
                app.visual_cycle_order = v;
            }
        }
        SettingId::DashPane0 => {
            if let Some(&v) = crate::persistence::DashPane::ALL.get(idx) {
                app.dash_panes[0] = v;
            }
        }
        SettingId::DashPane1 => {
            if let Some(&v) = crate::persistence::DashPane::ALL.get(idx) {
                app.dash_panes[1] = v;
            }
        }
        SettingId::DashPane2 => {
            if let Some(&v) = crate::persistence::DashPane::ALL.get(idx) {
                app.dash_panes[2] = v;
            }
        }
        SettingId::DashPane3 => {
            if let Some(&v) = crate::persistence::DashPane::ALL.get(idx) {
                app.dash_panes[3] = v;
            }
        }
        SettingId::Graphics => {
            const VALS: &[crate::persistence::GraphicsProtocol] = &[
                crate::persistence::GraphicsProtocol::Auto,
                crate::persistence::GraphicsProtocol::Kitty,
                crate::persistence::GraphicsProtocol::Sixel,
                crate::persistence::GraphicsProtocol::ITerm2,
                crate::persistence::GraphicsProtocol::Off,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.graphics = v;
                if app.visual == crate::app::Visual::Vfd && !app.vfd_available() {
                    app.set_visual(crate::app::Visual::Spectrum);
                }
            }
        }
        SettingId::GraphicsQuality => {
            const VALS: &[crate::persistence::GraphicsQuality] = &[
                crate::persistence::GraphicsQuality::Native,
                crate::persistence::GraphicsQuality::Balanced,
                crate::persistence::GraphicsQuality::Performance,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.graphics_quality = v;
            }
        }
        SettingId::StartupTab => {
            const VALS: &[crate::persistence::StartupTabChoice] = &[
                crate::persistence::StartupTabChoice::Library,
                crate::persistence::StartupTabChoice::Visualizer,
                crate::persistence::StartupTabChoice::Timeline,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.startup_tab = v;
            }
        }
        SettingId::KeymapMode => {
            const VALS: &[crate::persistence::KeymapMode] = &[
                crate::persistence::KeymapMode::Vim,
                crate::persistence::KeymapMode::Normal,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.keymap_mode = v;
                app.rebuild_keymap();
            }
        }
        SettingId::OutputDevice => {
            let choice = if idx == 0 {
                None
            } else {
                app.available_devices.get(idx - 1).cloned()
            };
            app.switch_output_device(choice);
        }
        SettingId::BufferFrames => {
            if let Some(&v) = BUFFER_OPTIONS.get(idx) {
                app.buffer_frames = v;
                app.message = "Output buffer updated; press R to reopen audio".to_owned();
            }
        }
        SettingId::TrackerEngine => {
            let engines = crate::audio::registry::available_tracker_engines();
            if let Some(&e) = engines.get(idx) {
                app.tracker_engine = e;
                app.file_info_cache.clear();
                if !app.reload_current_for_engine_change(true) {
                    app.message = format!("Tracker engine: {}", app.tracker_engine.label());
                }
            }
        }
        SettingId::Interpolation => {
            const VALS: &[InterpolationMode] = &[
                InterpolationMode::Auto,
                InterpolationMode::None,
                InterpolationMode::Linear,
                InterpolationMode::Cubic,
                InterpolationMode::Sinc8,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.tracker_dsp.interpolation = v;
                app.live_mix.dsp.interpolation = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::StereoSeparation => {
            const VALS: &[u16] = &[0, 50, 100, 150, 200];
            if let Some(&v) = VALS.get(idx) {
                app.tracker_dsp.stereo_separation = v;
                app.live_mix.dsp.stereo_separation = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::DitherMode => {
            if let Some(&v) = modtrak_audio_core::DitherMode::ALL.get(idx) {
                app.tracker_dsp.dither = v;
                app.live_mix.dsp.dither = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::MasterBs2b => {
            if let Some(&v) = modtrak_audio_core::Bs2bPreset::ALL.get(idx) {
                app.master_dsp.bs2b = v;
                sync_master_dsp(app);
            }
        }
        SettingId::MasterColorProfile => {
            if let Some(&v) = modtrak_audio_core::ColorProfile::ALL.get(idx) {
                app.master_dsp.color_profile = v;
                sync_master_dsp(app);
            }
        }
        SettingId::SidClock => {
            if let Some(&v) = modtrak_audio_core::ChipClockOverride::ALL.get(idx) {
                app.chip_dsp.sid_clock = v;
                app.live_mix.chip_dsp = app.chip_dsp;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::AmigaFilter => {
            const VALS: &[AmigaFilterMode] = &[
                AmigaFilterMode::Auto,
                AmigaFilterMode::Off,
                AmigaFilterMode::A500,
                AmigaFilterMode::A1200,
                AmigaFilterMode::Unfiltered,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.tracker_dsp.amiga_filter = v;
                app.live_mix.dsp.amiga_filter = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::LedFilter => {
            const VALS: &[LedFilterMode] =
                &[LedFilterMode::Auto, LedFilterMode::On, LedFilterMode::Off];
            if let Some(&v) = VALS.get(idx) {
                app.tracker_dsp.led_filter = v;
                app.live_mix.dsp.led_filter = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::TimingMode => {
            const VALS: &[TimingMode] = &[
                TimingMode::Auto,
                TimingMode::PalCia,
                TimingMode::PalVblank,
                TimingMode::NtscCia,
                TimingMode::NtscVblank,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.tracker_dsp.timing = v;
                app.live_mix.dsp.timing = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::LoopPolicy => {
            const VALS: &[LoopEndPolicy] = &[
                LoopEndPolicy::Stop,
                LoopEndPolicy::LoopOnceFade,
                LoopEndPolicy::LoopForever,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.tracker_dsp.loop_policy = v;
                app.live_mix.dsp.loop_policy = v;
                app.live_mix.revision = app.live_mix.revision.wrapping_add(1);
                app.sync_live_mix();
            }
        }
        SettingId::MidiLoopPolicy => {
            const VALS: &[MidiLoopPolicy] = &[
                MidiLoopPolicy::Off,
                MidiLoopPolicy::LoopTwiceFade,
                MidiLoopPolicy::Infinite,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.midi_loop_policy = v;
                app.sync_loop_live_mix();
            }
        }
        SettingId::MidiEngine => {
            let engines = crate::audio::registry::available_midi_engines();
            if let Some(&e) = engines.get(idx) {
                app.midi_engine = e;
                if !app.reload_current_for_engine_change(false) {
                    app.message = format!("MIDI engine: {}", app.midi_engine.label());
                }
            }
        }
        SettingId::MidiOutPort => {
            app.midi_out_port = if idx == 0 {
                None
            } else {
                app.midi_out_ports.get(idx - 1).cloned()
            };
            if !app.reload_current_for_engine_change(false) {
                app.message = format!(
                    "MIDI Out Port: {}",
                    app.midi_out_port.as_deref().unwrap_or("First Available")
                );
            }
        }
        SettingId::MidiInPort => {
            app.midi_in_port = if idx == 0 {
                None
            } else {
                app.midi_in_ports.get(idx - 1).cloned()
            };
            app.reconnect_midi_input();
            app.message = format!(
                "MIDI In Port: {}",
                app.midi_in
                    .connected_port()
                    .or(app.midi_in_port.as_deref())
                    .unwrap_or("Disabled")
            );
        }
        SettingId::OplBank => {
            if let Ok(bank) = u16::try_from(idx)
                && bank < crate::audio::registry::opl_bank_count()
            {
                app.opl_bank = bank;
                if !app.reload_current_for_engine_change(false) {
                    let name =
                        crate::audio::registry::opl_bank_name(app.opl_bank).unwrap_or("OPL3 Bank");
                    app.message = format!("OPL3 FM Bank {}: {name}", app.opl_bank);
                }
            }
        }
        SettingId::SidSilenceTimeout => {
            if let Some(&v) = SID_SILENCE_OPTIONS.get(idx) {
                app.sid_silence_timeout_secs = v;
            }
        }
        SettingId::Repeat => {
            const VALS: &[crate::queue::Repeat] = &[
                crate::queue::Repeat::Off,
                crate::queue::Repeat::One,
                crate::queue::Repeat::All,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.queue.set_repeat(v);
            }
        }
        SettingId::SleepTimer => {
            use crate::app::timer::TimerPreset;
            const VALS: &[TimerPreset] = &[
                TimerPreset::Off,
                TimerPreset::Minutes15,
                TimerPreset::Minutes25,
                TimerPreset::Minutes45,
                TimerPreset::Minutes60,
                TimerPreset::EndOfTrack,
                TimerPreset::FocusCycle,
            ];
            if let Some(&v) = VALS.get(idx) {
                app.set_timer_preset(v);
            }
        }
        _ => {}
    }
}
