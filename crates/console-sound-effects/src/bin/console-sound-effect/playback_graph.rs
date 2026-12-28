//! PipeWire filter-chain descriptions for the WirePlumber routing hook.
//!
//! PipeWire limits linear multipliers to magnitude ten. The true-peak graph
//! bounds each of the four interpolation phases so neighboring samples can
//! have distinct gains. The graph uses ASCII keys, ports, and
//! placeholders so its compact JSON fits on one unescaped GKeyFile line.
//! Each programme stream estimates its level in its LADSPA instance. The mix
//! uses first-order sections for sustained overload and a true-peak stage
//! after the equalizer.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_time::Duration;
use std::cmp::Ordering;
use std::f64::consts::PI;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_concurrency::{Cores, Effect, for_each};
use console_core_atomic_writes::LocalFiles;
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_sound_effects::gain::{self, LocalGain};
use serde::Serialize;
use serde_json::{Value, json};

const HEADROOM: f64 = 10.0;
const STREAM_LOOKAHEAD: Duration = Duration::from_millis(5);
const PEAK_LOOKAHEAD: Duration = Duration::from_micros(15_625);
const LEVEL_ATTACK_HZ: u32 = 10;
const MIX_ATTACK: Duration = Duration::from_millis(180);
const MIX_RELEASE: Duration = Duration::from_millis(550);
const RATES: [u32; 10] = [
  8000, 16000, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000,
];

#[derive(Clone, Copy)]
enum Meter {
  Unavailable,
  Available,
}

#[derive(Clone, Copy)]
enum GainPath {
  Programme,
  Call(Meter),
  Output,
}

#[derive(Clone, Copy)]
enum Shape {
  Indexed,
  Output(Meter),
  Programme,
  Call(Meter),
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
  HighShelf,
  Linear,
  LowPass,
  LowShelf,
  Maximum,
  Mixer,
  Multiply,
  Peaking,
  Reciprocal,
  SquareRoot,
}

impl Plugin {
  fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Abs => "abs",
      Self::Clamp => "clamp",
      Self::HighShelf => "bq_highshelf",
      Self::Linear => "linear",
      Self::LowPass => "bq_lowpass",
      Self::LowShelf => "bq_lowshelf",
      Self::Maximum => "max",
      Self::Mixer => "mixer",
      Self::Multiply => "mult",
      Self::Peaking => "bq_peaking",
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

  fn delay(&mut self, name: &str, latency: Duration) -> Result<(), Never> {
    let seconds = latency.as_secs_f64();
    self.nodes.push(json!({
      "type": "builtin", "name": name, "label": "delay",
      "control": {"Delay (s)": seconds},
      "config": {"max-delay": 2.0 * seconds, "latency": seconds},
    }));

    Ok(())
  }

  fn biquad(&mut self, name: &str, coefficients: Vec<Value>) -> Result<(), Never> {
    self.nodes.push(json!({
      "type": "builtin", "name": name, "label": "bq_raw", "config": {"coefficients": coefficients},
    }));

    Ok(())
  }

