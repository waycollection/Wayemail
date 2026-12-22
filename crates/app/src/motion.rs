//! How things arrive: they fade in and settle, quickly, as on a Mac. Where motion is to be reduced,
//! they're simply there.

use crate::window::Key;
use std::time::{Duration, Instant};
use waykit::{Animation, AnimationElement, AnimationExt as _, ElementId, IntoElement, Styled, px};

/// A page or a list, when it's gone to.
const ARRIVE: Duration = Duration::from_millis(280);
/// Rows making room, or closing up.
const SHIFT: Duration = Duration::from_millis(260);
/// Rows move as far as this many at most, however many came or went.
const MOST: usize = 3;

/// Fast at first, then slower and slower.
fn settle(gone: f32) -> f32 {
    1. - (1. - gone.clamp(0., 1.)).powi(4)
}

/// Fades an element in as it comes to its place from `below` it. It does so once for each `id`.
pub fn arrive<E: IntoElement + Styled + 'static>(element: E, id: impl Into<ElementId>, below: f32) -> AnimationElement<E> {
    let animation = Animation::new(ARRIVE).with_easing(settle);
    element.relative().with_animation(id, animation, move |element, shown| element.opacity(shown).top(px((1. - shown) * below)))
}

/// Rows that came into a list or left it, and since when the others are on their way.
#[derive(Clone, Copy, Debug)]
pub struct Shift {
    at: usize,
    /// How many came, or if less than nothing, left.
    rows: isize,
    since: Instant,
}

impl Shift {
    /// What happened between two lists, if it's that rows in one place came or left.
    pub fn between(before: &[Key], after: &[Key]) -> Option<Self> {
        let rows = after.len() as isize - before.len() as isize;
        if rows == 0 || before.is_empty() || after.is_empty() {
            return None;
        }
        let at = before.iter().zip(after).take_while(|(one, other)| one == other).count();
        let (came, left) = (rows.max(0).unsigned_abs(), rows.min(0).unsigned_abs());
        (before[at + left..] == after[at + came..]).then(|| Self { at, rows, since: Instant::now() })
    }

    pub fn is_over(&self) -> bool {
        self.since.elapsed() >= SHIFT
    }

    /// How far a row still is from its place, in rows, and how much of it shows.
    pub fn of(&self, row: usize) -> (f32, f32) {
        self.after(row, self.since.elapsed())
    }

    fn after(&self, row: usize, elapsed: Duration) -> (f32, f32) {
        let settled = settle(elapsed.as_secs_f32() / SHIFT.as_secs_f32());
        let came = self.rows.max(0).unsigned_abs();
        if row < self.at {
            return (0., 1.);
        }
        if row < self.at + came {
            return (0., settled);
        }
        let far = self.rows.unsigned_abs().min(MOST) as f32 * -(self.rows.signum() as f32);
        (far * (1. - settled), 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(ids: &[u64]) -> Vec<Key> {
        ids.iter().map(|id| (0, *id)).collect()
    }

    fn between(before: &[u64], after: &[u64]) -> Option<(usize, isize)> {
        Shift::between(&keys(before), &keys(after)).map(|shift| (shift.at, shift.rows))
    }

    #[test]
    fn rows_that_came_or_left_are_found() {
        assert_eq!(between(&[1, 2, 3], &[1, 3]), Some((1, -1)));
        assert_eq!(between(&[1, 2, 3], &[9, 8, 1, 2, 3]), Some((0, 2)));
        assert_eq!(between(&[1, 2, 3], &[1, 2]), Some((2, -1)));
        assert_eq!(between(&[1, 2], &[1, 2, 3]), Some((2, 1)));
        // Another list, or another order: nothing to follow with the eyes.
        assert_eq!(between(&[1, 2, 3], &[4, 5]), None);
        assert_eq!(between(&[1, 2, 3], &[3, 2, 1]), None);
        assert_eq!(between(&[1, 2, 3, 4], &[2, 4]), None);
        assert_eq!(between(&[1, 2], &[1, 2]), None);
        assert_eq!(between(&[], &[1]), None);
        assert_eq!(between(&[1], &[]), None);
    }

    #[test]
    fn rows_start_where_they_were_and_end_in_their_place() {
        let gone = Shift::between(&keys(&[1, 2, 3]), &keys(&[1, 3])).unwrap();
        assert_eq!(gone.after(0, Duration::ZERO), (0., 1.));
        assert_eq!(gone.after(1, Duration::ZERO), (1., 1.));
        assert_eq!(gone.after(1, SHIFT), (0., 1.));
        let came = Shift::between(&keys(&[1, 2]), &keys(&[9, 1, 2])).unwrap();
        assert_eq!(came.after(0, Duration::ZERO), (0., 0.));
        assert_eq!(came.after(1, Duration::ZERO), (-1., 1.));
        assert_eq!(came.after(0, SHIFT * 2), (0., 1.));
        // Not across the whole window.
        let many = Shift::between(&keys(&(0..50).collect::<Vec<_>>()), &keys(&[0, 1])).unwrap();
        assert_eq!(many.after(2, Duration::ZERO), (3., 1.));
    }
}
