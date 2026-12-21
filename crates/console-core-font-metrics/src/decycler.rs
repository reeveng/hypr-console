//! Support for cycle detection in DFS graph traversals.

use core::ops::{Deref, DerefMut};

#[derive(Copy, Clone, Debug)]
pub(crate) enum DecyclerError {
  DepthLimitExceeded,
  CycleDetected,
}

#[doc = " Cycle detector for DFS traversal of a graph."]
#[doc = ""]
#[doc = " The graph is expected to have unique node identifiers of type `T`"]
#[doc = " and traversal depth is limited to the constant `D`."]
#[doc = ""]
#[doc = " This is based on `hb_decycler_t` in HarfBuzz (<https://github.com/harfbuzz/harfbuzz/blob/a2ea5d28cb5387f4de2049802474b817be15ad5b/src/hb-decycler.hh>)"]
#[doc = " which is an extension of Floyd's tortoise and hare algorithm (<https://en.wikipedia.org/wiki/Cycle_detection#Floyd's_tortoise_and_hare>)"]
#[doc = " to DFS traversals."]
#[doc = ""]
#[doc = " Unlike the implementation in HB which supports traversals of arbitrary"]
#[doc = " depth, this is limited to a constant value. Instead of building a"]
#[doc = " forward-linked list of nodes (on the stack) to track the traversal chain,"]
#[doc = " we simply use a fixed size array, indexed by depth, which imposes the"]
#[doc = " limit."]
#[doc = ""]
#[doc = " It _might_ be possible to implement the HB algorithm in safe Rust but"]
#[doc = " satisfying the borrow checker would be a challenge and we require a depth"]
#[doc = " limit to prevent stack overflows anyway. Improvements welcome!"]
pub(crate) struct Decycler<T, const D: usize> {
  node_ids: [T; D],
  depth: u64,
}

impl<T, const D: usize> Decycler<T, D>
where
  T: Copy + PartialEq + Default,
{
  #[must_use]
  pub fn new() -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      node_ids: [T::default(); D],
      depth: 0,
    })
  }

  #[doc = " Enters a new graph node with the given value that uniquely"]
  #[doc = " identifies the current node."]
  #[doc = ""]
  #[doc = " Returns an error when a cycle is detected or the max depth of the"]
  #[doc = " traversal is exceeded. Otherwise, increases the current depth and"]
  #[doc = " returns a guard object that will decrease the depth when dropped."]
  #[doc = ""]
  #[doc = " The guard object derefs to the decycler, so it can be passed to"]
  #[doc = " a recursive traversal function to check for cycles in descendent"]
  #[doc = " nodes in a graph."]
  pub fn enter(&mut self, node_id: T) -> Result<DecyclerGuard<'_, T, D>, DecyclerError> {
    let Ok(position) = console_core_number_conversion::index(self.depth);
    let Ok(ancestor) = console_core_number_conversion::index(self.depth.wrapping_div(2));

    match crate::explicit_answers::Requirements::from(
      position > 0 && position < D && self.node_ids.get(ancestor) == Some(&node_id),
    ) {
      crate::explicit_answers::Requirements::Met => {
        return Err(DecyclerError::CycleDetected);
      }
      crate::explicit_answers::Requirements::Unmet => {}
    }

    let slot = self
      .node_ids
      .get_mut(position)
      .ok_or(DecyclerError::DepthLimitExceeded)?;
    *slot = node_id;
    self.depth = self.depth.wrapping_add(1);

    Ok(DecyclerGuard { decycler: self })
  }
}

impl<T, const D: usize> Default for Decycler<T, D>
where
  T: Copy + PartialEq + Default,
{
  fn default() -> Self {
    let Ok(explicit_value) = Self::new();
    explicit_value
  }
}

pub(crate) struct DecyclerGuard<'a, T, const D: usize> {
  decycler: &'a mut Decycler<T, D>,
}

