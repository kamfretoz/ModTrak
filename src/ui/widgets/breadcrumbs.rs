use std::path::{Path, PathBuf};

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::{app::App, library::LibraryGroup, persistence::UiDensity};

use crate::ui::{
    DIVIDER, FOCUS, INFO, MUTED, TEXT, clip_ellipsis, display_width,
    filter_bar::{self, FilterBarSpec},
    hit_map::{BrowserStripHit, FilterBarHit},
    ink, is_plain_color,
    palette::RAISED,
    safe_text,
};

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    library_mode: bool,
    filter_spec: &FilterBarSpec<'_>,
) -> (BrowserStripHit, Option<FilterBarHit>, Rect) {
    let mut strip_hit = BrowserStripHit::default();
    if area.width == 0 || area.height == 0 {
        return (strip_hit, None, area);
    }

    if area.height < 4 {
        let (fhit, rest) = filter_bar::render_if_visible(frame, area, filter_spec, 2);
        return (strip_hit, fhit, rest);
    }

    let row0 = Rect { height: 1, ..area };
    let mut rest = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    strip_hit.area = row0;

    let filter_hit = if filter_spec.active || !filter_spec.query.is_empty() {
        filter_bar::render(frame, row0, filter_spec)
    } else if library_mode {
        render_library_strip(frame, row0, app, &mut strip_hit);
        None
    } else {
        render_files_strip(frame, row0, app, &mut strip_hit);
        None
    };

    if library_mode && app.library.group == LibraryGroup::ByFormat && rest.height >= 4 {
        let chip_row = Rect { height: 1, ..rest };
        render_format_chips(frame, chip_row, app, &mut strip_hit);
        rest = Rect {
            y: rest.y + 1,
            height: rest.height.saturating_sub(1),
            ..rest
        };
    }

    let gap = crate::ui::density::strip_gap(app.ui_density, rest.height);
    rest = Rect {
        y: rest.y + gap,
        height: rest.height.saturating_sub(gap),
        ..rest
    };

    (strip_hit, filter_hit, rest)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BrowseTab {
    Library,
    Files,
    Playlists,
}

fn render_source_tabs(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    hit: &mut BrowserStripHit,
    active: BrowseTab,
) -> u16 {
    let plain = is_plain_color(app);
    let dot = match (app.ui_density, app.ascii_mode) {
        (UiDensity::Compact, true) => " ",
        (UiDensity::Compact, false) => "·",
        (UiDensity::Normal, true) => " | ",
        (UiDensity::Normal, false) => " · ",
        (UiDensity::Relaxed, true) => "  |  ",
        (UiDensity::Relaxed, false) => "  ·  ",
    };
    let dot_w = display_width(dot) as u16;
    let active_style = if plain {
        Style::default()
            .fg(ink(app, FOCUS))
            .add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::default()
            .fg(ink(app, FOCUS))
            .add_modifier(Modifier::BOLD)
    };
    let inactive_style = Style::default().fg(ink(app, MUTED));
    let tabs = [
        (BrowseTab::Library, "Library"),
        (BrowseTab::Files, "Files"),
        (BrowseTab::Playlists, "Playlists"),
    ];

    let mut x = area.x;
    let max_x = area.right();
    for (i, (tab, name)) in tabs.into_iter().enumerate() {
        if i > 0 {
            if x + dot_w > max_x {
                break;
            }
            frame.buffer_mut().set_stringn(
                x,
                area.y,
                dot,
                usize::from(dot_w),
                Style::default().fg(ink(app, DIVIDER)),
            );
            x = x.saturating_add(dot_w);
        }
        let is_active = tab == active;
        let label = if is_active {
            format!("[{name}]")
        } else {
            name.to_owned()
        };
        let w = display_width(&label) as u16;
        if x + w > max_x {
            break;
        }
        frame.buffer_mut().set_stringn(
            x,
            area.y,
            &label,
            usize::from(w),
            if is_active {
                active_style
            } else {
                inactive_style
            },
        );
        let rect = Rect {
            x,
            y: area.y,
            width: w,
            height: 1,
        };
        match tab {
            BrowseTab::Library => hit.mode_library = Some(rect),
            BrowseTab::Files => hit.mode_files = Some(rect),
            BrowseTab::Playlists => hit.mode_playlists = Some(rect),
        }
        x = x.saturating_add(w);
    }
    x
}

fn render_library_strip(frame: &mut Frame<'_>, area: Rect, app: &App, hit: &mut BrowserStripHit) {
    let ascii = app.ascii_mode;
    let (sep, dot) = match (app.ui_density, ascii) {
        (UiDensity::Compact, true) => ("|", " "),
        (UiDensity::Compact, false) => ("│", "·"),
        (UiDensity::Normal, true) => (" | ", " "),
        (UiDensity::Normal, false) => (" │ ", " · "),
        (UiDensity::Relaxed, true) => ("  |  ", "  "),
        (UiDensity::Relaxed, false) => ("  │  ", "  ·  "),
    };
    let sep_w = display_width(sep) as u16;
    let max_x = area.right();
    let mut x = render_source_tabs(frame, area, app, hit, BrowseTab::Library);

    if x + sep_w <= max_x {
        frame.buffer_mut().set_stringn(
            x,
            area.y,
            sep,
            usize::from(sep_w),
            Style::default().fg(ink(app, DIVIDER)),
        );
        x = x.saturating_add(sep_w);
    }

    let all_groups_w: usize = LibraryGroup::ALL
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let lbl_w = display_width(g.label()) + usize::from(app.library.group == *g) * 2;
            lbl_w + if i > 0 { display_width(dot) } else { 0 }
        })
        .sum();
    let avail_groups = usize::from(max_x.saturating_sub(x));

    if avail_groups >= all_groups_w {
        for (i, &group) in LibraryGroup::ALL.iter().enumerate() {
            if i > 0 {
                let dw = display_width(dot) as u16;
                frame.buffer_mut().set_stringn(
                    x,
                    area.y,
                    dot,
                    usize::from(dw),
                    Style::default().fg(ink(app, DIVIDER)),
                );
                x = x.saturating_add(dw);
            }
            let active = app.library.group == group;
            let text = if active {
                format!("[{}]", group.label())
            } else {
                group.label().to_owned()
            };
            let w = display_width(&text) as u16;
            let style = if active {
                Style::default()
                    .fg(ink(app, INFO))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ink(app, MUTED))
            };
            frame
                .buffer_mut()
                .set_stringn(x, area.y, &text, usize::from(w), style);
            hit.group_tabs.push((
                Rect {
                    x,
                    y: area.y,
                    width: w,
                    height: 1,
                },
                group,
            ));
            x = x.saturating_add(w);
        }
    } else if avail_groups >= 4 {
        let text = format!("[{}]", app.library.group.label());
        let clipped = clip_ellipsis(&text, avail_groups, ascii);
        let w = display_width(&clipped) as u16;
        frame.buffer_mut().set_stringn(
            x,
            area.y,
            &clipped,
            usize::from(w),
            Style::default()
                .fg(ink(app, INFO))
                .add_modifier(Modifier::BOLD),
        );
        hit.group_tabs.push((
            Rect {
                x,
                y: area.y,
                width: w,
                height: 1,
            },
            app.library.group,
        ));
    }
}

