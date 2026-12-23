//! Whether the guest is near enough the host to show the host's street
//! (also used by `objects.rs`).

/// The guest shows the host's street inside this flat distance of the host
/// (m), and stops past the second: a gap so the edge does not flicker.
const BUBBLE_IN: f32 = 250.0;
const BUBBLE_OUT: f32 = 320.0;

/// Whether the guest is near enough the host to show the host's street.
#[derive(Default)]
pub(crate) struct Bubble {
    pub(crate) inside: bool,
}

impl Bubble {
    /// Takes the flat distance to the host (`None`: unknown, outside); the
    /// new state when it changed.
    pub(crate) fn update(&mut self, dist: Option<f32>) -> Option<bool> {
        let now = match dist {
            None => false,
            Some(d) if self.inside => d <= BUBBLE_OUT,
            Some(d) => d < BUBBLE_IN,
        };
        (now != self.inside).then(|| {
            self.inside = now;
            now
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bubble_has_a_gap() {
        let mut b = Bubble::default();
        assert_eq!(b.update(Some(260.0)), None);
        assert_eq!(b.update(Some(240.0)), Some(true));
        assert_eq!(
            b.update(Some(300.0)),
            None,
            "still inside between the edges"
        );
        assert_eq!(b.update(Some(330.0)), Some(false));
        assert_eq!(
            b.update(Some(300.0)),
            None,
            "still outside between the edges"
        );
        assert_eq!(b.update(Some(10.0)), Some(true));
        assert_eq!(b.update(None), Some(false), "the host unknown: outside");
    }
}
