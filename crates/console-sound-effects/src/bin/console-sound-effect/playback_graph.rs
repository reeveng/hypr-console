//! PipeWire filter-chain descriptions for the WirePlumber routing hook.
//!
//! PipeWire limits linear multipliers to magnitude ten. The true-peak graph
//! bounds absolute interpolation weights over four phases so neighboring
//! samples can have distinct gains. The graph uses ASCII keys, ports, and
//! placeholders so its compact JSON fits on one unescaped GKeyFile line.

use std::cmp::Ordering;
use std::f64::consts::PI;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use console_concurrency::for_each;
use console_core_never::Never;
use console_core_places::Base;
use serde::Serialize;
use serde_json::{Value, json};

const HEADROOM: f64 = 10.0;
const LOOKAHEAD: f64 = 0.005;
const RATES: [u32; 10] = [
  8000, 16000, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000,
];

#[derive(Clone, Copy)]
enum Meter {
  Unavailable,
  Available,
}

#[derive(Clone, Copy)]
enum Boost {
  Disabled,
  Enabled,
}

#[derive(Clone, Copy)]
enum Shape {
  Indexed,
  Output(Meter),
  Stream(Boost, Meter),
}

#[derive(Default, Serialize)]
struct Graph {
  nodes: Vec<Value>,
  links: Vec<Link>,
  inputs: Vec<String>,
  outputs: Vec<String>,
}

#[derive(Serialize)]
struct Link {
  output: String,
  input: String,
}

enum Plugin {
  Abs,
  Clamp,
  Linear,
  LowPass,
  Maximum,
  Mixer,
  Multiply,
  Reciprocal,
  SquareRoot,
}

impl Plugin {
  fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Abs => "abs",
      Self::Clamp => "clamp",
      Self::Linear => "linear",
      Self::LowPass => "bq_lowpass",
      Self::Maximum => "max",
      Self::Mixer => "mixer",
      Self::Multiply => "mult",
      Self::Reciprocal => "recip",
      Self::SquareRoot => "sqrt",
    })
  }
}

impl Graph {
  fn node(&mut self, name: &str, plugin: Plugin) -> Result<(), Never> {
    let Ok(label) = plugin.label();
    self
      .nodes
      .push(json!({"type": "builtin", "name": name, "label": label}));

    Ok(())
  }

  fn control(&mut self, name: &str, plugin: Plugin, control: Value) -> Result<(), Never> {
    let Ok(label) = plugin.label();
    self
      .nodes
      .push(json!({"type": "builtin", "name": name, "label": label, "control": control}));

    Ok(())
  }

  fn link(&mut self, output: impl Into<String>, input: impl Into<String>) -> Result<(), Never> {
    self.links.push(Link {
      output: Into::<String>::into(output),
      input: Into::<String>::into(input),
    });

    Ok(())
  }

  fn meter(&mut self, source: &str) -> Result<&'static str, Never> {
    self.nodes.push(json!({
      "type": "ladspa", "plugin": "console-playback-gain",
      "label": "console_gain_meter", "name": "console-meter",
      "control": {"Node low": "$meter_low", "Node high": "$meter_high"},
    }));
    let Ok(()) = self.link(source, "console-meter:Gain");

