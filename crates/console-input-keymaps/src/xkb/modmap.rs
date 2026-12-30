use crate::ModifierIndex;
use crate::ModifierMask;
use crate::xkb::interner::Interned;
use crate::xkb::span::Spanned;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_number_conversion::index;
use std::cell::Cell;
use std::ops::ControlFlow;
use std::ops::Deref;

type VirtualModifiers = Vec<Vmod>;

#[derive(Default, Debug)]
pub(crate) struct Vmodmap {
  mods: VirtualModifiers,
}

#[derive(Debug)]
pub(crate) struct Vmod {
  pub(crate) name: Spanned<Interned>,
  pub(crate) idx: ModifierIndex,
  pub(crate) def: Cell<Option<Spanned<ModifierMask>>>,
}

impl Vmodmap {
  pub(crate) fn insert(&mut self, name: Spanned<Interned>) -> Result<Option<&Vmod>, Never> {
    let Ok(existing) = self.position(name.val);

    match existing {
      Some(at) => {
        let Ok(place) = index(at);
        return Ok(self.mods.get(place));
      }
      None => {}
    }

    let Ok(count) = fitted::<_, u32>(self.mods.len());
    let Ok(found) = ModifierIndex::new(count.within_limits_add(8));

    Ok(match found {
      Some(modifier) => {
        self.mods.push(Vmod {
          name,
          idx: modifier,
          def: Default::default(),
        });
        self.mods.last()
      }
      None => None,
    })
  }

  pub(crate) fn get(&self, name: Interned) -> Result<Option<&Vmod>, Never> {
    let Ok(existing) = self.position(name);
    Ok(existing.and_then(|at| {
      let Ok(place) = index(at);
      self.mods.get(place)
    }))
  }

  fn position(&self, name: Interned) -> Result<Option<u32>, Never> {
    Ok((0_u32..).zip(&self.mods).find_map(|(at, modifier)| {
      match Equality::from(modifier.name.val == name) {
        Equality::Equal => Some(at),
        Equality::Unequal => None,
      }
    }))
  }

  fn effective(&self, modifier: ModifierIndex) -> Result<ModifierMask, Never> {
    let Ok(raw) = modifier.raw();
    let Ok(at) = index(raw.within_limits_subtract(8));
    let definition = self.mods.get(at).and_then(|vmod| vmod.def.get());

    Ok(match definition {
      Some(def) => def.val,
      None => ModifierMask::NONE,
    })
  }
}

impl Deref for Vmodmap {
  type Target = [Vmod];

  fn deref(&self) -> &Self::Target {
    &self.mods
  }
}

impl IntoIterator for Vmodmap {
  type Item = Vmod;
  type IntoIter = <VirtualModifiers as IntoIterator>::IntoIter;

  fn into_iter(self) -> Self::IntoIter {
    self.mods.into_iter()
  }
}

impl<'a> IntoIterator for &'a Vmodmap {
  type Item = &'a Vmod;
  type IntoIter = <&'a VirtualModifiers as IntoIterator>::IntoIter;

  fn into_iter(self) -> Self::IntoIter {
    self.mods.iter()
  }
}

#[derive(Clone, Debug)]
pub(crate) struct ModifierTree {
  root: ModifierNode,
  node_count: u64,
}

#[derive(Clone, Debug)]
enum ModifierNode {
  Num(ModifierMask),
  VMod(ModifierIndex),
  Not(Box<Spanned<ModifierTree>>),
  Add(Box<Spanned<ModifierTree>>, Box<Spanned<ModifierTree>>),
  Sub(Box<Spanned<ModifierTree>>, Box<Spanned<ModifierTree>>),
}

impl ModifierTree {
  #[must_use]
  pub(crate) fn number(mask: ModifierMask) -> Result<Self, Never> {
    Ok(Self {
      root: ModifierNode::Num(mask),
      node_count: 1,
    })
  }

  #[must_use]
  pub(crate) fn virtual_modifier(modifier: ModifierIndex) -> Result<Self, Never> {
    Ok(Self {
      root: ModifierNode::VMod(modifier),
      node_count: 1,
    })
  }

  pub(crate) fn invert(operand: Spanned<Self>) -> Result<Self, Never> {
    let node_count = operand.val.node_count.within_limits_add(1);

    Ok(Self {
      root: ModifierNode::Not(Box::new(operand)),
      node_count,
    })
  }

  pub(crate) fn combine(
    operator: Combine,
    left: Spanned<Self>,
    right: Spanned<Self>,
  ) -> Result<Self, Never> {
    let node_count = left
      .val
      .node_count
      .within_limits_add(right.val.node_count)
      .within_limits_add(1);
    let l = Box::new(left);
    let r = Box::new(right);
    let root = match operator {
      Combine::Join => ModifierNode::Add(l, r),
      Combine::Remove => ModifierNode::Sub(l, r),
    };

    Ok(Self { root, node_count })
  }

  pub(crate) fn get_effective(&self, mods: &Vmodmap) -> Result<ModifierMask, Never> {
    let Ok(evaluated) = self.eval_real(Some(mods));
    evaluated.mask()
  }

