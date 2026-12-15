//! The headless backend (`backend = none`): accepts everything, shows
//! nothing. It still resolves output selections and calls `render` once per
//! distinct scale, so daemon tests exercise the same code paths and can read
//! [`Overlay::showing_on`](crate::Overlay::showing_on).

use std::rc::Rc;

use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;

use crate::env::EnvironmentInfo;
use crate::options::Target;
use crate::select::{Selection, select};

/// State of the headless backend.
#[derive(Debug)]
pub(crate) struct Headless {
    outputs: Vec<OutputInfo>,
    /// One cached frame per shown output (memory is released on hide, like
    /// the real backends).
    shown: Vec<(String, Rc<Frame>)>,
    env: EnvironmentInfo,
}

impl Headless {
    pub(crate) fn new(outputs: Vec<OutputInfo>) -> Self {
        let outputs = if outputs.is_empty() {
            vec![OutputInfo {
                name: "HEADLESS-1".into(),
                description: "Horalux headless output".into(),
                width: 1920,
                height: 1080,
                scale: 1.0,
                primary: true,
                ..OutputInfo::default()
            }]
        } else {
            outputs
        };
        let mut env = EnvironmentInfo::from_vars();
        env.backend = Some("none");
        Self { outputs, shown: Vec::new(), env }
    }

    pub(crate) fn outputs(&self) -> Vec<OutputInfo> {
        self.outputs.clone()
    }

    pub(crate) fn environment(&self) -> EnvironmentInfo {
        self.env.clone()
    }

    pub(crate) fn present(&mut self, target: &Target, render: &mut dyn FnMut(Scale) -> Frame) {
        let indices = match select(&target.output, &self.outputs, false) {
            Selection::Outputs(v) => v,
            Selection::CompositorChoice => vec![0],
        };
        let mut frames: Vec<(Scale, Rc<Frame>)> = Vec::new();
        self.shown.clear();
        for i in indices {
            let Some(o) = self.outputs.get(i) else { continue };
            let scale = Scale::from_f64(o.scale);
            let frame = match frames.iter().find(|(s, _)| *s == scale) {
                Some((_, f)) => Rc::clone(f),
                None => {
                    let f = Rc::new(render(scale));
                    frames.push((scale, Rc::clone(&f)));
                    f
                }
            };
            if !frame.is_empty() {
                self.shown.push((o.name.clone(), frame));
            }
        }
    }

    pub(crate) fn hide(&mut self) {
        self.shown = Vec::new();
    }

    pub(crate) fn showing_on(&self) -> Vec<String> {
        self.shown.iter().map(|(n, _)| n.clone()).collect()
    }
}
