use ratatui::layout::Rect;

use crate::persistence::{TransportSize, UiDensity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) struct ShellMetrics {
    pub shell_area: Rect,
    pub nav_h: u16,
    pub dock_gap: u16,
    pub transport_h: u16,
}

pub(in crate::ui) fn shell_metrics(
    frame_area: Rect,
    density: UiDensity,
    transport_size: TransportSize,
) -> ShellMetrics {
    let h_inset: u16 = match density {
        UiDensity::Relaxed => {
            if frame_area.width >= 104 {
                2
            } else if frame_area.width >= 84 {
                1
            } else {
                0
            }
        }
        UiDensity::Compact | UiDensity::Normal => 0,
    };
    let shell_area = Rect {
        x: frame_area.x.saturating_add(h_inset),
        y: frame_area.y,
        width: frame_area.width.saturating_sub(h_inset.saturating_mul(2)),
        height: frame_area.height,
    };

    let mut nav_h: u16 = match density {
        UiDensity::Relaxed => {
            if frame_area.height >= 24 {
                3
            } else if frame_area.height >= 18 {
                2
            } else {
                1
            }
        }
        UiDensity::Compact | UiDensity::Normal => 1,
    };

    let mut dock_gap: u16 = match density {
        UiDensity::Relaxed if frame_area.height >= 24 => 1,
        _ => 0,
    };

    let mut transport_h: u16 = match transport_size {
        TransportSize::Compact => 2,
        TransportSize::Standard => {
            if frame_area.height >= 28 {
                6
            } else {
                5
            }
        }
        TransportSize::Auto => match density {
            UiDensity::Compact => 2,
            UiDensity::Normal | UiDensity::Relaxed => {
                if frame_area.height >= 28 {
                    6
                } else {
                    5
                }
            }
        },
    };

    // Compact 60x16 tmux/scratchpad splits: cap chrome to preserve stage height.
    if frame_area.width <= 64 && frame_area.height <= 17 {
        nav_h = 1;
        dock_gap = 0;
        transport_h = transport_h.min(2);
    }

    // Ensure content always keeps at least 6 rows by shrinking dock_gap, then nav_h, then transport_h.
    let min_content = 6_u16;
    while nav_h + dock_gap + transport_h + min_content > frame_area.height {
        if dock_gap > 0 {
            dock_gap -= 1;
        } else if nav_h > 1 {
            nav_h -= 1;
        } else if transport_h > 2 {
            transport_h -= 1;
        } else {
            break;
        }
    }

    ShellMetrics {
        shell_area,
        nav_h,
        dock_gap,
        transport_h,
    }
}

pub(in crate::ui) fn panel_inner(area: Rect, density: UiDensity) -> Rect {
    if density == UiDensity::Relaxed {
        if area.width >= 120 && area.height >= 8 {
            Rect {
                x: area.x + 3,
                y: area.y + 1,
                width: area.width.saturating_sub(6),
                height: area.height.saturating_sub(2),
            }
        } else if area.width >= 20 && area.height >= 6 {
            Rect {
                x: area.x + 2,
                y: area.y + 1,
                width: area.width.saturating_sub(4),
                height: area.height.saturating_sub(2),
            }
        } else {
            area
        }
    } else {
        area
    }
}

pub(in crate::ui) const fn list_col_spacing(density: UiDensity) -> u16 {
    match density {
        UiDensity::Compact => 0,
        UiDensity::Normal => 1,
        UiDensity::Relaxed => 2,
    }
}

pub(in crate::ui) const fn list_header_margin(density: UiDensity, list_height: u16) -> u16 {
    if matches!(density, UiDensity::Relaxed) && list_height >= 8 {
        1
    } else {
        0
    }
}

pub(in crate::ui) const fn strip_gap(density: UiDensity, remaining_height: u16) -> u16 {
    if matches!(density, UiDensity::Relaxed) && remaining_height >= 8 {
        1
    } else {
        0
    }
}

pub(in crate::ui) const fn hint_gap(density: UiDensity, max_width: usize) -> usize {
    match density {
        UiDensity::Compact => 1,
        UiDensity::Normal => 2,
        UiDensity::Relaxed => {
            if max_width >= 72 {
                3
            } else {
                2
            }
        }
    }
}

pub(in crate::ui) const fn transport_chrome_inset(density: UiDensity, width: u16) -> u16 {
    match density {
        UiDensity::Compact => 1,
        UiDensity::Normal => 2,
        UiDensity::Relaxed => {
            if width >= 70 {
                3
            } else {
                2
            }
        }
    }
}

pub(in crate::ui) fn deck_inner(area: Rect, density: UiDensity) -> Rect {
    if density == UiDensity::Relaxed && area.height >= 7 {
        Rect {
            x: area.x,
            y: area.y + 1,
            width: area.width,
            height: area.height.saturating_sub(2),
        }
    } else {
        area
    }
}

/// Returns `(scope_w, left_pad, mid_gap)` for the header deck.
pub(in crate::ui) fn deck_geometry(area: Rect, density: UiDensity) -> (u16, u16, u16) {
    match density {
        UiDensity::Compact => (if area.width >= 68 { 14 } else { 12 }, 1, 1),
        UiDensity::Normal => (
            if area.height >= 7 && area.width >= 90 {
                18
            } else if area.height >= 6 && area.width >= 68 {
                16
            } else {
                14
            },
            if area.width >= 68 { 2 } else { 1 },
            if area.width >= 68 { 3 } else { 2 },
        ),
        UiDensity::Relaxed => (
            if area.height >= 6 && area.width >= 90 {
                20
            } else if area.width >= 68 {
                18
            } else {
                16
            },
            if area.width >= 68 { 3 } else { 2 },
            if area.width >= 68 { 4 } else { 3 },
        ),
    }
}

pub(in crate::ui) const fn split_gutter_width(_area_width: u16, density: UiDensity) -> u16 {
    match density {
        UiDensity::Compact | UiDensity::Normal => 1,
        UiDensity::Relaxed => 2,
    }
}