  fn smooth(&mut self, name: &str, time_constant: Duration) -> Result<(), Never> {
    let seconds = time_constant.as_secs_f64();
    let coefficients = RATES
      .into_iter()
      .map(|rate| {
        let decay = (-1.0 / (seconds * f64::from(rate))).exp();
        json!({"rate": rate, "b0": 1.0 - decay, "b1": 0, "b2": 0, "a0": 1, "a1": -decay, "a2": 0})
      })
      .collect();

    self.biquad(name, coefficients)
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
      port = port.within_limits_add(1);
      next_index = next_index.within_limits_add(1);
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
        let Ok(mut graph) = dynamic(channels, GainPath::Output);
        let Ok(()) = true_peak(&mut graph, meter);

        Ok(graph)
      }
      Self::Programme => dynamic(channels, GainPath::Programme),
      Self::Call(meter) => dynamic(channels, GainPath::Call(meter)),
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

fn programme() -> Result<Graph, Never> {
  let mut graph = Graph::default();
  graph.nodes.push(json!({
    "type": "ladspa", "plugin": "console-playback-processor",
    "label": "console_programme_gain", "name": "programme",
    "control": {
      "Target": "$target", "Ceiling": "$ceiling", "Maximum boost": "$max_gain",
      "Noise floor": "$noise_floor", "Full boost level": "$full_gain_level",
    },
  }));
  Ok(graph)
}

fn detector(path: GainPath) -> Result<Graph, Never> {
  let mut graph = Graph::default();

  match path {
    GainPath::Programme => return programme(),
    GainPath::Call(_) => {
      let Ok(()) = graph.control(
        "attack",
        Plugin::LowPass,
        json!({"Freq": LEVEL_ATTACK_HZ, "Q": 0.5}),
      );
      let Ok(()) = graph.control("release", Plugin::LowPass, json!({"Freq": 13, "Q": 0.5}));
      let Ok(()) = graph.link("square:Out", "attack:In");
    }
    GainPath::Output => {
      let Ok(()) = graph.smooth("mix-power", MIX_ATTACK);
      let Ok(()) = graph.smooth("attack", MIX_ATTACK);
      let Ok(()) = graph.smooth("release", MIX_RELEASE);
      let Ok(()) = graph.link("square:Out", "mix-power:In");
      let Ok(()) = graph.link("mix-power:Out", "attack:In");
    }
  }

  let Ok(()) = graph.node("square", Plugin::Multiply);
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
  let Ok(()) = graph.node("limit", Plugin::Maximum);

  let Ok(()) = graph.control(
    "gain-floor",
    Plugin::Linear,
    json!({"Mult": 0, "Add": "$ceiling"}),
  );
  let Ok(()) = graph.link("level:Out", "gain-floor:In");

  let Ok(()) = graph.node("reciprocal", Plugin::Reciprocal);
  let Ok(()) = graph.control("gain", Plugin::Linear, json!({"Mult": "$ceiling"}));

  for (source, target) in [
    ("attack:Out", "release:In"),
    ("attack:Out", "power:In 1"),
    ("release:Out", "power:In 2"),
    ("power:Out", "positive:In"),
    ("positive:Out", "level:In"),
    ("level:Out", "sustained-limit:In"),
    ("sustained-limit:Out", "limit:In 1"),
    ("gain-floor:Out", "limit:In 3"),
    ("limit:Out", "reciprocal:In"),
    ("reciprocal:Out", "gain:In"),
  ] {
    let Ok(()) = graph.link(source, target);
  }

  Ok(graph)
}

fn selected_gain(graph: &mut Graph, path: GainPath) -> Result<&'static str, Never> {
  match path {
    GainPath::Programme => graph.meter("programme:Gain"),
    GainPath::Call(Meter::Available) => graph.meter("gain:Out"),
    GainPath::Call(Meter::Unavailable) => Ok("gain:Out"),
    GainPath::Output => {
      let Ok(()) = graph.control(
        "output-gain",
        Plugin::Linear,
        json!({"Mult": "$output_mult", "Add": "$output_add"}),
      );
      let Ok(()) = graph.link("gain:Out", "output-gain:In");

      Ok("output-gain:Out")
    }
  }
}

fn dynamic(channels: u8, path: GainPath) -> Result<Graph, Never> {
  let Ok(mut graph) = detector(path);
  let Ok(gain) = selected_gain(&mut graph, path);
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
    let Ok(()) = graph.node(&mixed, Plugin::Multiply);
    let Ok(()) = graph.link(format!("{sample}:Out"), format!("{magnitude}:In"));
    let source = match path {
      GainPath::Programme | GainPath::Call(_) => {
        let Ok(()) = graph.delay(&delay, STREAM_LOOKAHEAD);
        let Ok(()) = graph.link(format!("{sample}:Out"), format!("{delay}:In"));

        format!("{delay}:Out")
      }
      GainPath::Output => format!("{sample}:Out"),
    };
    let Ok(()) = graph.link(source, format!("{mixed}:In 1"));
    let Ok(()) = graph.link(gain, format!("{mixed}:In 2"));
    magnitudes.push(format!("{magnitude}:Out"));
    graph.inputs.push(format!("{sample}:In"));
    graph.outputs.push(format!("{mixed}:Out"));
  }

  let Ok(maximum) = graph.greatest("maximum", &magnitudes);

  let Ok(()) = link_detector(&mut graph, path, &maximum);

  Ok(graph)
}

fn link_detector(graph: &mut Graph, path: GainPath, maximum: &str) -> Result<(), Never> {
  let peak_input = match path {
    GainPath::Programme => {
      let Ok(()) = graph.link(maximum, "programme:Magnitude");
      Some("programme:Delayed peak")
    }
    GainPath::Call(_) | GainPath::Output => {
      let Ok(()) = graph.link(maximum, "square:In 1");
      let Ok(()) = graph.link(maximum, "square:In 2");

      match path {
        GainPath::Call(_) => Some("limit:In 2"),
        GainPath::Programme | GainPath::Output => None,
      }
    }
  };

  link_detector_with_peak_input(graph, maximum, peak_input)
}