    Ok("console-meter:Through")
  }

  fn delay(&mut self, name: &str) -> Result<(), Never> {
    self.nodes.push(json!({
      "type": "builtin", "name": name, "label": "delay",
      "control": {"Delay (s)": LOOKAHEAD},
      "config": {"max-delay": LOOKAHEAD, "latency": LOOKAHEAD},
    }));

    Ok(())
  }

  fn biquad(&mut self, name: &str, coefficients: Vec<Value>) -> Result<(), Never> {
    self.nodes.push(json!({
      "type": "builtin", "name": name, "label": "bq_raw", "config": {"coefficients": coefficients},
    }));

    Ok(())
  }

  fn fir(&mut self, name: String, input: &str, [b0, b1, b2]: [f64; 3]) -> Result<String, Never> {
    let Ok(()) = self.biquad(
      &name,
      vec![json!({
        "rate": 48000, "b0": b0, "b1": b1, "b2": b2, "a0": 1, "a1": 0, "a2": 0,
      })],
    );
    let Ok(()) = self.link(input, format!("{name}:In"));

    Ok(format!("{name}:Out"))
  }

  fn greatest(&mut self, name: &str, signals: &[String]) -> Result<String, Never> {
    let mut previous = None;
    let mut next_index = 1_u32;
    let mut current = String::new();
    let mut port = 9_u8;

    for signal in signals {
      match port.cmp(&8) {
        Ordering::Greater => {
          current = format!("{name}-{next_index}");
          let Ok(()) = self.node(&current, Plugin::Maximum);
          port = match previous.replace(format!("{current}:Out")) {
            Some(source) => {
              let Ok(()) = self.link(source, format!("{current}:In 1"));

              2
            }
            None => 1,
          };
        }
        Ordering::Less | Ordering::Equal => {}
      }

      let Ok(()) = self.link(signal.as_str(), format!("{current}:In {port}"));
      port = port.saturating_add(1);
      next_index = next_index.saturating_add(1);
    }

    Ok(match previous {
      Some(output) => output,
      None => String::new(),
    })
  }
}

impl Shape {
  fn graph(self, channels: u8) -> Result<Graph, Never> {
    match self {
      Self::Indexed => indexed(channels),
      Self::Output(meter) => {
        let Ok(mut graph) = dynamic(channels, 150, Boost::Disabled, Meter::Unavailable);
        let Ok(()) = true_peak(&mut graph, meter);

        Ok(graph)
      }
      Self::Stream(boost, meter) => dynamic(channels, 55, boost, meter),
    }
  }
}

fn indexed(channels: u8) -> Result<Graph, Never> {
  let mut graph = Graph::default();

  for channel in 1..=channels {
    let input = format!("indexed-in-{channel}");
    let output = format!("indexed-out-{channel}");
    let Ok(()) = graph.control(&input, Plugin::Linear, json!({"Mult": "$first_gain"}));
    let Ok(()) = graph.control(&output, Plugin::Linear, json!({"Mult": "$second_gain"}));
    let Ok(()) = graph.link(format!("{input}:Out"), format!("{output}:In"));
    graph.inputs.push(format!("{input}:In"));
    graph.outputs.push(format!("{output}:Out"));
  }

  Ok(graph)
}

fn history(graph: &mut Graph) -> Result<(), Never> {
  let coefficients = RATES
    .into_iter()
    .map(|rate| {
      let decay = (-1.0 / (3.0 * f64::from(rate))).exp();
      json!({"rate": rate, "b0": 1.0 - decay, "b1": 0, "b2": 0, "a0": 1, "a1": -decay, "a2": 0})
    })
    .collect();
  let Ok(()) = graph.biquad("history", coefficients);
  let Ok(()) = graph.control(
    "history-floor",
    Plugin::Linear,
    json!({"Mult": "$history_scale", "Add": "$history_bias"}),
  );
  let Ok(()) = graph.control(
    "history-bound",
    Plugin::Clamp,
    json!({"Min": "$gain_floor", "Max": "$history_max"}),
  );
  let Ok(()) = graph.link("level:Out", "history:In");
  let Ok(()) = graph.link("history:Out", "history-floor:In");
  let Ok(()) = graph.link("history-floor:Out", "history-bound:In");
  let Ok(()) = graph.link("history-bound:Out", "limit:In 4");

  Ok(())
}

