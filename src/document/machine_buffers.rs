//! The machine's allocations, apart from any document.

use super::Machine;
use super::bases::Bases;
use super::element_names::ElementNames;
use super::frame::Frame;
use super::terms::{TermBuffers, Terms};
use crate::Config;

/// What a [`Machine`] hands to the next document.
#[derive(Default)]
pub(crate) struct MachineBuffers {
    /// Empty.
    frames: Vec<Frame>,
    terms: TermBuffers,
}

impl MachineBuffers {
    /// The most open elements that room is kept for.
    const MAX_FRAMES: usize = 16;
}

impl Machine {
    /// The most bytes the tables of repeated IRIs can take.
    pub(crate) const MAX_TERM_BYTES: usize = Terms::MAX_BYTES;

    /// Read a document in the allocations of `buffers`.
    pub(crate) fn new(config: Config, buffers: MachineBuffers) -> Self {
        Self {
            terms: Terms::new(config.max_prefixes, config.memory.terms, buffers.terms),
            bases: Bases::new(config.base.clone()),
            config,
            root_found: false,
            frames: buffers.frames,
            axiom_nodes: 0,
            element_names: ElementNames::default(),
            output: None,
        }
    }

    pub(crate) fn into_buffers(self) -> MachineBuffers {
        let mut frames = self.frames;
        frames.clear();
        frames.shrink_to(MachineBuffers::MAX_FRAMES);
        MachineBuffers {
            frames,
            terms: self.terms.into_buffers(),
        }
    }
}