fn link_detector_with_peak_input(
  graph: &mut Graph,
  maximum: &str,
  peak_input: Option<&str>,
) -> Result<(), Never> {
  match peak_input {
    Some(port) => {
      let Ok(()) = graph.delay("peak-delay", STREAM_LOOKAHEAD);
      let Ok(()) = graph.link(maximum, "peak-delay:In");
      graph.link("peak-delay:Out", port)
    }
    None => Ok(()),
  }
}

fn interpolation_weights() -> Result<[[f64; 12]; 4], Never> {
  Ok([0_u32, 1, 2, 3].map(|phase| {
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
    taps.map(|tap| (tap / sum).abs())
  }))
}

fn bound_phase(
  graph: &mut Graph,
  name: &str,
  ages: &[String],
  &[a, b, c, d, e, f, g, h, i, j, k, l]: &[f64; 12],
) -> Result<String, Never> {
  let sum = format!("{name}-sum");
  let Ok(()) = graph.node(&sum, Plugin::Mixer);
  let pairs = [[a, b], [c, d], [e, f], [g, h], [i, j], [k, l]];

  for (pair, (age, [first, second])) in (1_u32..).zip(ages.iter().zip(pairs)) {
    let Ok(contribution) = graph.fir(format!("{name}-fir-{pair}"), age, [first, second, 0.0]);
    let Ok(()) = graph.link(contribution, format!("{sum}:In {pair}"));
  }

  Ok(format!("{sum}:Out"))
}

fn bound_channel(
  graph: &mut Graph,
  signal: &str,
  channel: u32,
  weights: &[[f64; 12]; 4],
) -> Result<(String, String), Never> {
  let prefix = format!("true-peak-{channel}");
  let absolute = format!("{prefix}-abs");
  let Ok(()) = graph.node(&absolute, Plugin::Abs);
  let Ok(()) = graph.link(signal, format!("{absolute}:In"));
  let mut age = format!("{absolute}:Out");
  let mut sample = signal.to_owned();
  let mut ages = vec![age.clone()];

  for pair in 1_u32..=5 {
    let Ok(next) = graph.fir(format!("{prefix}-abs-delay-{pair}"), &age, [0.0, 0.0, 1.0]);
    let Ok(delayed) = graph.fir(format!("{prefix}-delay-{pair}"), &sample, [0.0, 0.0, 1.0]);
    age = next;
    sample = delayed;
    ages.push(age.clone());
  }

  let [whole, quarter, half, three_quarters] = weights;
  let phases = [(0_u32, whole), (1, quarter), (2, half), (3, three_quarters)];
  let mut bounds = [const { String::new() }; 4];

  for (bound, (phase, phase_weights)) in bounds.iter_mut().zip(phases) {
    let Ok(output) = bound_phase(
      graph,
      &format!("{prefix}-phase-{phase}"),
      &ages,
      phase_weights,
    );
    *bound = output;
  }

  let Ok(bound) = graph.greatest(&format!("{prefix}-phases"), &bounds);
  let Ok(delayed) = graph.fir(format!("{prefix}-last"), &sample, [0.0, 1.0, 0.0]);

  Ok((bound, delayed))
}

