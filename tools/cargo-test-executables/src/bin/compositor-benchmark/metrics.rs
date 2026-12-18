use super::{BATCHES, Result};
use std::collections::BTreeMap;

pub type Metrics = BTreeMap<String, f64>;

fn value<'a>(line: &'a str, field: &str) -> Result<&'a str> {
  Ok(
    line
      .split_once(field)
      .and_then(|(_, tail)| tail.split_whitespace().next())
      .ok_or_else(|| format!("Missing {field} in {line}"))?,
  )
}

pub fn parse(log: &str, render: bool) -> Result<Metrics> {
  let mut metrics = BTreeMap::new();
  let mut batches = 0;
  for line in log.lines() {
    if render {
      for angle in [90, 270] {
        let marker = format!("Degrees{angle} scanout rotation, 96 frames, ");
        if line.contains(&marker) {
          metrics.insert(
            format!("rotate {angle} ms"),
            value(line, &marker)?.parse::<f64>()?,
          );
        }
      }
      if line.contains("after dispatch ") {
        metrics.insert("focus ns".into(), value(line, "after dispatch ")?.parse()?);
      }
    } else if line.starts_with("batch=") {
      let size = value(line, "batch=")?;
      let name = match size {
        "0" => "sync/s".to_string(),
        "1" | "16" | "128" => format!("batch {size}/s"),
        _ => return Err(format!("Unexpected batch size {size}").into()),
      };
      metrics.insert(name, value(line, "/s=")?.parse()?);
    } else if line.starts_with("batch acknowledgment:") {
      if value(line, "n=")? != BATCHES {
        return Err("Unexpected batch count".into());
      }
      batches += 1;
    } else if let Some((mode, payload)) = line
      .strip_prefix("stateful_ui[")
      .and_then(|s| s.split_once("] END-TO-END "))
    {
      if !matches!(mode, "full_redraw" | "retained_dirty_rows") || value(payload, "n=")? != "1024"
      {
        return Err("Unexpected UI workload".into());
      }
      for p in [50, 95, 99] {
        metrics.insert(
          format!("{mode} p{p} ms"),
          value(payload, &format!("p{p}="))?.parse()?,
        );
      }
    }
  }
  if (render && metrics.len() != 3)
    || (!render && (metrics.len() != 10 || batches != 4))
    || metrics.values().any(|v| !v.is_finite() || *v <= 0.0)
  {
    return Err("Incomplete workload, inspect the raw logs".into());
  }
  Ok(metrics)
}

fn median(values: &mut [f64]) -> f64 {
  values.sort_by(f64::total_cmp);
  let mid = values.len() / 2;
  (values[mid] + values[(values.len() - 1) / 2]) / 2.0
}

// Invert the two-sided sign test. Pick the narrowest interval whose two
// binomial tails together exclude at most 5% of the probability mass.
fn interval(sorted: &[f64]) -> (f64, f64) {
  let n = sorted.len();
  let mut mass = 0.5_f64.powi(n as i32);
  let mut tail = mass;
  let mut rank = 0;
  while rank + 1 < n / 2 {
    mass *= (n - rank) as f64 / (rank + 1) as f64;
    if tail + mass > 0.025 {
      break;
    }
    tail += mass;
    rank += 1;
  }
  (sorted[rank], sorted[n - rank - 1])
}

pub struct Summary {
  pub before: f64,
  pub after: f64,
  pub delta: f64,
  pub low: f64,
  pub high: f64,
  pub verdict: &'static str,
}

pub fn summarize(key: &str, pairs: &[(f64, f64)], margin: f64) -> Summary {
  let (mut before, mut after): (Vec<_>, Vec<_>) = pairs.iter().copied().unzip();
  let mut changes: Vec<_> = pairs.iter().map(|(a, b)| 100.0 * (b / a - 1.0)).collect();
  let delta = median(&mut changes);
  let (low, high) = interval(&changes);
  let (min_loss, max_loss) = if key.ends_with("/s") {
    (-high, -low)
  } else {
    (low, high)
  };
  let verdict = if min_loss > margin {
    "slower"
  } else if max_loss < -margin {
    "faster"
  } else if min_loss >= -margin && max_loss <= margin {
    "stable"
  } else {
    "uncertain"
  };
  Summary {
    before: median(&mut before),
    after: median(&mut after),
    delta,
    low,
    high,
    verdict,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn direction_and_noise() {
    let repeated = [(100.0, 110.0); 6];
    assert_eq!(summarize("sync/s", &repeated, 3.0).verdict, "faster");
    assert_eq!(summarize("focus ns", &repeated, 3.0).verdict, "slower");
    assert_eq!(summarize("ms", &[(100.0, 99.0); 6], 3.0).verdict, "stable");
    let noisy = [(100.0, 90.0), (100.0, 110.0)].repeat(3);
    assert_eq!(summarize("ms", &noisy, 3.0).verdict, "uncertain");
    let values: Vec<_> = (0..24).map(f64::from).collect();
    assert_eq!(interval(&values), (6.0, 17.0));
  }

  #[test]
  fn percentages_preserve_pairing() {
    let pairs = [(1.0, 2.0), (10.0, 10.0), (100.0, 50.0)].repeat(4);
    assert_eq!(summarize("ms", &pairs, 3.0).delta, 0.0);
  }

  #[test]
  fn incomplete_workloads_fail() {
    let mut log = String::new();
    for size in [1, 16, 128, 0] {
      log.push_str(&format!(
        "batch={size} commits/s=123\nbatch acknowledgment: n=4096 p50=1\n"
      ));
    }
    for mode in ["full_redraw", "retained_dirty_rows"] {
      log.push_str(&format!(
        "stateful_ui[{mode}] END-TO-END n=1024 p50=1 ms p95=2 ms p99=3 ms\n"
      ));
    }
    assert_eq!(parse(&log, false).unwrap().len(), 10);
    assert!(parse(&log.replace("4096", "512"), false).is_err());
    assert!(parse(&log.replace("n=1024", "n=1"), false).is_err());
    assert!(parse("", true).is_err());
  }
}
