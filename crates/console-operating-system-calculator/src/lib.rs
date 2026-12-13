//! Supply the local configuration store for Calculator settings.

use console_application_calculator_configuration::{Error, Format, Request};

pub fn settings(request: Request) -> Result<Option<Format>, Error> {
  cfg_select! {
    target_os = "linux" => {
      use console_application_calculator_configuration::{APPLICATION, RECORD, run};
      use console_operating_system_linux::Effect;
      use console_operating_system_linux::configuration::{RecordLocation, UserStore, for_user};

      let mut file = for_user(RecordLocation {
        application: APPLICATION,
        record: RECORD,
      })
      .run(&mut UserStore)?;

      run(request).run(&mut file).map(Some)
    }
    _ => {
      let _ = request;
      Ok(None)
    }
  }
}
