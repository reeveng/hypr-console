//! Ordinary values compose schemas. Encoded absence uses Option so that an
//! empty string, zero, a disabled setting and a missing override stay distinct.

use super::{Codec, Effect, Equivalence, Identity, Never, Schema, ToOwned};
use core::borrow::Borrow;

type Owned<S> = <<S as Schema>::Encoded as ToOwned>::Owned;

#[derive(Clone, Copy)]
pub struct Optional<S>(pub S);

impl<S: Schema> Schema for Optional<S>
where
  Owned<S>: Clone,
{
  type Value = Option<S::Value>;
  type Encoded = Option<Owned<S>>;
  type Description = S::Description;
  type Requirements = S::Requirements;
  type Error = S::Error;

  fn describe(&self) -> Result<Self::Description, Never> {
    self.0.describe()
  }

  fn check(&self, value: &Self::Value) -> Result<(), S::Error> {
    match value {
      Some(present) => self.0.check(present),
      None => Ok(()),
    }
  }

  fn read(
    &self,
    encoded: &Self::Encoded,
    context: &mut S::Requirements,
  ) -> Result<Self::Value, S::Error> {
    match encoded {
      Some(item) => self.0.read(item.borrow(), context).map(Some),
      None => Ok(None),
    }
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<Self::Encoded, S::Error> {
    match value {
      Some(item) => self.0.write(item, context).map(Some),
      None => Ok(None),
    }
  }
}

#[derive(Clone, Copy)]
pub struct WithDefault<S: Schema> {
  pub schema: S,
  pub fallback: S::Value,
}

impl<S: Schema> Schema for WithDefault<S>
where
  Owned<S>: Clone,
  S::Value: Clone,
{
  type Value = S::Value;
  type Encoded = Option<Owned<S>>;
  type Description = (S::Description, S::Value);
  type Requirements = S::Requirements;
  type Error = S::Error;

  fn equivalence_of_valid(&self, left: &S::Value, right: &S::Value) -> Result<Equivalence, Never>
  where
    S::Value: PartialEq,
  {
    self.schema.equivalence_of_valid(left, right)
  }

  fn order_of_valid(
    &self,
    left: &S::Value,
    right: &S::Value,
  ) -> Result<core::cmp::Ordering, Never>
  where
    S::Value: Ord,
  {
    self.schema.order_of_valid(left, right)
  }

  fn describe(&self) -> Result<Self::Description, Never> {
    let Ok(description) = self.schema.describe();
    Ok((description, self.fallback.clone()))
  }

  fn check(&self, value: &Self::Value) -> Result<(), S::Error> {
    self.schema.check(value)
  }

  fn read(
    &self,
    encoded: &Self::Encoded,
    context: &mut S::Requirements,
  ) -> Result<Self::Value, S::Error> {
    match encoded {
      Some(present) => self.schema.read(present.borrow(), context),
      None => Ok(self.fallback.clone()),
    }
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<Self::Encoded, S::Error> {
    self.schema.write(value, context).map(Some)
  }
}

#[derive(Clone, Copy)]
pub struct Annotated<S, Metadata> {
  pub schema: S,
  pub metadata: Metadata,
}

impl<S: Schema, M: Clone> Schema for Annotated<S, M> {
  type Value = S::Value;
  type Encoded = S::Encoded;
  type Description = (S::Description, M);
  type Requirements = S::Requirements;
  type Error = S::Error;

  fn equivalence_of_valid(&self, left: &S::Value, right: &S::Value) -> Result<Equivalence, Never>
  where
    S::Value: PartialEq,
  {
    self.schema.equivalence_of_valid(left, right)
  }

  fn order_of_valid(
    &self,
    left: &S::Value,
    right: &S::Value,
  ) -> Result<core::cmp::Ordering, Never>
  where
    S::Value: Ord,
  {
    self.schema.order_of_valid(left, right)
  }

  fn describe(&self) -> Result<Self::Description, Never> {
    let Ok(description) = self.schema.describe();
    Ok((description, self.metadata.clone()))
  }

  fn check(&self, value: &Self::Value) -> Result<(), S::Error> {
    self.schema.check(value)
  }

  fn read(
    &self,
    encoded: &S::Encoded,
    context: &mut S::Requirements,
  ) -> Result<Self::Value, S::Error> {
    self.schema.read(encoded, context)
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<Owned<S>, S::Error> {
    self.schema.write(value, context)
  }
}

impl<S: super::Structural, M: Clone> super::Structural for Annotated<S, M> {
  fn shape(&self) -> Result<super::Shape, Never> {
    self.schema.shape()
  }

  fn pretty(&self, value: &S::Value) -> Result<alloc::string::String, S::Error> {
    self.schema.pretty(value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conversion<E, F> {
  Source(E),
  Rule(F),
}

#[derive(Clone, Copy)]
pub struct Refine<S: Schema, F> {
  pub schema: S,
  pub rule: fn(&S::Value) -> Result<(), F>,
}

impl<S: Schema, F> Schema for Refine<S, F> {
  type Value = S::Value;
  type Encoded = S::Encoded;
  type Description = S::Description;
  type Requirements = S::Requirements;
  type Error = Conversion<S::Error, F>;

  fn equivalence_of_valid(&self, left: &S::Value, right: &S::Value) -> Result<Equivalence, Never>
  where
    S::Value: PartialEq,
  {
    self.schema.equivalence_of_valid(left, right)
  }

  fn order_of_valid(
    &self,
    left: &S::Value,
    right: &S::Value,
  ) -> Result<core::cmp::Ordering, Never>
  where
    S::Value: Ord,
  {
    self.schema.order_of_valid(left, right)
  }

  fn describe(&self) -> Result<Self::Description, Never> {
    self.schema.describe()
  }

  fn check(&self, value: &S::Value) -> Result<(), Self::Error> {
    self.schema.check(value).map_err(Conversion::Source)?;
    (self.rule)(value).map_err(Conversion::Rule)
  }

  fn read(
    &self,
    encoded: &S::Encoded,
    context: &mut S::Requirements,
  ) -> Result<S::Value, Self::Error> {
    self
      .schema
      .read(encoded, context)
      .map_err(Conversion::Source)
  }

  fn write(
    &self,
    value: &S::Value,
    context: &mut S::Requirements,
  ) -> Result<Owned<S>, Self::Error> {
    self
      .schema
      .write(value, context)
      .map_err(Conversion::Source)
  }
}

#[derive(Clone, Copy)]
pub struct Transform<S: Schema, T, F> {
  pub schema: S,
  pub forward: fn(S::Value) -> Result<T, F>,
  pub backward: fn(&T) -> Result<S::Value, F>,
}

impl<S: Schema, T, F> Schema for Transform<S, T, F> {
  type Value = T;
  type Encoded = S::Encoded;
  type Description = S::Description;
  type Requirements = S::Requirements;
  type Error = Conversion<S::Error, F>;

  fn describe(&self) -> Result<S::Description, Never> {
    self.schema.describe()
  }

  fn check(&self, value: &T) -> Result<(), Self::Error> {
    let source = (self.backward)(value).map_err(Conversion::Rule)?;
    self.schema.check(&source).map_err(Conversion::Source)
  }

  fn read(&self, encoded: &S::Encoded, context: &mut S::Requirements) -> Result<T, Self::Error> {
    let source = self
      .schema
      .decode_effect(encoded)
      .run(context)
      .map_err(Conversion::Source)?;
    (self.forward)(source).map_err(Conversion::Rule)
  }

  fn write(&self, value: &T, context: &mut S::Requirements) -> Result<Owned<S>, Self::Error> {
    let source = (self.backward)(value).map_err(Conversion::Rule)?;
    self
      .schema
      .write(&source, context)
      .map_err(Conversion::Source)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Either<A, B> {
  Left(A),
  Right(B),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alternatives<A, B> {
  Neither(A, B),
  Left(A),
  Right(B),
  Ambiguous,
}

#[derive(Clone, Copy)]
pub struct Union<A, B>(pub A, pub B);

impl<A: Codec, B: Codec<Encoded = A::Encoded>> Schema for Union<A, B> {
  type Value = Either<A::Value, B::Value>;
  type Encoded = A::Encoded;
  type Requirements = ();
  type Description = (A::Description, B::Description);
  type Error = Alternatives<A::Error, B::Error>;

  fn describe(&self) -> Result<Self::Description, Never> {
    let Ok(left) = self.0.describe();
    let Ok(right) = self.1.describe();
    Ok((left, right))
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    let encoded = self.write(value, &mut ())?;
    self.read(encoded.borrow(), &mut ()).map(|_| ())
  }

  fn read(&self, encoded: &Self::Encoded, _: &mut ()) -> Result<Self::Value, Self::Error> {
    match (self.0.decode(encoded), self.1.decode(encoded)) {
      (Ok(left), Err(_right)) => Ok(Either::Left(left)),
      (Err(_left), Ok(right)) => Ok(Either::Right(right)),
      (Err(left), Err(right)) => Err(Alternatives::Neither(left, right)),
      (Ok(_), Ok(_)) => Err(Alternatives::Ambiguous),
    }
  }

  fn write(&self, value: &Self::Value, _: &mut ()) -> Result<Owned<A>, Self::Error> {
    match value {
      Either::Left(left) => self.0.encode(left).map_err(Alternatives::Left),
      Either::Right(right) => self.1.encode(right).map_err(Alternatives::Right),
    }
  }
}

#[doc = "An explicit spelling of absence. Choose a token outside the inner domain."]
#[derive(Clone, Copy)]
pub struct Sentinel<S> {
  pub schema: S,
  pub none: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentinelError<E> {
  Inner(E),
  Reserved,
}

impl<S: Schema<Encoded = str>> Schema for Sentinel<S> {
  type Value = Option<S::Value>;
  type Encoded = str;
  type Requirements = S::Requirements;
  type Description = (S::Description, &'static str);
  type Error = SentinelError<S::Error>;

  fn describe(&self) -> Result<Self::Description, Never> {
    let Ok(description) = self.schema.describe();
    Ok((description, self.none))
  }

  fn check(&self, value: &Self::Value) -> Result<(), Self::Error> {
    match value {
      Some(present) => self.schema.check(present).map_err(SentinelError::Inner),
      None => Ok(()),
    }
  }

  fn read(
    &self,
    encoded: &str,
    context: &mut S::Requirements,
  ) -> Result<Self::Value, Self::Error> {
    let Ok(relation) = Identity::<&str>::SCHEMA.equivalent(&encoded, &self.none);

    match relation {
      Equivalence::Equal => Ok(None),
      Equivalence::Different => self
        .schema
        .read(encoded, context)
        .map(Some)
        .map_err(SentinelError::Inner),
    }
  }

  fn write(
    &self,
    value: &Self::Value,
    context: &mut S::Requirements,
  ) -> Result<alloc::string::String, Self::Error> {
    match value {
      None => Ok(self.none.to_owned()),
      Some(present) => {
        let text = self
          .schema
          .write(present, context)
          .map_err(SentinelError::Inner)?;
        let Ok(relation) = Identity::<&str>::SCHEMA.equivalent(&text.as_str(), &self.none);

        match relation {
          Equivalence::Different => Ok(text),
          Equivalence::Equal => Err(SentinelError::Reserved),
        }
      }
    }
  }
}