pub(in crate::ui) fn render_playlists_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
) -> BrowserStripHit {
    let mut hit = BrowserStripHit {
        area,
        ..BrowserStripHit::default()
    };
    let _ = render_source_tabs(frame, area, app, &mut hit, BrowseTab::Playlists);
    hit
}

fn render_files_strip(frame: &mut Frame<'_>, area: Rect, app: &App, hit: &mut BrowserStripHit) {
    let ascii = app.ascii_mode;
    let sep = match (app.ui_density, ascii) {
        (UiDensity::Compact, true) => "|",
        (UiDensity::Compact, false) => "│",
        (UiDensity::Normal, true) => " | ",
        (UiDensity::Normal, false) => " │ ",
        (UiDensity::Relaxed, true) => "  |  ",
        (UiDensity::Relaxed, false) => "  │  ",
    };
    let sep_w = display_width(sep) as u16;
    let max_x = area.right();
    let mut x = render_source_tabs(frame, area, app, hit, BrowseTab::Files);

    let Some(browser) = &app.browser else {
        return;
    };
    if x + sep_w + 1 >= max_x {
        return;
    }
    frame.buffer_mut().set_stringn(
        x,
        area.y,
        sep,
        usize::from(sep_w),
        Style::default().fg(ink(app, DIVIDER)),
    );
    x = x.saturating_add(sep_w);
    let crumb_budget = usize::from(max_x.saturating_sub(x));
    let segments = build_breadcrumbs(&browser.cwd);
    if segments.is_empty() {
        return;
    }

    let arrow = match (app.ui_density, ascii) {
        (UiDensity::Compact, true) => "/",
        (UiDensity::Compact, false) => "›",
        (UiDensity::Normal, true) => "/",
        (UiDensity::Normal, false) => " › ",
        (UiDensity::Relaxed, true) => " / ",
        (UiDensity::Relaxed, false) => "  ›  ",
    };
    let arrow_w = display_width(arrow);
    let ell = if ascii { ".../" } else { "…/" };
    let ell_w = display_width(ell);

    // Greedily fit trailing segments from right to left
    let mut start_idx = segments.len();
    let mut used = 0usize;
    for (idx, (label, _)) in segments.iter().enumerate().rev() {
        let lw = display_width(label);
        let need = lw + if idx + 1 < segments.len() { arrow_w } else { 0 };
        let prefix_reserve = if idx > 0 { ell_w } else { 0 };
        if used + need + prefix_reserve <= crumb_budget || idx == segments.len() - 1 {
            used += need;
            start_idx = idx;
        } else {
            break;
        }
    }

    if start_idx > 0 && crumb_budget > ell_w {
        let ew = ell_w as u16;
        frame.buffer_mut().set_stringn(
            x,
            area.y,
            ell,
            usize::from(ew),
            Style::default().fg(ink(app, MUTED)),
        );
        x = x.saturating_add(ew);
    }

    for (offset, (label, path)) in segments[start_idx..].iter().enumerate() {
        let is_last = start_idx + offset + 1 == segments.len();
        if offset > 0 {
            let aw = arrow_w as u16;
            if x + aw <= max_x {
                frame.buffer_mut().set_stringn(
                    x,
                    area.y,
                    arrow,
                    usize::from(aw),
                    Style::default().fg(ink(app, DIVIDER)),
                );
                x = x.saturating_add(aw);
            }
        }
        let avail = usize::from(max_x.saturating_sub(x));
        if avail == 0 {
            break;
        }
        let clipped = clip_ellipsis(label, avail, ascii);
        let w = display_width(&clipped) as u16;
        let style = if is_last {
            Style::default()
                .fg(ink(app, TEXT))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, MUTED))
        };
        frame
            .buffer_mut()
            .set_stringn(x, area.y, &clipped, usize::from(w), style);
        hit.breadcrumbs.push((
            Rect {
                x,
                y: area.y,
                width: w,
                height: 1,
            },
            path.clone(),
        ));
        x = x.saturating_add(w);
    }
}

