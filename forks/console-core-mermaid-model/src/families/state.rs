//! Canonical State data, model-owned flat documents, and optional full presentation data.

use console_core_arithmetic::WithinLimitsAdd;
#[cfg(feature = "compat-json")]
pub mod compat;

pub const CSS_EDGE_NOTE_EDGE: &str = "transition note-edge";

mod ast;
mod complexity;
mod model;
#[cfg(feature = "presentation-data")]
mod render_model;
mod terminal;
#[cfg(test)]
mod tests;

pub use ast::{
    StateStatement, StateStatementClick, StateStatementNote, StateStatementRelation,
    StateStatementState,
};
pub use model::{
    StateDiagramModel, StateEdge, StateLink, StateLinks, StateNode, StateNote, StateRecord,
    StateRelation, StateStyleClass,
};
#[cfg(feature = "presentation-data")]
pub use render_model::{StateDiagramRenderEdge, StateDiagramRenderModel, StateDiagramRenderNode};
pub use terminal::{
    StateTerminalEdge, StateTerminalEdges, StateTerminalNode, StateTerminalNodes, StateTerminalView,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateDocumentId(usize);

impl StateDocumentId {
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, Default)]
pub struct StateDocument {
    documents: Vec<Vec<StateStatement>>,
    root: Option<StateDocumentId>,
}

impl StateDocument {
    #[must_use]
    pub fn root(&self) -> Option<StateDocumentId> {
        self.root
    }

    #[must_use]
    pub fn get(&self, id: StateDocumentId) -> Option<&[StateStatement]> {
        self.documents.get(id.0).map(Vec::as_slice)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }

    #[must_use]
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (StateDocumentId, &[StateStatement])> {
        self.documents
            .iter()
            .enumerate()
            .map(|(index, statements)| (StateDocumentId(index), statements.as_slice()))
    }
}

#[derive(Debug, Default)]
pub struct StateDocumentBuilder {
    documents: Vec<Vec<StateStatement>>,
}

impl StateDocumentBuilder {
    pub fn append(&mut self, statements: Vec<StateStatement>) -> StateDocumentId {
        let id = StateDocumentId(self.documents.len());
        self.documents.push(statements);
        id
    }

    #[must_use]
    pub fn get(&self, id: StateDocumentId) -> Option<&[StateStatement]> {
        self.documents.get(id.0).map(Vec::as_slice)
    }

    pub fn edit(&mut self, id: StateDocumentId) -> Option<&mut Vec<StateStatement>> {
        self.documents.get_mut(id.0)
    }

    pub fn build(self, root: Option<StateDocumentId>) -> Result<StateDocument, StateDocumentError> {
        self.build_controlled(root, &crate::OperationControl::new())
            .expect("a private operation control cannot be cancelled")
    }

    pub fn build_controlled(
        self,
        root: Option<StateDocumentId>,
        control: &crate::OperationControl,
    ) -> crate::OperationControlResult<Result<StateDocument, StateDocumentError>> {
        control.checkpoint()?;

        let Some(root_2) = root else {
            return Ok(match {
                ::core::primitive::bool::then_some(self.documents.is_empty(), ())
            } {
                ::core::option::Option::Some(()) => {
                    Ok(StateDocument::default())
                },
                ::core::option::Option::None => {
                    Err(StateDocumentError::InvalidRoot)
                },
            });
        };

        match {
            ::core::primitive::bool::then_some(root_2.0 >= self.documents.len(), ())
        } {
            ::core::option::Option::Some(()) => {
                return Ok(Err(StateDocumentError::InvalidRoot));
            },
            ::core::option::Option::None => {},
        }

        let mut seen = vec![false; self.documents.len()];
        let mut pending = vec![root_2];
        let mut steps = 0usize;

        while let Some(id) = pending.pop() {
            match {
                ::core::primitive::bool::then_some(steps.is_multiple_of(128), ())
            } {
                ::core::option::Option::Some(()) => {
                    control.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

            steps = steps.within_limits_add(1);

            let visited = {
                let optional_visited = seen.get_mut(id.0);

                match optional_visited {
                    Some(matched_visited) => matched_visited,
                    ::core::option::Option::None => return Ok(Err(StateDocumentError::InvalidChild)),
                }
            };

            match {
                ::core::primitive::bool::then_some(*visited, ())
            } {
                ::core::option::Option::Some(()) => {
                    return Ok(Err(StateDocumentError::InvalidTree));
                },
                ::core::option::Option::None => {},
            }

            *visited = true;
            for statement in &self.documents[id.0] {
                match {
                    ::core::primitive::bool::then_some(steps.is_multiple_of(128), ())
                } {
                    ::core::option::Option::Some(()) => {
                        control.checkpoint()?;
                    },
                    ::core::option::Option::None => {},
                }

                steps = steps.within_limits_add(1);

                match statement {
                    StateStatement::State(state) => {
                        match state.doc {
                            Some(child) => {
                                pending.push(child);
                            },
                            ::core::option::Option::None => {},
                        }
                    }
                    StateStatement::Relation(relation)
                        if relation.state1.doc.is_some() || relation.state2.doc.is_some() =>
                    {

                        return Ok(Err(StateDocumentError::InvalidTree));
                    }
                    StateStatement::Noop | StateStatement::Relation(_) | StateStatement::ClassDef { .. } | StateStatement::ApplyClass { .. } | StateStatement::Style { .. } | StateStatement::Direction(_) | StateStatement::AccTitle(_) | StateStatement::AccDescr(_) | StateStatement::Click(_) => {}
                }
            }
        }

        for (index, visited) in seen.into_iter().enumerate() {
            match {
                ::core::primitive::bool::then_some(index.is_multiple_of(128), ())
            } {
                ::core::option::Option::Some(()) => {
                    control.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

            match {
                ::core::primitive::bool::then_some(!visited, ())
            } {
                ::core::option::Option::Some(()) => {
                    return Ok(Err(StateDocumentError::InvalidTree));
                },
                ::core::option::Option::None => {},
            }
        }

        control.checkpoint()?;
        Ok(Ok(StateDocument {
            documents: self.documents,
            root: Some(root_2),
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StateDocumentError {
    #[error("State document requires exactly one valid root")]
    InvalidRoot,
    #[error("State child document id does not belong to this store")]
    InvalidChild,
    #[error("State documents must form one rooted tree with a unique owning statement per child")]
    InvalidTree,
}
