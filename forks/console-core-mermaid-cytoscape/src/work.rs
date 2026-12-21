use crate::error::WorkFailure;

pub trait WorkControl {
    fn check(&mut self, _units: usize) -> std::result::Result<(), WorkFailure> {
        Ok(())
    }

    fn charge(&mut self, units: usize) -> std::result::Result<(), WorkFailure>;
}

pub(crate) fn admit_dynamic_work<W: WorkControl + ?Sized>(
    work_control: &mut W,
    units: usize,
) -> std::result::Result<(), WorkFailure> {
    match units {
        0 => {
            return Ok(());
        },
        _ => {},
    }

    work_control.check(units)?;
    work_control.charge(units)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoopWorkControl;

impl WorkControl for NoopWorkControl {
    fn charge(&mut self, _units: usize) -> std::result::Result<(), WorkFailure> {
        Ok(())
    }
}
