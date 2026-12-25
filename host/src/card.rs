//! F9 -> one card insert per physical press.
//!
//! Run B saw 4 inserts for one press: the key's state toggled while held (key repeat arriving as release + press
//! pairs). A press counts only when the key was up for at least `DEBOUNCE_S`; repeats and chatter count nothing.

pub const DEBOUNCE_S: f64 = 0.3;

#[derive(Default)]
pub struct CardKey {
    down: bool,
    released_at: Option<f64>,
}

impl CardKey {
    /// Feeds one key event at time `t` (seconds); true when it is a new physical press.
    pub fn event(&mut self, pressed: bool, repeat: bool, t: f64) -> bool {
        if !pressed {
            if self.down {
                self.down = false;
                self.released_at = Some(t);
            }
            return false;
        }
        let was_down = std::mem::replace(&mut self.down, true);
        !repeat && !was_down && self.released_at.is_none_or(|r| t - r >= DEBOUNCE_S)
    }
}

#[cfg(test)]
mod tests {
    use super::CardKey;

    fn pulses(events: &[(bool, bool, f64)]) -> usize {
        let mut k = CardKey::default();
        events.iter().filter(|&&(p, r, t)| k.event(p, r, t)).count()
    }

    #[test]
    fn one_press_one_pulse() {
        // down, repeat, repeat, up
        assert_eq!(
            pulses(&[
                (true, false, 0.0),
                (true, true, 0.5),
                (true, true, 0.53),
                (false, false, 0.6)
            ]),
            1
        );
        // repeat arriving as release + press pairs (run B: 0.82 s, then ~0.15 s apart), then a real second press
        let chatter = [
            (true, false, 0.0),
            (false, false, 0.80),
            (true, false, 0.82),
            (false, false, 0.97),
            (true, false, 0.99),
            (false, false, 1.10),
            (true, false, 3.0),
            (false, false, 3.1),
        ];
        assert_eq!(pulses(&chatter), 2);
    }
}
