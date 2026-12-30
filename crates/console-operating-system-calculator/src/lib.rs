//! Supply the local configuration store for Calculator settings.

use console_application_calculator_configuration::{
  APPLICATION, Error, Format, RECORD, Request, run,
};
use console_operating_system::{Effect, configuration};

pub fn settings(request: Request) -> Result<Option<Format>, Error> {
  let file = configuration::user_record(configuration::RecordLocation {
    application: APPLICATION,
    record: RECORD,
  })?;
  file
    .map(|mut record| run(request).run(&mut record))
    .transpose()
}