fn true_peak(graph: &mut Graph, meter: Meter) -> Result<(), Never> {
  let Ok(weights) = interpolation_weights();
  let signals = std::mem::take(&mut graph.outputs);
  let mut bounds = Vec::new();
  let mut delayed = Vec::new();

  for (channel, signal) in (1_u32..).zip(signals) {
    let Ok(tone) = equalized(graph, signal, channel);
    let Ok((bound, sample)) = bound_channel(graph, &tone, channel, &weights);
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
  let Ok(()) = graph.delay("true-peak-gain-delay", PEAK_LOOKAHEAD);
  graph.nodes.push(json!({
    "type": "ladspa", "plugin": "console-playback-processor",
    "label": "console_peak_gain", "name": "true-peak-envelope",
  }));
  let Ok(()) = graph.link("true-peak-gain:Out", "true-peak-envelope:Limit");
  let Ok(()) = graph.link("true-peak-gain:Out", "true-peak-gain-delay:In");
  let Ok(()) = graph.link("true-peak-gain-delay:Out", "true-peak-envelope:Bound");

  match meter {
    Meter::Available => {
      let Ok(()) = graph.node("combined-gain", Plugin::Multiply);
      let Ok(()) = graph.link("output-gain:Out", "combined-gain:In 1");
      let Ok(()) = graph.link("true-peak-envelope:Gain", "combined-gain:In 2");
      let Ok(_mixed) = graph.meter("combined-gain:Out");
    }
    Meter::Unavailable => {}
  }

  for (channel, sample) in (1_u32..).zip(delayed) {
    let output = format!("true-peak-output-{channel}");
    let lookahead = format!("true-peak-lookahead-{channel}");
    let Ok(()) = graph.node(&output, Plugin::Multiply);
    let Ok(()) = graph.delay(&lookahead, PEAK_LOOKAHEAD);
    let Ok(()) = graph.link(sample, format!("{lookahead}:In"));
    let Ok(()) = graph.link(format!("{lookahead}:Out"), format!("{output}:In 1"));
    let Ok(()) = graph.link("true-peak-envelope:Gain", format!("{output}:In 2"));
    graph.outputs.push(format!("{output}:Out"));
  }

  Ok(())
}

fn equalized(graph: &mut Graph, mut source: String, channel: u32) -> Result<String, Never> {
  for (band, filter, frequency) in [
    ("bass", Plugin::LowShelf, 120),
    ("mid", Plugin::Peaking, 1000),
    ("treble", Plugin::HighShelf, 6000),
  ] {
    let node = format!("eq-{band}-{channel}");
    let Ok(()) = graph.control(
      &node,
      filter,
      json!({"Freq": frequency, "Q": 0.707, "Gain": format!("${band}_gain")}),
    );
    let Ok(()) = graph.link(source, format!("{node}:In"));
    source = format!("{node}:Out");
  }

  Ok(source)
}

const SHAPES: [(&str, Shape); 6] = [
  ("indexed", Shape::Indexed),
  ("output", Shape::Output(Meter::Unavailable)),
  ("output_meter", Shape::Output(Meter::Available)),
  ("call", Shape::Call(Meter::Unavailable)),
  ("call_meter", Shape::Call(Meter::Available)),
  ("programme_meter", Shape::Programme),
];

trait TemplateServices: Sync {
  fn install_processors(&mut self) -> io::Result<()>;

  fn state_path(&mut self) -> Result<Option<PathBuf>, Never>;

  fn cores(&mut self) -> Result<Cores, Never>;

  fn write(&self, at: &Path, bytes: &[u8]) -> io::Result<()>;
}

struct LocalTemplates;

impl TemplateServices for LocalTemplates {
  fn install_processors(&mut self) -> io::Result<()> {
    LocalGain::run(gain::prepare_playback_processors())
  }

  fn state_path(&mut self) -> Result<Option<PathBuf>, Never> {
    LocalPlaces::run(Base::State.user())
  }

  fn cores(&mut self) -> Result<Cores, Never> {
    use console_operating_system::processor_budget::{SystemProcessorBudget, cores};

    SystemProcessorBudget::run(cores())
  }

  fn write(&self, at: &Path, bytes: &[u8]) -> io::Result<()> {
    LocalFiles::run(console_core_atomic_writes::whole_with_folders(at, bytes))
      .map_err(io::Error::other)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn install_templates<Dependency: TemplateServices>() -> impl Effect<(), io::Error, Dependency> {
  |services: &mut Dependency| install_with(services)
}

fn install_with(services: &mut impl TemplateServices) -> io::Result<()> {
  services.install_processors()?;
  let Ok(state) = services.state_path();
  let base = state.ok_or(io::ErrorKind::NotFound)?;
  let wireplumber = base.join("wireplumber");
  let channels: Vec<u8> = (1..=64).collect();
  let Ok(cores) = services.cores();
  let written = for_each(cores, &channels, |channel| {
    channel_templates(&wireplumber, *channel, services)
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
fn channel_templates(
  state: &Path,
  channels: u8,
  services: &impl TemplateServices,
) -> io::Result<()> {
  let name = format!("console-playback-graphs-v4-{channels}");
  let mut data = Vec::new();
  writeln!(data, "[{name}]")?;

  for (key, shape) in SHAPES {
    write!(data, "{key}=")?;
    let Ok(graph) = shape.graph(channels);
    serde_json::to_writer(&mut data, &graph).map_err(io::Error::other)?;
    data.push(b'\n');
  }

  services.write(&state.join(name), &data)
}

pub(super) fn prepare() -> Result<ExitCode, Never> {
  Ok(match install_templates().run(&mut LocalTemplates) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      console_core_logging::warn!(
        "console-sound-effect: could not install WirePlumber graph templates: {fault}"
      );
      ExitCode::FAILURE
    }
  })
}
