//! Routes the active tab's key hints into the deck's center slot.
//!
//! Panels draw their hints on the bottom border. While the deck legend is on,
//! the border sink hands them here instead, and the deck draws them after the
//! windows have rendered. When the deck is too small, nothing is captured and
//! the border keeps its hints.
use std::cell::RefCell;

use ratatui::layout::Rect;

use crate::persistence::UiDensity;
use crate::ui::player_deck;

pub(in crate::ui) const MIN_DECK_ROWS: u16 = 4;
pub(in crate::ui) const MIN_SLOT_W: usize = 24;

pub(in crate::ui) type Hint = (String, String);

#[derive(Default)]
struct Sink {
    capture: bool,
    hints: Vec<Hint>,
    hits: Vec<(Rect, String)>,
}

thread_local! {
    static SINK: RefCell<Sink> = RefCell::new(Sink::default());
}

pub(in crate::ui) fn fits(deck: Rect, density: UiDensity) -> bool {
    deck.height >= MIN_DECK_ROWS && player_deck::legend_slot_width(deck, density) >= MIN_SLOT_W
}

pub(in crate::ui) fn begin_frame(capture: bool) {
    SINK.with(|s| {
        let mut s = s.borrow_mut();
        s.capture = capture;
        s.hints.clear();
        s.hits.clear();
    });
}

pub(in crate::ui) fn record_hit(rect: Rect, key: &str) {
    if rect.width == 0 || rect.height == 0 || key.is_empty() {
        return;
    }
    SINK.with(|s| {
        s.borrow_mut().hits.push((rect, key.to_owned()));
    });
}

pub(in crate::ui) fn take_hits() -> Vec<(Rect, String)> {
    SINK.with(|s| std::mem::take(&mut s.borrow_mut().hits))
}

/// Returns the hints the border should still draw: all of them when the legend
/// is off or the deck is too small, none once the legend has taken them.
/// The focused pane wins when a split view offers two lists.
pub(in crate::ui) fn offer<'a>(
    hints: &'a [(&'a str, &'a str)],
    focused: bool,
    deck: Rect,
    density: UiDensity,
) -> &'a [(&'a str, &'a str)] {
    SINK.with(|s| {
        let mut s = s.borrow_mut();
        if !s.capture || !fits(deck, density) {
            return hints;
        }
        if focused || s.hints.is_empty() {
            s.hints = hints
                .iter()
                .map(|&(k, l)| (k.to_owned(), l.to_owned()))
                .collect();
        }
        &[]
    })
}

pub(in crate::ui) fn take() -> Vec<Hint> {
    SINK.with(|s| std::mem::take(&mut s.borrow_mut().hints))
}
