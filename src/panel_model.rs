use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

pub(crate) fn panel_bounds(work_area: Rect) -> Rect {
    let width = (work_area.width * 85 / 100).max(1);
    let height = (work_area.height * 66 / 100).max(1);
    Rect {
        x: work_area.x + (work_area.width - width) / 2,
        y: work_area.y + (work_area.height - height) / 2,
        width,
        height,
    }
}

pub(crate) fn matches_query(name: &str, query: &str) -> bool {
    let name: String = name.to_lowercase().nfc().collect();
    let query: String = query.to_lowercase().nfc().collect();
    query.split_whitespace().all(|term| name.contains(term))
}

pub(crate) enum Move {
    Left,
    Right,
    Up,
    Down,
}

pub(crate) fn move_selection(
    selected: Option<usize>,
    movement: Move,
    count: usize,
    columns: usize,
) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(index) = selected else {
        return Some(0);
    };
    let columns = columns.max(1);
    let index = index.min(last);
    let column = index % columns;
    Some(match movement {
        Move::Left if column > 0 => index - 1,
        Move::Right if column + 1 < columns => (index + 1).min(last),
        Move::Up if index >= columns => index - columns,
        Move::Down if index / columns < last / columns => (index + columns).min(last),
        _ => index,
    })
}

#[derive(Default)]
pub(crate) struct Visibility {
    pub(crate) expanded: bool,
    pub(crate) window_shown: bool,
    pending_hide: Option<u64>,
    sequence: u64,
}

impl Visibility {
    pub(crate) fn open(&mut self) {
        self.expanded = true;
        self.window_shown = true;
        self.pending_hide = None;
    }

    pub(crate) fn close(&mut self) -> Option<u64> {
        if !self.expanded {
            return None;
        }
        self.expanded = false;
        self.sequence = self.sequence.wrapping_add(1);
        self.pending_hide = Some(self.sequence);
        self.pending_hide
    }

    pub(crate) fn finish_hide(&mut self, sequence: u64) -> bool {
        if self.pending_hide != Some(sequence) {
            return false;
        }
        self.pending_hide = None;
        self.window_shown = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_inside_a_monitor_left_of_the_primary() {
        assert_eq!(
            panel_bounds(Rect {
                x: -1920,
                y: 20,
                width: 1920,
                height: 1040
            }),
            Rect {
                x: -1776,
                y: 197,
                width: 1632,
                height: 686
            },
        );
    }

    #[test]
    fn search_ignores_case_whitespace_and_accepts_thai() {
        assert!(matches_query("เอกสาร Project.PDF", " PROJECT เอกสาร "));
        assert!(matches_query("เอกสาร", " "));
        assert!(!matches_query("เอกสาร Project.PDF", "project money"));
    }

    #[test]
    fn search_matches_equivalent_accented_names() {
        assert!(matches_query("Cafe\u{301}.txt", "CAFÉ"));
    }

    #[test]
    fn navigation_handles_empty_results_and_a_partial_last_row() {
        assert_eq!(move_selection(None, Move::Down, 0, 3), None);
        assert_eq!(move_selection(None, Move::Down, 5, 3), Some(0));
        assert_eq!(move_selection(Some(2), Move::Down, 5, 3), Some(4));
        assert_eq!(move_selection(Some(4), Move::Down, 5, 3), Some(4));
        assert_eq!(move_selection(Some(3), Move::Left, 5, 3), Some(3));
        assert_eq!(move_selection(Some(4), Move::Up, 5, 3), Some(1));
    }

    #[test]
    fn a_scheduled_hide_cannot_dismiss_a_reopened_panel() {
        let mut visibility = Visibility::default();
        visibility.open();
        let first_hide = visibility.close().unwrap();
        visibility.open();
        assert!(!visibility.finish_hide(first_hide));
        let second_hide = visibility.close().unwrap();
        assert!(!visibility.finish_hide(first_hide));
        assert!(visibility.finish_hide(second_hide));
        assert!(!visibility.finish_hide(second_hide));
    }
}
