//! The division of the caller's memory budget over the working buffers.

use memory_budget::reader::{MemoryBudget, MemoryBudgetError};

use crate::document::Machine;

/// How a reader divides its [`MemoryBudget`], in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct MemoryPlan {
    /// The input buffer before the source has filled it.
    pub(crate) first_input: usize,
    /// The size up to which reads that fill the input buffer double it.
    pub(crate) max_input: usize,
    /// The most the tables of repeated IRIs may take.
    pub(crate) terms: usize,
}

impl MemoryPlan {
    /// The smallest budget: a 512-byte input buffer and no IRI tables.
    pub(crate) const MINIMUM: MemoryBudget = MemoryBudget::new(512);
    /// The first input buffer and full IRI tables.
    pub(crate) const DEFAULT: MemoryBudget =
        MemoryBudget::new(Self::FIRST_INPUT + Machine::MAX_TERM_BYTES);
    /// The division of [`Self::DEFAULT`].
    pub(crate) const DEFAULT_PLAN: Self = Self {
        first_input: Self::FIRST_INPUT,
        max_input: Self::FIRST_INPUT,
        terms: Machine::MAX_TERM_BYTES,
    };

    /// The first buffer, whatever the budget, so that a small document or a
    /// slow source never pays for a large one.
    const FIRST_INPUT: usize = 8192;
    /// Smaller IRI tables cost more time than they save.
    const MIN_TERMS: usize = 32 * 1024;

    /// Divide `budget`, refused below [`Self::MINIMUM`].
    ///
    /// The input buffer gets everything until half of the budget is enough
    /// for useful IRI tables, and then the other half and what full tables
    /// leave. The default keeps its own division.
    pub(crate) const fn try_new(budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        let bytes = match budget.at_least(Self::MINIMUM) {
            Ok(budget) => budget.bytes(),
            Err(error) => return Err(error),
        };
        if bytes == Self::DEFAULT.bytes() {
            return Ok(Self::DEFAULT_PLAN);
        }
        let terms = match bytes / 2 {
            half if half < Self::MIN_TERMS => 0,
            half if half < Machine::MAX_TERM_BYTES => half,
            _ => Machine::MAX_TERM_BYTES,
        };
        let max_input = bytes - terms;
        Ok(Self {
            first_input: if max_input < Self::FIRST_INPUT {
                max_input
            } else {
                Self::FIRST_INPUT
            },
            max_input,
            terms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Machine, MemoryBudget, MemoryPlan};

    fn plan(bytes: usize) -> (usize, usize, usize) {
        let plan = MemoryPlan::try_new(MemoryBudget::new(bytes)).unwrap();
        (plan.first_input, plan.max_input, plan.terms)
    }

    #[test]
    fn a_budget_below_the_minimum_is_refused() {
        let error = MemoryPlan::try_new(MemoryBudget::new(511)).unwrap_err();
        assert_eq!(error.requested().bytes(), 511);
        assert_eq!(error.minimum(), MemoryPlan::MINIMUM);
    }

    #[test]
    fn budgets_are_divided_between_input_and_iris() {
        const KIB: usize = 1024;
        assert_eq!(plan(512), (512, 512, 0));
        assert_eq!(plan(8 * KIB), (8 * KIB, 8 * KIB, 0));
        assert_eq!(plan(64 * KIB - 1), (8 * KIB, 64 * KIB - 1, 0));
        assert_eq!(plan(64 * KIB), (8 * KIB, 32 * KIB, 32 * KIB));
        let full = Machine::MAX_TERM_BYTES;
        assert_eq!(plan(3 * full), (8 * KIB, 2 * full, full));
    }

    #[test]
    fn the_default_budget_is_the_default_plan() {
        let plan = MemoryPlan::try_new(MemoryPlan::DEFAULT).unwrap();
        assert_eq!(plan, MemoryPlan::DEFAULT_PLAN);
    }
}
