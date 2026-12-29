//! Data-range arity in OWL/XML (OWL 2 §7, §8.4).
//!
//! OWL/XML spells an n-ary datatype by its IRI alone; the number of
//! data properties in `DataSomeValuesFrom`/`DataAllValuesFrom` gives its
//! arity. The document machine builds every range as unary and then lifts it to the
//! property count here.

use owl_structural_model::{DataArity, DataRange, OperandSet};

use crate::{ElementProblem, Error};

/// The error for a range of single values below more than one property.
fn unary(arity: DataArity) -> Error {
    ElementProblem::UnaryDataRange {
        properties: arity.get(),
    }
    .into()
}

/// Lift a range parsed as unary to the arity of its restriction.
pub(super) trait DataRangeArity: Sized {
    /// Return the range at `properties` arity; one property keeps it unary.
    fn at_property_count(self, properties: usize) -> Result<Self, Error>;
}

impl DataRangeArity for DataRange {
    fn at_property_count(self, properties: usize) -> Result<Self, Error> {
        let arity = DataArity::try_new(properties)
            .map_err(|_| Error::too_few("data properties", 1, properties))?;
        if arity.is_unary() {
            return Ok(self);
        }
        self.lift(arity)
    }
}

trait LiftArity: Sized {
    fn lift(self, arity: DataArity) -> Result<Self, Error>;
}

impl LiftArity for DataRange {
    fn lift(self, arity: DataArity) -> Result<Self, Error> {
        match self {
            Self::Datatype(datatype) => {
                Self::nary_datatype(datatype, arity).map_err(|_| unary(arity))
            }
            Self::NaryDatatype { .. } if self.arity() == arity => Ok(self),
            Self::DataIntersectionOf(operands) => {
                Self::data_intersection_of(lift_operands(operands, arity)?)
                    .map_err(|_| unary(arity))
            }
            Self::DataUnionOf(operands) => {
                Self::data_union_of(lift_operands(operands, arity)?).map_err(|_| unary(arity))
            }
            Self::DataComplementOf(operand) => Ok(Self::data_complement_of(operand.lift(arity)?)),
            Self::NaryDatatype { .. } | Self::DataOneOf(_) | Self::DatatypeRestriction { .. } => {
                Err(unary(arity))
            }
        }
    }
}

fn lift_operands(
    operands: OperandSet<DataRange, 2>,
    arity: DataArity,
) -> Result<Vec<DataRange>, Error> {
    // bounded: operands of one data range, already admitted by the reader's
    // element budget.
    operands
        .as_slice()
        .iter()
        .cloned()
        .map(|operand| operand.lift(arity))
        .collect()
}
