use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_core_never::Never;
use console_device_locations::Base;
use console_device_locations::LocalPlaces;
use console_device_preferences::input::{self, Field};
use console_operating_system::keyboard::{self, Keyboard};

pub(super) fn script() -> Result<String, Never> {
  let Ok(configuration) = LocalPlaces::run(Base::Configuration.ours());
  let Ok(layout) = keyboard::layout::configured().run(&mut Keyboard::default());
  let Ok(quoted) = console_compositor::quote(&layout.name);
  let mut fields = vec![format!("kb_layout = {quoted}")];

  match layout.variant.as_str() {
    "" => {}
    variant => {
      let Ok(value) = console_compositor::quote(variant);
      fields.push(format!("kb_variant = {value}"));
    }
  }

  match configuration {
    Some(directory) => {
      let Ok(settings) = LocalFiles::run(input::DESKTOP.selected(&directory, &Field::COMPOSITOR));

      for field in Field::COMPOSITOR {
        let Ok(value) = field.current(&settings);
        let Ok(option) = console_compositor::input_preferences::option(value);
        fields.extend(option);
      }
    }
    None => {}
  }

  Ok(format!("return {{ {} }}", fields.join(", ")))
}
