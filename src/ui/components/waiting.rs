//! The moving dots that show that an answer is on its way.

use std::cell::Cell;
use std::f64::consts::TAU;

use objc2::rc::{Retained, Weak};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSAccessibility, NSBezierPath, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize, ns_string};

use super::motion::{FRAME, Ticker, gradient, is_reduced};

const DOTS: u32 = 3;
const DOT: f64 = 7.0;
const GAP: f64 = 5.0;
/// How far a dot rises.
const RISE: f64 = 5.0;
const HEIGHT: f64 = 20.0;
const WIDTH: f64 = DOTS as f64 * (DOT + GAP) - GAP;
/// Seconds from one rise of a dot to its next.
const ROUND: f64 = 1.2;

/// One dot of a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Dot {
    lift: f64,
    opacity: f64,
}

/// The dot at `place`, from 0 at the left to 1 at the right, after this many seconds. With less
/// motion the dots only glow, one after the other.
fn dot(place: f64, time: f64, still: bool) -> Dot {
    let swing = (TAU * (time / ROUND - 0.3 * place)).sin().max(0.0);
    Dot {
        lift: if still { 0.0 } else { RISE * swing },
        opacity: 0.35 + 0.65 * swing,
    }
}

define_class!(
    // SAFETY: NSView's subclassing rules are kept: `drawRect:` only draws. DotsView does not
    // implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<f64>]
    struct DotsView;

    impl DotsView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }
    }
);

impl DotsView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Cell::new(0.0));
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, HEIGHT));
        // SAFETY: this is NSView's designated initialiser with the argument type it takes.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn show(&self, time: f64) {
        self.ivars().set(time);
        self.setNeedsDisplay(true);
    }

    fn draw(&self) {
        let (time, still) = (self.ivars().get(), is_reduced());
        for index in 0..DOTS {
            let place = f64::from(index) / f64::from(DOTS - 1);
            let Dot { lift, opacity } = dot(place, time, still);
            gradient(place, opacity).setFill();
            let corner = NSPoint::new(
                f64::from(index) * (DOT + GAP),
                (HEIGHT - DOT - RISE) / 2.0 + lift,
            );
            let circle = NSRect::new(corner, NSSize::new(DOT, DOT));
            NSBezierPath::bezierPathWithOvalInRect(circle).fill();
        }
    }
}

/// The dots, which move only while they are shown.
pub(in crate::ui) struct Waiting {
    view: Retained<DotsView>,
    ticker: Ticker,
}

impl Waiting {
    pub(in crate::ui) fn new(mtm: MainThreadMarker) -> Self {
        let view = DotsView::new(mtm);
        for (side, length) in [(view.widthAnchor(), WIDTH), (view.heightAnchor(), HEIGHT)] {
            side.constraintEqualToConstant(length).setActive(true);
        }
        view.setAccessibilityElement(true);
        view.setAccessibilityLabel(Some(ns_string!("Waiting for the answer")));
        Self {
            view,
            ticker: Ticker::default(),
        }
    }

    pub(in crate::ui) fn set(&self, waiting: bool) {
        if !waiting {
            self.ticker.stop();
        } else if !self.ticker.is_running() {
            self.view.show(0.0);
            let view = Weak::from_retained(&self.view);
            self.ticker.start(self.view.mtm(), move || {
                if let Some(view) = view.load() {
                    view.show(view.ivars().get() + FRAME);
                }
            });
        }
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dots_rise_one_after_the_other_and_stay_in_their_space() {
        let highest = |place| {
            (0..36_u32)
                .map(|frame| f64::from(frame) * FRAME)
                .max_by(|a, b| {
                    dot(place, *a, false)
                        .lift
                        .total_cmp(&dot(place, *b, false).lift)
                })
                .unwrap()
        };
        assert!(highest(0.0) < highest(0.5) && highest(0.5) < highest(1.0));
        for frame in 0..100_u32 {
            let Dot { lift, opacity } = dot(0.5, f64::from(frame) * FRAME, false);
            assert!((0.0..=RISE).contains(&lift));
            assert!((0.3..=1.0).contains(&opacity));
        }
    }

    #[test]
    fn with_less_motion_the_dots_only_glow() {
        let dots = [0.0, 0.2, 0.4].map(|time| dot(0.0, time, true));
        assert!(dots.iter().all(|dot| dot.lift <= 0.0));
        assert!(dots[1].opacity > dots[0].opacity);
    }
}
