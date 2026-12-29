//! Class expression encoding.

use owl_structural_model::{BuiltInEntity, ClassExpression, DataRange, EntityKind, VocabularyTerm};

use super::encoder::Encoder;
use super::limits::WriteError;

impl Encoder<'_> {
    /// Encode an expression and those in it. Only this recurses, and it
    /// leaves the rest to others, so that a level takes little stack.
    pub(super) fn class_expression(
        &mut self,
        expression: &ClassExpression,
        depth: usize,
    ) -> Result<(), WriteError> {
        if depth > self.max_depth {
            return Err(WriteError::Unsupported("nesting depth limit"));
        }
        if let ClassExpression::Named(class) = expression {
            return self.entity(EntityKind::Class, class);
        }
        self.open_class(expression)?;
        for operand in Self::class_operands(expression) {
            self.class_expression(operand, depth + 1)?;
        }
        if let Some(range) = Self::range_operand(expression) {
            self.data_range(range, depth + 1)?;
        }
        self.close(expression.kind().functional_syntax_production())
    }

    /// The class expressions that end an expression. A cardinality of
    /// `owl:Thing` has none, because that is what none means.
    fn class_operands(expression: &ClassExpression) -> &[ClassExpression] {
        match expression {
            ClassExpression::ObjectMinCardinality { filler, .. }
            | ClassExpression::ObjectMaxCardinality { filler, .. }
            | ClassExpression::ObjectExactCardinality { filler, .. }
                if filler.is_thing() =>
            {
                &[]
            }
            ClassExpression::ObjectIntersectionOf(operands)
            | ClassExpression::ObjectUnionOf(operands) => operands.as_slice(),
            ClassExpression::ObjectComplementOf(operand)
            | ClassExpression::ObjectSomeValuesFrom {
                filler: operand, ..
            }
            | ClassExpression::ObjectAllValuesFrom {
                filler: operand, ..
            }
            | ClassExpression::ObjectMinCardinality {
                filler: operand, ..
            }
            | ClassExpression::ObjectMaxCardinality {
                filler: operand, ..
            }
            | ClassExpression::ObjectExactCardinality {
                filler: operand, ..
            } => std::slice::from_ref(operand.as_ref()),
            _ => &[],
        }
    }

    /// The data range that ends an expression. A cardinality of
    /// `rdfs:Literal` has none, because that is what none means.
    fn range_operand(expression: &ClassExpression) -> Option<&DataRange> {
        match expression {
            ClassExpression::DataSomeValuesFrom { range, .. }
            | ClassExpression::DataAllValuesFrom { range, .. } => Some(range),
            ClassExpression::DataMinCardinality { range, .. }
            | ClassExpression::DataMaxCardinality { range, .. }
            | ClassExpression::DataExactCardinality { range, .. } => {
                let range = range.as_data_range();
                match range {
                    DataRange::Datatype(iri) if BuiltInEntity::Literal.names(iri) => None,
                    _ => Some(range),
                }
            }
            _ => None,
        }
    }

    /// The start tag of an expression, and what comes before the operands
    /// that nest.
    fn open_class(&mut self, expression: &ClassExpression) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(expression.kind().functional_syntax_production())?;
        if let ClassExpression::ObjectMinCardinality { cardinality, .. }
        | ClassExpression::ObjectMaxCardinality { cardinality, .. }
        | ClassExpression::ObjectExactCardinality { cardinality, .. }
        | ClassExpression::DataMinCardinality { cardinality, .. }
        | ClassExpression::DataMaxCardinality { cardinality, .. }
        | ClassExpression::DataExactCardinality { cardinality, .. } = expression
        {
            self.attribute("cardinality", cardinality.as_str())?;
        }
        self.append(">")?;
        match expression {
            ClassExpression::Named(_)
            | ClassExpression::ObjectIntersectionOf(_)
            | ClassExpression::ObjectUnionOf(_)
            | ClassExpression::ObjectComplementOf(_) => Ok(()),
            ClassExpression::ObjectSomeValuesFrom { property, .. }
            | ClassExpression::ObjectAllValuesFrom { property, .. }
            | ClassExpression::ObjectHasSelf { property }
            | ClassExpression::ObjectMinCardinality { property, .. }
            | ClassExpression::ObjectMaxCardinality { property, .. }
            | ClassExpression::ObjectExactCardinality { property, .. } => {
                self.object_property(property)
            }
            ClassExpression::ObjectOneOf(individuals) => {
                for individual in individuals.as_slice() {
                    self.individual(individual)?;
                }
                Ok(())
            }
            ClassExpression::ObjectHasValue {
                property,
                individual,
            } => {
                self.object_property(property)?;
                self.individual(individual)
            }
            ClassExpression::DataSomeValuesFrom { properties, .. }
            | ClassExpression::DataAllValuesFrom { properties, .. } => {
                for property in properties.as_slice() {
                    self.entity(EntityKind::DataProperty, property)?;
                }
                Ok(())
            }
            ClassExpression::DataMinCardinality { property, .. }
            | ClassExpression::DataMaxCardinality { property, .. }
            | ClassExpression::DataExactCardinality { property, .. } => {
                self.entity(EntityKind::DataProperty, property)
            }
            ClassExpression::DataHasValue { property, value } => {
                self.entity(EntityKind::DataProperty, property)?;
                self.literal(value)
            }
        }
    }

    /// The end tag `tag`.
    pub(super) fn close(&mut self, tag: &str) -> Result<(), WriteError> {
        self.append("</")?;
        self.append(tag)?;
        self.append(">")
    }
}
