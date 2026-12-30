//! Project a named service when a portable effect runs.

#![no_std]
#![forbid(unsafe_code)]

pub use console_core_never::Never;
pub use console_core_state_machine::portable::Effect;

#[doc = "A statically checked service slot in an environment. A unit struct"]
#[doc = "can distinguish two roles backed by the same service type."]
pub trait Provides<Tag> {
  type Service: ?Sized;

  fn service(&mut self, tag: Tag) -> Result<&mut Self::Service, Never>;
}

#[doc = "Run a service operation in any environment that provides its tag."]
#[must_use = "this effect does nothing until it is run"]
pub fn service<Tag, Environment: Provides<Tag> + ?Sized, Value, Error>(
  tag: Tag,
  operation: impl Effect<Value, Error, Environment::Service>,
) -> impl Effect<Value, Error, Environment> {
  operation.requiring(move |environment: &mut Environment| {
    let Ok(selected) = environment.service(tag);

    selected
  })
}

#[doc = r#"
Declare a struct and one [`Provides`](crate::Provides) implementation per field.
Declaring each provider and tag once keeps the field and the implementation
that selects it in sync when a service changes type.

Write `field: Provider => Role` with an existing role type. The struct accepts
plain type and lifetime parameters. The caller constructs its providers
and controls their visibility and lifetime.

```
use console_core_effect_context::{Effect, service, service_bundle};

struct Display;
struct Journal;

service_bundle! {
  struct Outputs<Screen, Log> {
    screen: Screen => Display,
    log: Log => Journal,
  }
}

let mut outputs = Outputs { screen: String::new(), log: String::new() };
let write = service(Journal, |log: &mut String| {
  log.push_str("ready");
  Ok::<(), ()>(())
});
assert_eq!(write.run(&mut outputs), Ok(()));
assert_eq!(outputs.log, "ready");
assert!(outputs.screen.is_empty());
```
"#]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "each field names its role once and generates one Provides implementation that borrows that field, keeping service access consistent with the bundle schema"
  )
)]
#[macro_export]
macro_rules! service_bundle {
  ($visibility:vis struct $name:ident $(<$($param:tt),+>)? {
    $($access:vis $field:ident: $provider:ty => $role:ty),+ $(,)?
  }) => {
    $visibility struct $name $(<$($param),+>)? {
      $($access $field: $provider),+
    }

    $crate::service_bundle!(@roles $name [$(<$($param),+>)?] {
      $($field: $provider => $role),+
    });
  };
  (@roles $name:ident $params:tt { $($field:ident: $provider:ty => $role:ty),+ }) => {
    $($crate::service_bundle!(@role $name $params $field: $provider => $role);)+
  };
  (@role $name:ident [$($params:tt)*] $field:ident: $provider:ty => $role:ty) => {
    impl $($params)* $crate::Provides<$role> for $name $($params)* {
      type Service = $provider;

      fn service(
        &mut self,
        _: $role,
      ) -> ::core::result::Result<&mut Self::Service, $crate::Never> {
        ::core::result::Result::Ok(&mut self.$field)
      }
    }
  };
}