fn gain_floor(graph: &mut Graph, boost: Boost) -> Result<(), Never> {
  match boost {
    Boost::Enabled => {
      let Ok(()) = graph.control("boost-scale-first", Plugin::Linear, json!({"Mult": 10}));
      let Ok(()) = graph.control("boost-scale-second", Plugin::Linear, json!({"Mult": 10}));
      let Ok(()) = graph.control(
        "boost-floor",
        Plugin::Linear,
        json!({"Mult": "$boost_scale", "Add": "$boost_bias"}),
      );
      let Ok(()) = graph.control(
        "gain-floor",
        Plugin::Clamp,
        json!({"Min": "$gain_floor", "Max": "$ceiling"}),
      );
      let Ok(()) = graph.link("level:Out", "boost-scale-first:In");
      let Ok(()) = graph.link("boost-scale-first:Out", "boost-scale-second:In");
      let Ok(()) = graph.link("boost-scale-second:Out", "boost-floor:In");
      let Ok(()) = graph.link("boost-floor:Out", "gain-floor:In");
      let Ok(()) = history(graph);
    }
    Boost::Disabled => {
      let Ok(()) = graph.control(
        "gain-floor",
        Plugin::Linear,
        json!({"Mult": 0, "Add": "$ceiling"}),
      );
      let Ok(()) = graph.link("level:Out", "gain-floor:In");
    }
  }

  let Ok(()) = graph.link("gain-floor:Out", "limit:In 3");

  Ok(())
}

fn detector(attack: u32) -> Result<Graph, Never> {
  let mut graph = Graph::default();
  let Ok(()) = graph.node("square", Plugin::Multiply);
  let Ok(()) = graph.control("attack", Plugin::LowPass, json!({"Freq": attack, "Q": 0.5}));
  let Ok(()) = graph.control("release", Plugin::LowPass, json!({"Freq": 13, "Q": 0.5}));
  let Ok(()) = graph.node("power", Plugin::Maximum);
  let Ok(()) = graph.control(
    "positive",
    Plugin::Clamp,
    json!({"Min": 0, "Max": HEADROOM * HEADROOM}),
  );
  let Ok(()) = graph.node("level", Plugin::SquareRoot);
  let Ok(()) = graph.control(
    "sustained-limit",
    Plugin::Linear,
    json!({"Mult": "$sustained_limit"}),
  );
  let Ok(()) = graph.delay("peak-delay");
  let Ok(()) = graph.node("limit", Plugin::Maximum);
  let Ok(()) = graph.node("reciprocal", Plugin::Reciprocal);
  let Ok(()) = graph.control("gain", Plugin::Linear, json!({"Mult": "$ceiling"}));

  for (source, target) in [
    ("square:Out", "attack:In"),
    ("attack:Out", "release:In"),
    ("attack:Out", "power:In 1"),
    ("release:Out", "power:In 2"),
    ("power:Out", "positive:In"),
    ("positive:Out", "level:In"),
    ("level:Out", "sustained-limit:In"),
    ("sustained-limit:Out", "limit:In 1"),
    ("peak-delay:Out", "limit:In 2"),
    ("limit:Out", "reciprocal:In"),
    ("reciprocal:Out", "gain:In"),
  ] {
    let Ok(()) = graph.link(source, target);
  }

  Ok(graph)
}

fn dynamic(channels: u8, attack: u32, boost: Boost, meter: Meter) -> Result<Graph, Never> {
  let Ok(mut graph) = detector(attack);
  let Ok(()) = gain_floor(&mut graph, boost);
  let Ok(gain) = match meter {
    Meter::Available => graph.meter("gain:Out"),
    Meter::Unavailable => Ok("gain:Out"),
  };
  let mut magnitudes = Vec::new();

  for channel in 1..=channels {
    let sample = format!("channel-{channel}-sample");
    let magnitude = format!("channel-{channel}-magnitude");
    let delay = format!("channel-{channel}-delay");
    let mixed = format!("channel-{channel}-output");
    let Ok(()) = graph.control(
      &sample,
      Plugin::Clamp,
      json!({"Min": -HEADROOM, "Max": HEADROOM}),
    );
    let Ok(()) = graph.node(&magnitude, Plugin::Abs);
    let Ok(()) = graph.delay(&delay);
    let Ok(()) = graph.node(&mixed, Plugin::Multiply);
    let Ok(()) = graph.link(format!("{sample}:Out"), format!("{magnitude}:In"));
    let Ok(()) = graph.link(format!("{sample}:Out"), format!("{delay}:In"));
    let Ok(()) = graph.link(format!("{delay}:Out"), format!("{mixed}:In 1"));
    let Ok(()) = graph.link(gain, format!("{mixed}:In 2"));
    magnitudes.push(format!("{magnitude}:Out"));
    graph.inputs.push(format!("{sample}:In"));
    graph.outputs.push(format!("{mixed}:Out"));
  }

  let Ok(maximum) = graph.greatest("maximum", &magnitudes);

  for port in ["square:In 1", "square:In 2", "peak-delay:In"] {
    let Ok(()) = graph.link(maximum.as_str(), port);
  }

  Ok(graph)
}

