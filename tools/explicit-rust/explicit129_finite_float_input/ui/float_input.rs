use std::str::FromStr;
type Number = f64;
struct Domain;
impl Domain {
    fn parse(&self) -> Result<f64, ()> { Ok(1.0) }
}
fn main() {
    let _: Result<Number, _> = "1e500".parse();
    let _ = str::parse::<f64>("inf");
    let _ = Number::from_str("NaN");
    let _: Result<f64, _> = FromStr::from_str("5");
    let _ = "1".parse::<i64>();
    let _ = "3.5".parse::<f32>();
    let _ = Domain.parse();
}