fn render_format_chips(frame: &mut Frame<'_>, area: Rect, app: &App, hit: &mut BrowserStripHit) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let plain = is_plain_color(app);
    let ascii = app.ascii_mode;
    if !plain {
        frame.render_widget(Paragraph::new("").style(Style::default().bg(RAISED)), area);
    }

    let formats = app.library.format_counts();
    let total = app.library.len();
    struct Chip {
        filter: Option<String>,
        tag: String,
        count: String,
        active: bool,
        width: u16,
    }

    let mut chips: Vec<Chip> = Vec::with_capacity(formats.len() + 1);
    let push_chip = |chips: &mut Vec<Chip>, filter: Option<String>, tag: String, count: usize| {
        let active = app.library.format_filter == filter;
        let count_str = count.to_string();
        let inner_w = display_width(&tag) + 1 + display_width(&count_str);
        let width = (inner_w + usize::from(active) * 2) as u16;
        chips.push(Chip {
            filter,
            tag,
            count: count_str,
            active,
            width,
        });
    };

    push_chip(&mut chips, None, "All".to_owned(), total);
    for (fmt, count) in formats {
        push_chip(&mut chips, Some(fmt.clone()), fmt.clone(), *count);
    }

    let chip_gap: u16 = match app.ui_density {
        UiDensity::Compact => 1,
        UiDensity::Normal => 2,
        UiDensity::Relaxed => 3,
    };
    let active_idx = chips.iter().position(|c| c.active).unwrap_or(0);
    let total_w: u16 = chips
        .iter()
        .enumerate()
        .map(|(i, c)| c.width + if i > 0 { chip_gap } else { 0 })
        .sum();

    let left_glyph = if ascii { "< " } else { "‹ " };
    let left_w = display_width(left_glyph) as u16;
    let right_width = |hidden_right: usize| -> u16 {
        if hidden_right == 0 {
            0
        } else {
            let s = if ascii {
                format!(" > +{hidden_right}")
            } else {
                format!(" › +{hidden_right}")
            };
            display_width(&s) as u16
        }
    };

    let (start, end) = if total_w <= area.width {
        (0, chips.len())
    } else {
        let mut s = active_idx;
        let mut e = active_idx + 1;
        let used_width = |s: usize, e: usize| -> u16 {
            let chips_w: u16 = chips[s..e]
                .iter()
                .enumerate()
                .map(|(i, c)| c.width + if i > 0 { chip_gap } else { 0 })
                .sum();
            let lw = if s > 0 { left_w } else { 0 };
            let rw = right_width(chips.len().saturating_sub(e));
            chips_w.saturating_add(lw).saturating_add(rw)
        };

        while s > 0 && used_width(s - 1, e) <= area.width {
            s -= 1;
        }
        while e < chips.len() && used_width(s, e + 1) <= area.width {
            e += 1;
        }
        (s, e)
    };

    let mut x = area.x;
    let max_x = area.right();
    let base_bg = if plain { None } else { Some(RAISED) };
    let styled = |fg, modifiers| {
        let mut st = Style::default().fg(fg).add_modifier(modifiers);
        if let Some(bg) = base_bg {
            st = st.bg(bg);
        }
        st
    };

    if start > 0 && x + left_w <= max_x {
        frame.buffer_mut().set_stringn(
            x,
            area.y,
            left_glyph,
            usize::from(left_w),
            styled(ink(app, INFO), Modifier::BOLD),
        );
        hit.format_prev = Some(Rect {
            x,
            y: area.y,
            width: left_w,
            height: 1,
        });
        x = x.saturating_add(left_w);
    }

    let mut rendered = 0usize;
    for (offset, chip) in chips[start..end].iter().enumerate() {
        if offset > 0 {
            x = x.saturating_add(chip_gap);
        }
        let avail = usize::from(max_x.saturating_sub(x));
        if avail == 0 {
            break;
        }
        if chip.width as usize > avail {
            let full = if chip.active {
                format!("[{} {}]", chip.tag, chip.count)
            } else {
                format!("{} {}", chip.tag, chip.count)
            };
            let clipped = clip_ellipsis(&full, avail, ascii);
            let w = display_width(&clipped) as u16;
            let st = if chip.active {
                if plain {
                    styled(ink(app, FOCUS), Modifier::REVERSED | Modifier::BOLD)
                } else {
                    styled(ink(app, FOCUS), Modifier::BOLD)
                }
            } else {
                styled(ink(app, TEXT), Modifier::empty())
            };
            frame
                .buffer_mut()
                .set_stringn(x, area.y, &clipped, usize::from(w), st);
            hit.format_chips.push((
                Rect {
                    x,
                    y: area.y,
                    width: w,
                    height: 1,
                },
                chip.filter.clone(),
            ));
            x = x.saturating_add(w);
            rendered += 1;
            break;
        }

        let chip_x = x;
        if chip.active {
            let text = format!("[{} {}]", chip.tag, chip.count);
            let st = if plain {
                styled(ink(app, FOCUS), Modifier::REVERSED | Modifier::BOLD)
            } else {
                styled(ink(app, FOCUS), Modifier::BOLD)
            };
            frame
                .buffer_mut()
                .set_stringn(x, area.y, &text, usize::from(chip.width), st);
            x = x.saturating_add(chip.width);
        } else {
            let tag_w = display_width(&chip.tag) as u16;
            let count_text = format!(" {}", chip.count);
            let count_w = display_width(&count_text) as u16;
            frame.buffer_mut().set_stringn(
                x,
                area.y,
                &chip.tag,
                usize::from(tag_w),
                styled(ink(app, TEXT), Modifier::empty()),
            );
            x = x.saturating_add(tag_w);
            frame.buffer_mut().set_stringn(
                x,
                area.y,
                &count_text,
                usize::from(count_w),
                styled(ink(app, MUTED), Modifier::empty()),
            );
            x = x.saturating_add(count_w);
        }
        hit.format_chips.push((
            Rect {
                x: chip_x,
                y: area.y,
                width: chip.width,
                height: 1,
            },
            chip.filter.clone(),
        ));
        rendered += 1;
    }

    let hidden_right = chips.len().saturating_sub(end);
    if hidden_right > 0 {
        let more = if ascii {
            format!(" > +{hidden_right}")
        } else {
            format!(" › +{hidden_right}")
        };
        let mw = display_width(&more) as u16;
        if x + mw <= max_x {
            frame.buffer_mut().set_stringn(
                x,
                area.y,
                &more,
                usize::from(mw),
                styled(ink(app, INFO), Modifier::BOLD),
            );
            hit.format_next = Some(Rect {
                x,
                y: area.y,
                width: mw,
                height: 1,
            });
        }
    }

    if rendered == 0 && !chips.is_empty() {
        let fallback = format!("{} {}", chips[active_idx].tag, chips[active_idx].count);
        let line = Line::from(Span::styled(
            clip_ellipsis(&fallback, usize::from(area.width), ascii),
            styled(ink(app, MUTED), Modifier::empty()),
        ));
        frame.render_widget(Paragraph::new(line), area);
    }
}

fn build_breadcrumbs(cwd: &Path) -> Vec<(String, PathBuf)> {
    if cwd.as_os_str().is_empty() {
        return vec![("Drives".to_owned(), PathBuf::new())];
    }

    if let Some(base) = directories::BaseDirs::new() {
        let home = base.home_dir();
        if let Ok(rel) = cwd.strip_prefix(home) {
            let mut out = vec![("~".to_owned(), home.to_path_buf())];
            let mut acc = home.to_path_buf();
            for comp in rel.components() {
                acc.push(comp.as_os_str());
                out.push((
                    safe_text(&comp.as_os_str().to_string_lossy()).into_owned(),
                    acc.clone(),
                ));
            }
            return out;
        }
    }

    let mut out = Vec::new();
    let mut acc = PathBuf::new();
    for comp in cwd.components() {
        acc.push(comp.as_os_str());
        let raw = comp.as_os_str().to_string_lossy();
        let label = if raw.is_empty() {
            "/".to_owned()
        } else {
            safe_text(&raw).into_owned()
        };
        out.push((label, acc.clone()));
    }
    if out.is_empty() {
        out.push((
            safe_text(&cwd.to_string_lossy()).into_owned(),
            cwd.to_path_buf(),
        ));
    }
    out
}
