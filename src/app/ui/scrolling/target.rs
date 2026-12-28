use eframe::egui::Rangef;

/// How a target rect should be aligned within the viewport when scrolled into
/// view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollAlign {
    Center,
    /// Reveal with margin: scroll only the minimum amount needed to make the
    /// target visible, leaving the given pixel margin from the nearest edge.
    NearestWithMargin(f32),
    /// As [`Self::NearestWithMargin`], but a target that must be scrolled
    /// to from the end side and also fits with the view at the start goes
    /// to the start. With word wrap on, where only a wide table scrolls
    /// sideways, a caret moving into wrapped text returns the view to x = 0.
    NearestOrStart(f32),
}

impl ScrollAlign {
    /// Compute the offset adjustment along one axis needed to align `target`
    /// inside `viewport`. All values are in scroll-content coordinates (i.e.
    /// before any current scroll has been applied).
    ///
    /// Returns the new scroll offset for that axis. `current_offset` is the
    /// current scroll offset; the visible window is
    /// `[current_offset, current_offset + viewport_size)`.
    #[must_use]
    pub(crate) fn resolve(
        self,
        target: Rangef,
        viewport_size: f32,
        content_size: f32,
        current_offset: f32,
    ) -> f32 {
        let max_offset = (content_size - viewport_size).max(0.0);
        self.unbounded(target, viewport_size, current_offset)
            .clamp(0.0, max_offset)
    }

    /// How far what is on screen has to move, wherever the content ends.
    #[must_use]
    pub(crate) fn distance(self, target: Rangef, viewport_size: f32, current_offset: f32) -> f32 {
        self.unbounded(target, viewport_size, current_offset) - current_offset
    }

    fn unbounded(self, target: Rangef, viewport_size: f32, current_offset: f32) -> f32 {
        let view_min = current_offset;
        let view_max = current_offset + viewport_size;
        match self {
            ScrollAlign::Center => {
                let mid = f32::midpoint(target.min, target.max);
                mid - 0.5 * viewport_size
            }
            ScrollAlign::NearestWithMargin(margin) => {
                nearest(target, viewport_size, view_min, view_max, margin)
            }
            ScrollAlign::NearestOrStart(margin) => {
                let new = nearest(target, viewport_size, view_min, view_max, margin);
                if new < current_offset && target.max <= viewport_size - margin {
                    0.0
                } else {
                    new
                }
            }
        }
    }
}

/// The least scroll that shows `target` in the view `view_min..view_max`
/// with `margin` from its nearest edge.
fn nearest(target: Rangef, viewport_size: f32, view_min: f32, view_max: f32, margin: f32) -> f32 {
    if target.min < view_min + margin {
        target.min - margin
    } else if target.max > view_max - margin {
        target.max - viewport_size + margin
    } else {
        view_min
    }
}

/// When the scrollbar should be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ScrollbarPolicy {
    AlwaysVisible,
    #[default]
    VisibleWhenNeeded,
    Hidden,
}

#[cfg(test)]
mod tests {
    use super::{Rangef, ScrollAlign};

    #[test]
    fn nearest_or_start_returns_to_the_start_when_the_target_fits_there() {
        let resolve = |align: ScrollAlign, target: (f32, f32), current: f32| {
            align.resolve(Rangef::new(target.0, target.1), 1000.0, 3000.0, current)
        };
        let start = ScrollAlign::NearestOrStart(0.0);
        let nearest = ScrollAlign::NearestWithMargin(0.0);
        // Left of the view and within the first viewport: back to the start.
        assert_eq!(resolve(start, (300.0, 320.0), 1500.0), 0.0);
        assert_eq!(resolve(nearest, (300.0, 320.0), 1500.0), 300.0);
        // Left of the view but past the first viewport: the least scroll.
        assert_eq!(resolve(start, (1200.0, 1220.0), 1500.0), 1200.0);
        // Visible, or right of the view: as the nearest reveal.
        assert_eq!(resolve(start, (300.0, 320.0), 200.0), 200.0);
        assert_eq!(resolve(start, (2500.0, 2520.0), 200.0), 1520.0);
    }
}
