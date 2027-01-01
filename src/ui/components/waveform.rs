//! The moving wave that shows that Micropop is listening, and how loud it hears the owner.

use std::cell::Cell;
use std::f64::consts::{PI, TAU};

use objc2::rc::{Retained, Weak};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBezierPath, NSColor, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::motion::{FRAME, Ticker, gradient, is_reduced};
use crate::level::Level;

const BARS: u32 = 30;
const BAR_WIDTH: f64 = 3.0;
const GAP: f64 = 3.0;
/// As high as the buttons that take its place, so that the pop-up keeps its size.
const HEIGHT: f64 = 24.0;
const WIDTH: f64 = BARS as f64 * (BAR_WIDTH + GAP) - GAP;

/// How much of the way to a louder sound one picture goes, and to a quieter one.
const RISE: f64 = 0.5;
const FALL: f64 = 0.14;

/// One bar of a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bar {
    height: f64,
    opacity: f64,
}

/// The movement, apart from drawing it.
#[derive(Debug, Clone, Copy, Default)]
struct Wave {
    /// Seconds since listening began. It stands still if the owner wants less motion.
    time: f64,
    /// The level as shown: it follows the real one softly.
    loudness: f64,
}

impl Wave {
    fn advance(&mut self, level: f64, still: bool) {
        let speed = if level > self.loudness { RISE } else { FALL };
        self.loudness += (level - self.loudness) * speed;
        if !still {
            self.time += FRAME;
        }
    }

    /// The bar at `place`, from 0 at the left to 1 at the right.
    fn bar(&self, place: f64) -> Bar {
        // Two waves that drift against each other never look the same twice.
        let ripple = 0.5
            + 0.3 * (TAU * (self.time - 2.9 * place)).sin()
            + 0.2 * (TAU * (1.55 * self.time + 5.7 * place)).sin();
        let swell = (PI * place).sin().powf(0.7);
        // In silence a soft light wanders along the dots.
        let glow = 0.45 + 0.25 * (TAU * (0.4 * self.time - 1.2 * place)).sin();
        Bar {
            height: BAR_WIDTH + (HEIGHT - BAR_WIDTH) * self.loudness * swell * ripple,
            opacity: glow + (1.0 - glow) * self.loudness,
        }
    }
}

struct Ivars {
    level: Level,
    /// `None` while the microphone is not on: the dots are gray and still.
    wave: Cell<Option<Wave>>,
}

define_class!(
    // SAFETY: NSView's subclassing rules are kept: `drawRect:` only draws. WaveView does not
    // implement Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct WaveView;

    impl WaveView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }
    }
);

impl WaveView {
    fn new(mtm: MainThreadMarker, level: Level) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            level,
            wave: Cell::new(None),
        });
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, HEIGHT));
        // SAFETY: this is NSView's designated initialiser with the argument type it takes.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn advance(&self) {
        let Some(mut wave) = self.ivars().wave.get() else {
            return;
        };
        wave.advance(f64::from(self.ivars().level.take()), is_reduced());
        self.show(Some(wave));
    }

    fn show(&self, wave: Option<Wave>) {
        self.ivars().wave.set(wave);
        self.setNeedsDisplay(true);
    }

    fn draw(&self) {
        let wave = self.ivars().wave.get();
        for index in 0..BARS {
            let place = (f64::from(index) + 0.5) / f64::from(BARS);
            let (height, color) = if let Some(wave) = wave {
                let Bar { height, opacity } = wave.bar(place);
                (height, gradient(place, opacity))
            } else {
                (BAR_WIDTH, NSColor::tertiaryLabelColor())
            };
            color.setFill();
            let x = f64::from(index) * (BAR_WIDTH + GAP);
            let rect = NSRect::new(
                NSPoint::new(x, (HEIGHT - height) / 2.0),
                NSSize::new(BAR_WIDTH, height),
            );
            let round = BAR_WIDTH / 2.0;
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, round, round).fill();
        }
    }
}

/// What the wave does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Motion {
    /// It is not shown.
    Hidden,
    /// It waits for the microphone.
    Resting,
    /// It follows the voice.
    Moving,
}

/// The wave, which costs nothing unless it moves.
pub(in crate::ui) struct Waveform {
    view: Retained<WaveView>,
    ticker: Ticker,
}

impl Waveform {
    /// A hidden wave that shows this level.
    pub(in crate::ui) fn new(mtm: MainThreadMarker, level: Level) -> Self {
        let view = WaveView::new(mtm, level);
        view.widthAnchor()
            .constraintEqualToConstant(WIDTH)
            .setActive(true);
        view.heightAnchor()
            .constraintEqualToConstant(HEIGHT)
            .setActive(true);
        view.setHidden(true);
        Self {
            view,
            ticker: Ticker::default(),
        }
    }

    pub(in crate::ui) fn set(&self, motion: Motion) {
        self.view.setHidden(motion == Motion::Hidden);
        if motion != Motion::Moving {
            self.stop();
        } else if !self.ticker.is_running() {
            // Whatever was heard before is over.
            let _ = self.view.ivars().level.take();
            self.view.show(Some(Wave::default()));
            let view = Weak::from_retained(&self.view);
            self.ticker.start(self.view.mtm(), move || {
                if let Some(view) = view.load() {
                    view.advance();
                }
            });
        }
    }

    fn stop(&self) {
        self.ticker.stop();
        self.view.show(None);
    }

    /// The view to put in a layout.
    pub(in crate::ui) fn view(&self) -> &NSView {
        &self.view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wave after a while at this level.
    fn after(level: f64, frames: usize) -> Wave {
        let mut wave = Wave::default();
        for _ in 0..frames {
            wave.advance(level, false);
        }
        wave
    }

    fn bars(wave: Wave) -> Vec<Bar> {
        (0..BARS)
            .map(|index| wave.bar((f64::from(index) + 0.5) / f64::from(BARS)))
            .collect()
    }

    #[test]
    fn silence_is_a_row_of_dots_that_still_glows() {
        let (one, other) = (bars(after(0.0, 10)), bars(after(0.0, 25)));
        for bar in one.iter().chain(&other) {
            assert!((bar.height - BAR_WIDTH).abs() < 0.01);
            assert!((0.15..0.75).contains(&bar.opacity));
        }
        assert_ne!(one, other);
    }

    #[test]
    fn a_voice_raises_the_bars_and_they_always_fit() {
        for frames in 1..200 {
            let heights: Vec<_> = bars(after(1.0, frames)).iter().map(|b| b.height).collect();
            assert!(heights.iter().all(|h| (BAR_WIDTH..=HEIGHT).contains(h)));
            assert!(frames < 5 || heights.iter().any(|height| *height > HEIGHT * 0.6));
        }
    }

    #[test]
    fn it_rises_faster_than_it_falls() {
        let mut wave = after(1.0, 3);
        assert!(wave.loudness > 0.8);
        for _ in 0..3 {
            wave.advance(0.0, false);
        }
        assert!(wave.loudness > 0.4);
    }

    #[test]
    fn with_reduced_motion_only_the_voice_moves_it() {
        let mut wave = Wave::default();
        wave.advance(0.0, true);
        assert_eq!(bars(wave), bars(Wave::default()));
        wave.advance(1.0, true);
        assert_ne!(bars(wave), bars(Wave::default()));
    }
}
