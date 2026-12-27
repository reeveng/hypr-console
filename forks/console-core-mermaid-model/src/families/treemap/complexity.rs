use console_core_arithmetic::WithinLimitsAdd;
use super::TreemapDiagramModel;
use crate::resources::{ModelComplexity, json_value_complexity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreemapComplexity {
    pub nodes: usize,
    pub classes: usize,
    pub label_bytes: usize,
    pub nesting_depth: usize,
}

impl TreemapComplexity {
    #[must_use]
    pub fn from_model(model: &TreemapDiagramModel) -> Self {
        Self::from_model_with_styles(model, |_| None)
    }

    #[cfg(feature = "presentation-data")]
    #[must_use]
    pub fn from_render_model(model: &super::TreemapDiagramRenderModel) -> Self {
        Self::from_model_with_styles(&model.semantic, |index| model.compiled_styles(index))
    }

    #[must_use]
    fn from_model_with_styles<'a>(
        model: &'a TreemapDiagramModel,
        styles: impl Fn(Option<usize>) -> Option<&'a [String]>,
    ) -> Self {
        let mut nodes = 0usize;
        let mut classes = 0usize;
        let mut label_bytes = [
            model.acc_title.as_deref(),
            model.acc_descr.as_deref(),
            model.title.as_deref(),
        ]
        .into_iter()
        .flatten()
        .fold(0usize, |total, value| total.within_limits_add(value.len()));
        let mut nesting_depth = 0usize;

        let mut pending = vec![(&model.root, None, 0usize)];
        let mut visited = vec![false; model.nodes.len()];

        while let Some((node, index, depth)) = pending.pop() {
            nodes = nodes.within_limits_add(1);
            nesting_depth = nesting_depth.max(depth);
            label_bytes = label_bytes
                .within_limits_add(node.name.len())
                .within_limits_add(node.class_selector.as_deref().map_or(0, str::len))
                .within_limits_add(
                    styles(index)
                        .unwrap_or(&[])
                        .iter()
                        .map(String::len)
                        .sum::<usize>(),
                );

            match node.value.as_ref() {
                Some(value) => {
                    let value_2 = json_value_complexity(value.as_value(), depth);
                    label_bytes = label_bytes.within_limits_add(value_2.text_bytes);
                    nodes = nodes.within_limits_add(value_2.items);
                    nesting_depth = nesting_depth.max(value_2.nesting_depth);
                },
                ::core::option::Option::None => {},
            }

            match node.children.as_ref() {
                Some(children) => {
                    for child in children.iter().rev() {
                        if let Some(record) = model.nodes.get(*child)
                            && !visited[*child]
                        {
                            visited[*child] = true;
                            pending.push((record, Some(*child), depth.within_limits_add(1)));
                        }
                    }
                },
                ::core::option::Option::None => {},
            }
        }

        for (class_name, class_def) in &model.classes {
            classes = classes.within_limits_add(1);
            label_bytes = label_bytes
                .within_limits_add(class_name.len())
                .within_limits_add(class_def.id.len())
                .within_limits_add(class_def.styles.iter().map(String::len).sum::<usize>())
                .within_limits_add(class_def.text_styles.iter().map(String::len).sum::<usize>());
        }

        Self {
            nodes,
            classes,
            label_bytes,
            nesting_depth,
        }
    }

    #[must_use]
    pub fn as_model_complexity(self) -> ModelComplexity {
        ModelComplexity::new(
            self.nodes.within_limits_add(self.classes),
            self.label_bytes,
            self.nesting_depth,
        )
    }
}
