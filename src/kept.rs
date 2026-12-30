//! Which crystals are hidden and where a look meets them, a port of KeptCrystals.java. It calls nothing of the
//! game, so it can be tested.

use std::collections::VecDeque;

/// Only reached when no block action followed the hit, so no acknowledgement can tell a rejected hit apart. Counted
/// in client ticks rather than time, so a stalled client or another tick rate shows the crystal on the same tick.
const HIDDEN_TICKS: i64 = 30;

/// An action the server batched with another never gets an acknowledgement of its own. After this long none is
/// still on its way.
const ACK_LOST_TICKS: i64 = 100;

/// A crystal, where it stands, and whether it is out of the way right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place<E> {
    pub crystal: E,
    pub home: [f64; 3],
    pub moved: bool,
}

struct Kept<E> {
    place: Place<E>,
    kept_at: i64,
    /// How many acknowledgements may still be for something older than the hit, plus the one that is not.
    acks_left: usize,
}

pub struct KeptCrystals<E> {
    kept: Vec<Kept<E>>,
    ticks: i64,
    /// When each block action the server has not acknowledged yet was sent.
    unanswered: VecDeque<i64>,
}

impl<E: Copy + PartialEq> KeptCrystals<E> {
    pub const fn new() -> Self {
        Self {
            kept: Vec::new(),
            ticks: 0,
            unanswered: VecDeque::new(),
        }
    }