  pub(crate) fn try_get_effective(&self, mods: &Vmodmap) -> Result<ModifierMask, ModifierMask> {
    let Ok(evaluated) = self.eval_real(Some(mods));

    match evaluated {
      Evaluation::Complete(mask) => Ok(mask),
      Evaluation::Partial(mask) => Err(mask),
      Evaluation::WalkLimit => Err(ModifierMask::NONE),
    }
  }

  pub(crate) fn eval_real(&self, mods: Option<&Vmodmap>) -> Result<Evaluation, Never> {
    let Ok(eval) = self.eval(&|modifier| match mods {
      Some(table) => {
        let Ok(mask) = table.effective(modifier);
        mask
      }
      None => ModifierMask::NONE,
    });
    Ok(eval)
  }

  pub(crate) fn eval_virtual(&self) -> Result<Evaluation, Never> {
    let Ok(eval) = self.eval(&|modifier| {
      let Ok(mask) = modifier.to_mask();
      mask
    });
    Ok(eval)
  }

  fn eval(&self, f: &impl Fn(ModifierIndex) -> ModifierMask) -> Result<Evaluation, Never> {
    let steps = self
      .node_count
      .within_limits_multiply(3)
      .within_limits_add(1);
    let walked = (0..steps).try_fold((Vec::new(), Mode::Enter(self)), |(frames, mode), _| {
      let Ok(stepped) = step(frames, mode, f);
      stepped
    });

    Ok(match walked {
      ControlFlow::Break(value) => value,
      ControlFlow::Continue(_unfinished) => Evaluation::WalkLimit,
    })
  }
}

pub(crate) enum Evaluation {
  Complete(ModifierMask),
  Partial(ModifierMask),
  WalkLimit,
}

impl Evaluation {
  pub(crate) fn mask(&self) -> Result<ModifierMask, Never> {
    Ok(match *self {
      Self::Complete(mask) | Self::Partial(mask) => mask,
      Self::WalkLimit => ModifierMask::NONE,
    })
  }
}

enum Mode<'a> {
  Enter(&'a ModifierTree),
  Leave(Evaluation),
}

#[derive(Copy, Clone)]
pub(crate) enum Combine {
  Join,
  Remove,
}

enum Frame<'a> {
  Invert,
  Then(Combine, &'a ModifierTree),
  With(Combine, Evaluation),
}

type Walk<'a> = (Vec<Frame<'a>>, Mode<'a>);

fn step<'a>(
  mut frames: Vec<Frame<'a>>,
  mode: Mode<'a>,
  f: &impl Fn(ModifierIndex) -> ModifierMask,
) -> Result<ControlFlow<Evaluation, Walk<'a>>, Never> {
  Ok(match mode {
    Mode::Enter(tree) => {
      let next = match &tree.root {
        ModifierNode::Num(n) => Mode::Leave(Evaluation::Complete(*n)),
        ModifierNode::VMod(v) => match f(*v) {
          ModifierMask::NONE => Mode::Leave(Evaluation::Partial(ModifierMask::NONE)),
          mask => Mode::Leave(Evaluation::Complete(mask)),
        },
        ModifierNode::Not(n) => {
          frames.push(Frame::Invert);
          Mode::Enter(&n.val)
        }
        ModifierNode::Add(l, r) => {
          frames.push(Frame::Then(Combine::Join, &r.val));
          Mode::Enter(&l.val)
        }
        ModifierNode::Sub(l, r) => {
          frames.push(Frame::Then(Combine::Remove, &r.val));
          Mode::Enter(&l.val)
        }
      };

      ControlFlow::Continue((frames, next))
    }
    Mode::Leave(value) => match frames.pop() {
      None => ControlFlow::Break(value),
      Some(Frame::Invert) => {
        let Ok(inverted) = invert(value);
        ControlFlow::Continue((frames, Mode::Leave(inverted)))
      }
      Some(Frame::Then(combine, right)) => {
        frames.push(Frame::With(combine, value));
        ControlFlow::Continue((frames, Mode::Enter(right)))
      }
      Some(Frame::With(combine, left)) => {
        let Ok(joined) = combined(combine, left, value);
        ControlFlow::Continue((frames, Mode::Leave(joined)))
      }
    },
  })
}

fn invert(value: Evaluation) -> Result<Evaluation, Never> {
  let Ok(original) = value.mask();
  let mask = match original.0 & !0xff {
    0 => 0xff,
    1.. => !0,
  };
  let inverted = ModifierMask(!original.0 & mask);

  Ok(match value {
    Evaluation::Complete(_) => Evaluation::Complete(inverted),
    Evaluation::Partial(_) => Evaluation::Partial(inverted),
    Evaluation::WalkLimit => Evaluation::WalkLimit,
  })
}

fn combined(combine: Combine, left: Evaluation, right: Evaluation) -> Result<Evaluation, Never> {
  let Ok(left_mask) = left.mask();
  let Ok(right_mask) = right.mask();

  let mask = match combine {
    Combine::Join => left_mask | right_mask,
    Combine::Remove => left_mask & !right_mask,
  };

  Ok(match (left, right) {
    (Evaluation::Complete(_), Evaluation::Complete(_)) => Evaluation::Complete(mask),
    (Evaluation::WalkLimit, _) | (_, Evaluation::WalkLimit) => Evaluation::WalkLimit,
    (Evaluation::Partial(_), _) | (_, Evaluation::Partial(_)) => Evaluation::Partial(mask),
  })
}
