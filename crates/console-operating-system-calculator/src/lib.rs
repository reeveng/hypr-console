//! Supply the local configuration store for Calculator settings.

use console_application_calculator_configuration::{Error, Format, Request};

pub fn settings(request: Request) -> Result<Option<Format>, Error> {
  cfg_select! {
    target_os = "linux" => {
      use console_application_calculator_configuration::{APPLICATION, RECORD, run};
      use console_operating_system::Effect;
      use console_operating_system::configuration::{RecordLocation, UserStore, for_user};

      let file = for_user(RecordLocation {
        application: APPLICATION,
        record: RECORD,
      });

      run(request)
        .provide_with(file)
        .provide_service(UserStore)
        .map(Some)
        .run(&mut ())
    }
    _ => {
      let _ = request;
      Ok(None)
    }
  }
}
