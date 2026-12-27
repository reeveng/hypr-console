#[doc = r#"
Declare a struct and one [`Provides`](crate::portable::Provides) implementation per field.
Write `field: Provider => Role` with an existing role type. The struct accepts
plain type and lifetime parameters. The caller constructs its providers
and controls their visibility and lifetime.

```
use console_core_effect::portable::{Effect, service, service_bundle};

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
#[macro_export]
#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "each field supplies its role, associated type and borrow in one declaration instead of a separate Provides implementation"
  )
)]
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
    impl $($params)* $crate::portable::Provides<$role> for $name $($params)* {
      type Service = $provider;

      fn service(
        &mut self,
        _: $role,
      ) -> ::core::result::Result<&mut Self::Service, $crate::portable::Never> {
        ::core::result::Result::Ok(&mut self.$field)
      }
    }
  };
}