fn interpolation_weights() -> Result<[f64; 12], Never> {
  let mut weights = [0.0_f64; 12];

  for phase in 0_u32..4 {
    let taps = std::array::from_fn::<_, 12, _>(|tap| {
      let Ok(position) = console_core_number_conversion::wrapped::<_, u32>(tap);
      let sample = f64::from(position);
      let x = sample - 5.0 - f64::from(phase) / 4.0;
      let sinc = match (phase, position) {
        (0, 5) => 1.0,
        _ => (PI * x).sin() / (PI * x),
      };
      let angle = 2.0 * PI * sample / 11.0;
      (0.42 - 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos()) * sinc
    });
    let sum: f64 = taps.iter().sum();

    for (weight, tap) in weights.iter_mut().zip(taps) {
      *weight = weight.max((tap / sum).abs());
    }
  }

  Ok(weights)
}

fn bound_channel(
  graph: &mut Graph,
  signal: &str,
  channel: u32,
  weights: &[[f64; 2]; 6],
) -> Result<(String, String), Never> {
  let prefix = format!("true-peak-{channel}");
  let absolute = format!("{prefix}-abs");
  let sum = format!("{prefix}-sum");
  let Ok(()) = graph.node(&absolute, Plugin::Abs);
  let Ok(()) = graph.node(&sum, Plugin::Mixer);
  let Ok(()) = graph.link(signal, format!("{absolute}:In"));
  let mut age = format!("{absolute}:Out");
  let mut sample = signal.to_owned();

  for (pair, &[first, second]) in (1_u32..=6).zip(weights) {
    let Ok(contribution) = graph.fir(format!("{prefix}-fir-{pair}"), &age, [first, second, 0.0]);
    let Ok(()) = graph.link(contribution, format!("{sum}:In {pair}"));

    match pair.cmp(&6) {
      Ordering::Less => {
        let Ok(next) = graph.fir(format!("{prefix}-abs-delay-{pair}"), &age, [0.0, 0.0, 1.0]);
        let Ok(delayed) = graph.fir(format!("{prefix}-delay-{pair}"), &sample, [0.0, 0.0, 1.0]);
        age = next;
        sample = delayed;
      }
      Ordering::Equal | Ordering::Greater => {}
    }
  }

  let Ok(delayed) = graph.fir(format!("{prefix}-last"), &sample, [0.0, 1.0, 0.0]);

  Ok((format!("{sum}:Out"), delayed))
}