impl<T, const D: usize> Deref for DecyclerGuard<'_, T, D> {
  type Target = Decycler<T, D>;

  fn deref(&self) -> &Self::Target {
    self.decycler
  }
}

impl<T, const D: usize> DerefMut for DecyclerGuard<'_, T, D> {
  fn deref_mut(&mut self) -> &mut Self::Target {
    self.decycler
  }
}

impl<T, const D: usize> Drop for DecyclerGuard<'_, T, D> {
  fn drop(&mut self) {
    self.decycler.depth = self.decycler.depth.wrapping_sub(1);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn graph_with_cycles() {
    let tree = Tree {
      nodes: vec![
        ({
          let Ok(explicit_value) = Node::new(vec![1, 2]);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = Node::new(vec![2, 3]);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = Node::new(vec![]);
          explicit_value
        }),
        ({
          let Ok(explicit_value) = Node::new(vec![0, 1]);
          explicit_value
        }),
      ],
    };
    let result = tree.traverse(
      &mut ({
        let Ok(explicit_value) = TestDecycler::new();
        explicit_value
      }),
    );
    assert!(matches!(result, Err(DecyclerError::CycleDetected)));
  }

  #[test]
  fn exceeds_max_depth() {
    let mut nodes = (0..MAX_DEPTH)
      .map(|ix| {
        let Ok(explicit_value) = Node::new(vec![u64::wrapping_add(u64::from(ix), 1)]);
        explicit_value
      })
      .collect::<Vec<_>>();
    nodes.push({
      let Ok(explicit_value) = Node::new(vec![]);
      explicit_value
    });
    let tree = Tree { nodes };
    let result = tree.traverse(
      &mut ({
        let Ok(explicit_value) = TestDecycler::new();
        explicit_value
      }),
    );
    assert!(matches!(result, Err(DecyclerError::DepthLimitExceeded)));
  }

  #[test]
  fn well_formed_tree() {
    let mut nodes = (0..MAX_DEPTH.wrapping_sub(1))
      .map(|ix| {
        let Ok(explicit_value) = Node::new(vec![u64::wrapping_add(u64::from(ix), 1)]);
        explicit_value
      })
      .collect::<Vec<_>>();
    nodes.push({
      let Ok(explicit_value) = Node::new(vec![]);
      explicit_value
    });
    let tree = Tree { nodes };
    let result = tree.traverse(
      &mut ({
        let Ok(explicit_value) = TestDecycler::new();
        explicit_value
      }),
    );
    assert!(matches!(result, Ok(())));
  }

  const MAX_DEPTH: u8 = 64;
  type TestDecycler = Decycler<
    u64,
    {
      match console_core_number_conversion::const_u8_index(MAX_DEPTH) {
        Ok(size) => size,
      }
    },
  >;

  struct Node {
    child_ids: Vec<u64>,
  }

  impl Node {
    #[must_use]
    fn new(child_ids: Vec<u64>) -> core::result::Result<Self, console_core_never::Never> {
      Ok(Self { child_ids })
    }
  }

  struct Tree {
    nodes: Vec<Node>,
  }

  impl Tree {
    fn traverse(&self, decycler: &mut TestDecycler) -> Result<(), DecyclerError> {
      self.traverse_impl(decycler, 0)
    }

    #[cfg_attr(
      dylint_lib = "explicit049_no_recursion",
      expect(
        explicit049_no_recursion,
        reason = "This test traverses the fixture through a cycle guard to exercise repeated nodes and the depth limit"
      )
    )]
    fn traverse_impl(
      &self,
      decycler: &mut TestDecycler,
      node_id: u64,
    ) -> Result<(), DecyclerError> {
      let mut cycle_guard = decycler.enter(node_id)?;
      let Ok(position) = console_core_number_conversion::index(node_id);
      let node = self
        .nodes
        .get(position)
        .ok_or(DecyclerError::DepthLimitExceeded)?;

      for child_id in &node.child_ids {
        self.traverse_impl(&mut cycle_guard, *child_id)?;
      }

      Ok(())
    }
  }
}
