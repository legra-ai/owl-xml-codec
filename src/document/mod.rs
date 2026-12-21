//! OWL/XML document structure: the element state machine and its frames.
mod attributes;
mod bases;
mod child;
mod close;
mod close_remaining;
mod data_range_arity;
mod element_names;
mod frame;
mod intern_table;
mod machine;
mod machine_buffers;
mod operands;
mod property_axiom;
mod root;
mod terms;

pub(crate) use attributes::{check_text, xml_space};
pub(crate) use frame::{OWL, Phase};
pub(crate) use machine::Machine;
pub(crate) use machine_buffers::MachineBuffers;