fn true_peak(graph: &mut Graph, meter: Meter) -> Result<(), Never> {
  let Ok(weights) = interpolation_weights();
  let [a, b, c, d, e, f, g, h, i, j, k, l] = weights;
  let pairs = [[a, b], [c, d], [e, f], [g, h], [i, j], [k, l]];
  let signals = std::mem::take(&mut graph.outputs);
  let mut bounds = Vec::new();
  let mut delayed = Vec::new();

  for (channel, signal) in (1_u32..).zip(signals) {
    let Ok((bound, sample)) = bound_channel(graph, &signal, channel, &pairs);
    bounds.push(bound);
    delayed.push(sample);
  }

  let Ok(mut age) = graph.greatest("true-peak-channels", &bounds);
  let mut window = vec![age.clone()];

  for step in 1_u32..=11 {
    let Ok(next) = graph.fir(format!("true-peak-window-{step}"), &age, [0.0, 1.0, 0.0]);
    age = next;
    window.push(age.clone());
  }

  let Ok(bound) = graph.greatest("true-peak-maximum", &window);
  let Ok(()) = graph.control(
    "true-peak-floor",
    Plugin::Clamp,
    json!({"Min": "$ceiling", "Max": HEADROOM}),
  );
  let Ok(()) = graph.node("true-peak-recip", Plugin::Reciprocal);
  let Ok(()) = graph.control(
    "true-peak-gain",
    Plugin::Linear,
    json!({"Mult": "$ceiling"}),
  );
  let Ok(()) = graph.link(bound, "true-peak-floor:In");
  let Ok(()) = graph.link("true-peak-floor:Out", "true-peak-recip:In");
  let Ok(()) = graph.link("true-peak-recip:Out", "true-peak-gain:In");

  match meter {
    Meter::Available => {
      let Ok(()) = graph.node("combined-gain", Plugin::Multiply);
      let Ok(()) = graph.link("gain:Out", "combined-gain:In 1");
      let Ok(()) = graph.link("true-peak-gain:Out", "combined-gain:In 2");
      let Ok(_mixed) = graph.meter("combined-gain:Out");
    }
    Meter::Unavailable => {}
  }

  for (channel, sample) in (1_u32..).zip(delayed) {
    let output = format!("true-peak-output-{channel}");
    let Ok(()) = graph.node(&output, Plugin::Multiply);
    let Ok(()) = graph.link(sample, format!("{output}:In 1"));
    let Ok(()) = graph.link("true-peak-gain:Out", format!("{output}:In 2"));
    graph.outputs.push(format!("{output}:Out"));
  }

  Ok(())
}

const SHAPES: [(&str, Shape); 7] = [
  ("indexed", Shape::Indexed),
  ("output", Shape::Output(Meter::Unavailable)),
  ("output_meter", Shape::Output(Meter::Available)),
  ("stream", Shape::Stream(Boost::Disabled, Meter::Unavailable)),
  (
    "stream_meter",
    Shape::Stream(Boost::Disabled, Meter::Available),
  ),
  ("boosted", Shape::Stream(Boost::Enabled, Meter::Unavailable)),
  (
    "boosted_meter",
    Shape::Stream(Boost::Enabled, Meter::Available),
  ),
];

fn install_templates() -> io::Result<()> {
  let Ok(state) = Base::State.user();
  let base = state.ok_or(io::ErrorKind::NotFound)?;
  let wireplumber = base.join("wireplumber");
  let channels: Vec<u8> = (1..=64).collect();
  let Ok(cores) = console_operating_system_linux::cpu::cores();
  let written = for_each(cores, &channels, |channel| {
    channel_templates(&wireplumber, *channel)
  })
  .map_err(io::Error::other)?;

  for outcome in written {
    outcome?;
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "the filename is a fixed prefix followed by a decimal channel count"
  )
)]
fn channel_templates(state: &Path, channels: u8) -> io::Result<()> {
  let name = format!("console-playback-graphs-v1-{channels}");
  let mut data = Vec::new();
  writeln!(data, "[{name}]")?;

  for (key, shape) in SHAPES {
    write!(data, "{key}=")?;
    let Ok(graph) = shape.graph(channels);
    serde_json::to_writer(&mut data, &graph).map_err(io::Error::other)?;
    data.push(b'\n');
  }

  console_core_atomic_writes::whole_with_folders(&state.join(name), &data)
    .map_err(io::Error::other)
}

pub(super) fn prepare() -> Result<ExitCode, Never> {
  Ok(match install_templates() {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!(
        "console-sound-effect: could not install WirePlumber graph templates: {fault}"
      );
      ExitCode::FAILURE
    }
  })
}