    fn find(&self, crystal: E) -> Option<&Kept<E>> {
        self.kept.iter().find(|kept| kept.place.crystal == crystal)
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    pub fn is_hidden(&self, crystal: E) -> bool {
        self.find(crystal).is_some()
    }

    pub fn is_hidden_since_this_tick(&self, crystal: E) -> bool {
        self.find(crystal)
            .is_some_and(|kept| kept.kept_at == self.ticks)
    }

    /// Striking a hidden crystal again does not hide it for longer.
    pub fn keep(&mut self, crystal: E, home: [f64; 3]) {
        if self.is_hidden(crystal) {
            return;
        }

        self.kept.push(Kept {
            place: Place {
                crystal,
                home,
                moved: false,
            },
            kept_at: self.ticks,
            acks_left: self.unanswered.len() + 1,
        });
    }

    /// The head of a client tick: a crystal kept during a tick stays hidden for that tick and the 29 after it.
    /// Gives the crystals whose time is up.
    #[must_use]
    pub fn ticked(&mut self) -> Vec<Place<E>> {
        self.ticks += 1;
        while self
            .unanswered
            .front()
            .is_some_and(|sent| self.ticks - sent >= ACK_LOST_TICKS)
        {
            self.unanswered.pop_front();
        }

        let since = self.ticks - HIDDEN_TICKS;
        self.release(|kept| kept.kept_at <= since)
    }

    /// A packet the server will acknowledge went out.
    pub fn block_action_sent(&mut self) {
        self.unanswered.push_back(self.ticks);
    }

    /// The server sends a removal while it handles the hit, and an acknowledgement only after every packet before
    /// it. The acknowledgement's own number cannot be read, but each one answers at least one more action, so after
    /// one more than were unanswered at the hit, the hit has been handled too. Gives the crystals still here then.
    #[must_use]
    pub fn acknowledged(&mut self) -> Vec<Place<E>> {
        self.unanswered.pop_front();
        for kept in &mut self.kept {
            kept.acks_left -= 1;
        }
        self.release(|kept| kept.acks_left == 0)
    }

    fn release(&mut self, done: impl Fn(&Kept<E>) -> bool) -> Vec<Place<E>> {
        let released = self
            .kept
            .iter()
            .filter(|kept| done(kept))
            .map(|kept| kept.place)
            .collect();
        self.kept.retain(|kept| !done(kept));
        released
    }

    pub fn places(&self) -> Vec<Place<E>> {
        self.kept.iter().map(|kept| kept.place).collect()
    }

    /// Notes where a crystal is now.
    pub fn update(&mut self, place: Place<E>) {
        if let Some(kept) = self
            .kept
            .iter_mut()
            .find(|kept| kept.place.crystal == place.crystal)
        {
            kept.place = place;
        }
    }

    /// The server removed it.
    pub fn forget(&mut self, crystal: E) {
        self.kept.retain(|kept| kept.place.crystal != crystal);
    }

    pub fn clear(&mut self) {
        self.kept.clear();
        self.unanswered.clear();
    }
}

/// The box of an end crystal standing at `home`.
pub fn crystal_box(home: [f64; 3]) -> [[f64; 3]; 2] {
    let [x, y, z] = home;
    [[x - 1.0, y, z - 1.0], [x + 1.0, y + 2.0, z + 1.0]]
}

/// How far along the look `direction` (length 1) the box is met: 0 from inside it, `None` if it is missed.
pub fn distance_to_box(eye: [f64; 3], direction: [f64; 3], bounds: [[f64; 3]; 2]) -> Option<f64> {
    let (mut enter, mut leave) = (0.0_f64, f64::INFINITY);
    for axis in 0..3 {
        let (low, high) = (bounds[0][axis] - eye[axis], bounds[1][axis] - eye[axis]);
        if direction[axis].abs() < 1.0e-9 {
            if low > 0.0 || high < 0.0 {
                return None;
            }
            continue;
        }

        let (a, b) = (low / direction[axis], high / direction[axis]);
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
    }
    (enter <= leave).then_some(enter)
}

/// Entity.calculateViewVector, with the steps of Mth.sin, so it is the look the game picks along.
pub fn view_vector([yaw, pitch]: [f32; 2]) -> [f64; 3] {
    const SCALE: f64 = 10_430.378_350_470_453;
    let entry = |at: f64| (((at as i64) & 65535) as f64 / SCALE).sin() as f32;
    let sin = |angle: f32| entry(f64::from(angle) * SCALE);
    let cos = |angle: f32| entry(f64::from(angle) * SCALE + 16384.0);

    let pitch = pitch * (std::f32::consts::PI / 180.0);
    let yaw = -yaw * (std::f32::consts::PI / 180.0);
    [
        f64::from(sin(yaw) * cos(pitch)),
        f64::from(-sin(pitch)),
        f64::from(cos(yaw) * cos(pitch)),
    ]
}

/// The crystals a look meets, nearest first, with their distances. Those out of reach or past `behind` are left out.
pub fn line<E: Copy>(
    places: &[Place<E>],
    eye: [f64; 3],
    direction: [f64; 3],
    reach: f64,
    behind: Option<f64>,
) -> Vec<(E, f64)> {
    let mut line: Vec<_> = places
        .iter()
        .filter_map(|place| {
            let distance = distance_to_box(eye, direction, crystal_box(place.home))?;
            Some((place.crystal, distance))
        })
        .filter(|&(_, distance)| distance < reach && behind.is_none_or(|behind| distance < behind))
        .collect();
    line.sort_by(|a, b| a.1.total_cmp(&b.1));
    line
}

pub fn along(eye: [f64; 3], direction: [f64; 3], distance: f64) -> [f64; 3] {
    std::array::from_fn(|axis| eye[axis] + direction[axis] * distance)
}

pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3)
        .map(|axis| (a[axis] - b[axis]).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// The point of the box nearest to the eye.
pub fn nearest_point(eye: [f64; 3], bounds: [[f64; 3]; 2]) -> [f64; 3] {
    std::array::from_fn(|axis| eye[axis].clamp(bounds[0][axis], bounds[1][axis]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: [f64; 3] = [0.5, 64.0, 0.5];

    fn names(places: &[Place<u32>]) -> Vec<u32> {
        places.iter().map(|place| place.crystal).collect()
    }

    #[test]
    fn hidden_for_the_tick_of_the_hit_and_the_29_after_it() {
        let mut kept = KeptCrystals::new();
        assert!(kept.ticked().is_empty());
        kept.keep(1, HOME);
        for _ in 0..29 {
            assert!(kept.is_hidden(1));
            assert!(kept.ticked().is_empty());
        }
        assert!(kept.is_hidden(1));
        assert_eq!(names(&kept.ticked()), [1]);
        assert!(!kept.is_hidden(1) && kept.is_empty());
    }

    #[test]
    fn a_second_hit_does_not_hide_for_longer() {
        let mut kept = KeptCrystals::new();
        kept.keep(1, HOME);
        for _ in 0..20 {
            assert!(kept.ticked().is_empty());
        }
        kept.keep(1, HOME);
        for _ in 0..9 {
            assert!(kept.ticked().is_empty());
        }
        assert_eq!(names(&kept.ticked()), [1]);
    }

    #[test]
    fn hidden_since_this_tick_only_until_the_next() {
        let mut kept = KeptCrystals::new();
        kept.keep(1, HOME);
        assert!(kept.is_hidden_since_this_tick(1));
        assert!(kept.ticked().is_empty());
        assert!(!kept.is_hidden_since_this_tick(1) && kept.is_hidden(1));
    }

    #[test]
    fn an_answer_to_a_later_action_shows_the_crystal() {
        let mut kept = KeptCrystals::new();
        kept.keep(1, HOME);
        kept.block_action_sent();
        assert_eq!(names(&kept.acknowledged()), [1]);
    }

    #[test]
    fn an_answer_to_an_earlier_action_does_not() {
        let mut kept = KeptCrystals::new();
        kept.block_action_sent();
        kept.block_action_sent();
        kept.keep(1, HOME);
        kept.block_action_sent();
        kept.keep(2, HOME);
        assert!(kept.acknowledged().is_empty());
        assert!(kept.acknowledged().is_empty());
        assert_eq!(names(&kept.acknowledged()), [1]);
        assert!(kept.is_hidden(2));
    }

    #[test]
    fn a_batched_answer_is_never_taken_for_too_much() {
        let mut kept = KeptCrystals::new();
        kept.block_action_sent();
        kept.block_action_sent();
        kept.keep(1, HOME);
        // One answer for both: the hit may still be on its way.
        assert!(kept.acknowledged().is_empty());
        assert!(kept.is_hidden(1));
    }

    #[test]
    fn lost_answers_are_forgotten_in_time() {
        let mut kept = KeptCrystals::new();
        kept.block_action_sent();
        for _ in 0..ACK_LOST_TICKS {
            assert!(kept.ticked().is_empty());
        }
        kept.keep(1, HOME);
        kept.block_action_sent();
        assert_eq!(names(&kept.acknowledged()), [1]);
    }

    #[test]
    fn an_answer_nobody_waits_for_is_harmless() {
        let mut kept = KeptCrystals::<u32>::new();
        assert!(kept.acknowledged().is_empty());
        assert!(kept.is_empty());
    }

    #[test]
    fn places_are_updated_and_forgotten() {
        let mut kept = KeptCrystals::new();
        kept.keep(1, HOME);
        let moved = Place {
            crystal: 1,
            home: [2.0, 3.0, 4.0],
            moved: true,
        };
        kept.update(moved);
        kept.update(Place { crystal: 9, ..moved });
        assert_eq!(kept.places(), [moved]);
        kept.forget(1);
        assert!(kept.is_empty());
    }

    #[test]
    fn a_look_meets_the_box_it_points_at() {
        let bounds = crystal_box(HOME);
        assert_eq!(
            distance_to_box([0.5, 65.0, -2.5], [0.0, 0.0, 1.0], bounds),
            Some(2.0)
        );
        assert_eq!(
            distance_to_box([0.5, 68.0, 0.5], [0.0, -1.0, 0.0], bounds),
            Some(2.0)
        );
        assert_eq!(
            distance_to_box([0.5, 65.0, -2.5], [0.0, 0.0, -1.0], bounds),
            None
        );
        assert_eq!(
            distance_to_box([3.0, 65.0, -2.5], [0.0, 0.0, 1.0], bounds),
            None
        );
        // From inside it is met at once.
        assert_eq!(
            distance_to_box([0.5, 65.0, 0.5], [0.0, 0.0, 1.0], bounds),
            Some(0.0)
        );
    }

    #[test]
    fn looks_point_where_the_game_says() {
        let near = |rotation, expected: [f64; 3]| {
            let look = view_vector(rotation);
            assert!(distance(look, expected) < 2e-4, "{rotation:?} looks along {look:?}");
        };
        near([0.0, 0.0], [0.0, 0.0, 1.0]);
        near([90.0, 0.0], [-1.0, 0.0, 0.0]);
        near([-90.0, 0.0], [1.0, 0.0, 0.0]);
        near([540.0, 0.0], [0.0, 0.0, -1.0]);
        near([0.0, 90.0], [0.0, -1.0, 0.0]);
        near([0.0, -30.0], [0.0, 0.5, 0.75_f64.sqrt()]);
    }

    #[test]
    fn a_line_is_sorted_and_ends_at_the_reach_or_at_what_is_nearer() {
        let place = |crystal, z| Place {
            crystal,
            home: [0.0, 64.0, z],
            moved: true,
        };
        let places = [place(1, 5.0), place(2, 3.0)];
        let look = |reach, behind| {
            line(
                &places,
                [0.0, 65.0, 0.0],
                [0.0, 0.0, 1.0],
                reach,
                behind,
            )
        };
        assert_eq!(look(5.0, None), [(2, 2.0), (1, 4.0)]);
        assert_eq!(look(3.0, None), [(2, 2.0)]);
        assert_eq!(look(5.0, Some(2.5)), [(2, 2.0)]);
        assert_eq!(look(5.0, Some(1.5)), []);
        assert_eq!(look(2.0, None), []);
    }

    #[test]
    fn points_and_distances() {
        assert_eq!(
            along([1.0, 2.0, 3.0], [0.0, 1.0, 0.0], 2.0),
            [1.0, 4.0, 3.0]
        );
        assert_eq!(distance([0.0, 0.0, 0.0], [3.0, 4.0, 0.0]), 5.0);
        assert_eq!(
            nearest_point([0.0, 70.0, 0.5], crystal_box(HOME)),
            [0.0, 66.0, 0.5]
        );
    }
}
