//! Class expression encoding.

use owl_structural_model::{ClassExpression, EntityKind};

use super::encoder::Encoder;
use super::limits::WriteError;

impl Encoder<'_> {
    pub(super) fn class_expression(
        &mut self,
        expression: &ClassExpression,
        depth: usize,
    ) -> Result<(), WriteError> {
        if depth > 64 {
            return Err(WriteError::Unsupported("nesting depth exceeds 64"));
        }
        match expression {
            ClassExpression::Named(v) => self.entity(EntityKind::Class, v),
            ClassExpression::ObjectIntersectionOf(operands)
            | ClassExpression::ObjectUnionOf(operands) => {
                self.boolean_class(expression, operands.as_slice(), depth)
            }
            ClassExpression::ObjectComplementOf(operand) => {
                self.boolean_class(expression, std::slice::from_ref(operand.as_ref()), depth)
            }
            ClassExpression::ObjectSomeValuesFrom { property, filler }
            | ClassExpression::ObjectAllValuesFrom { property, filler } => {
                let name = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(name)?;
                self.append(">")?;
                self.object_property(property)?;
                self.class_expression(filler, depth + 1)?;
                self.append("</")?;
                self.append(name)?;
                self.append(">")
            }
            ClassExpression::ObjectMinCardinality {
                cardinality,
                property,
                filler,
            }
            | ClassExpression::ObjectMaxCardinality {
                cardinality,
                property,
                filler,
            }
            | ClassExpression::ObjectExactCardinality {
                cardinality,
                property,
                filler,
            } => {
                let tag = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.attribute("cardinality", cardinality.as_str())?;
                self.append(">")?;
                self.object_property(property)?;
                self.class_expression(filler, depth + 1)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">")
            }
            ClassExpression::ObjectOneOf(individuals) => {
                self.append("<ObjectOneOf>")?;
                for individual in individuals.as_slice() {
                    self.individual(individual)?;
                }
                self.append("</ObjectOneOf>")
            }
            ClassExpression::DataSomeValuesFrom { properties, range }
            | ClassExpression::DataAllValuesFrom { properties, range } => {
                let tag = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                for property in properties.as_slice() {
                    self.entity(EntityKind::DataProperty, property)?;
                }
                self.data_range(range, depth + 1)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">")
            }
            ClassExpression::DataMinCardinality {
                cardinality,
                property,
                range,
            }
            | ClassExpression::DataMaxCardinality {
                cardinality,
                property,
                range,
            }
            | ClassExpression::DataExactCardinality {
                cardinality,
                property,
                range,
            } => {
                let tag = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.attribute("cardinality", cardinality.as_str())?;
                self.append(">")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.data_range(range, depth + 1)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">")
            }
            ClassExpression::DataHasValue { property, value } => {
                self.append("<DataHasValue>")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.literal(value)?;
                self.append("</DataHasValue>")
            }
            ClassExpression::ObjectHasValue {
                property,
                individual,
            } => {
                self.append("<ObjectHasValue>")?;
                self.object_property(property)?;
                self.individual(individual)?;
                self.append("</ObjectHasValue>")
            }
            ClassExpression::ObjectHasSelf { property } => {
                self.append("<ObjectHasSelf>")?;
                self.object_property(property)?;
                self.append("</ObjectHasSelf>")
            }
        }
    }

    fn boolean_class(
        &mut self,
        expression: &ClassExpression,
        operands: &[ClassExpression],
        depth: usize,
    ) -> Result<(), WriteError> {
        let tag = expression.kind().functional_syntax_production();
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        for operand in operands {
            self.class_expression(operand, depth + 1)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">")
    }
}
