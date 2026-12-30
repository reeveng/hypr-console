//! Mermaid supplies both the semantic model and the routed geometry. Import a
//! whole diagram or preserve it as one picture, never a partial set of nodes.
mod layout;
mod scene;

use console_core_number_conversion::fitted;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use merman::svg::SvgPipeline;
use merman::{OperationControl, RenderOutput, RenderRequest, Renderer, SvgRequest};
use serde_json::Value;

#[derive(Debug)]
pub enum Error {
  TooLong,
  Absent,
  Render(Box<merman::RenderError>),
  Invalid(serde_json::Error),
  Incomplete,
}

impl std::fmt::Display for Error {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::TooLong => out.write_str("The diagram exceeds the drawing size limit."),
      Self::Absent => out.write_str("The block has no Mermaid diagram."),
      Self::Render(fault) => write!(out, "Could not render Mermaid. {fault}"),
      Self::Invalid(fault) => write!(out, "Could not encode the diagram. {fault}"),
      Self::Incomplete => out.write_str("The diagram could not be converted."),
    }
  }
}

impl std::error::Error for Error {}

struct Conversion;

enum Stage {
  Layout,
  Picture,
  Finished(Result<Value, Error>),
}

enum Reply {
  Layout(Result<Option<Value>, Error>),
  Picture(Result<Value, Error>),
}

enum Work {
  Place,
  Render,
}

impl EffectDependencies for Work {
  fn services(&self) -> Result<&'static [Service], Never> {
    #[cfg(target_arch = "wasm32")]
    return Ok(&[Service::Compute]);
    #[cfg(not(target_arch = "wasm32"))]
    Ok(&[Service::Compute, Service::Clock])
  }
}

#[doc = "Reject unknown services."]
#[doc = "Owner = One conversion driver owns the input, renderer and operation control."]
#[doc = "Lifetime = 1 conversion through layout and optional picture rendering"]
#[doc = "Cost = 2 compute requests at most per fresh conversion"]
#[doc = "Failure = The provider error becomes the terminal conversion result."]
#[doc = "Recovery = Resume only the pending stage for the same source."]
#[doc = "Late events = Replies for another stage or a finished conversion have no effect."]
#[doc = "Authorize Initialize by conversion caller -> Place, Render"]
#[doc = "Authorize Layout by layout provider -> Render"]
#[doc = "Authorize Picture by picture renderer -> none"]
impl SingleEffectMachine for Conversion {
  type Input = ();
  type State = Stage;
  type Request = Reply;
  type Effect = Work;

  fn initialize(
    _input: &(),
    previous: Option<Stage>,
  ) -> Result<SingleTransition<Stage, Work>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Stage::Layout,
    };
    let effect = match &state {
      Stage::Layout => Some(Work::Place),
      Stage::Picture => Some(Work::Render),
      Stage::Finished(_) => None,
    };
    Ok(SingleTransition { state, effect })
  }

  fn handle(current: Stage, request: Reply) -> Result<SingleTransition<Stage, Work>, Never> {
    let (state, effect) = match (current, request) {
      (Stage::Layout, Reply::Layout(Ok(None))) => (Stage::Picture, Some(Work::Render)),
      (Stage::Layout, Reply::Layout(Ok(Some(scene)))) => (Stage::Finished(Ok(scene)), None),
      (Stage::Layout, Reply::Layout(Err(fault))) => (Stage::Finished(Err(fault)), None),
      (Stage::Picture, Reply::Picture(result)) => (Stage::Finished(result), None),
      (unchanged, _) => (unchanged, None),
    };
    Ok(SingleTransition { state, effect })
  }
}

struct Driver<'a> {
  source: &'a str,
  renderer: Renderer,
  control: OperationControl,
}

impl Driver<'_> {
  fn perform(&mut self, work: Work) -> Result<Reply, Never> {
    Ok(match work {
      Work::Place => Reply::Layout(self.place()),
      Work::Render => Reply::Picture(self.picture()),
    })
  }

  fn render(&self, request: RenderRequest<'_>) -> Result<RenderOutput, Error> {
    self
      .renderer
      .render(request)
      .map_err(|fault| Error::Render(Box::new(fault)))
  }

  fn place(&self) -> Result<Option<Value>, Error> {
    let request =
      RenderRequest::layout_json(self.source, self.control.clone(), SvgRequest::default());
    let result = self.render(request)?;

    let Ok(layout) = result.into_layout_json();

    match layout {
      Some(output) => layout::editable(output.layout().as_value(), self.source),
      None => Err(Error::Absent),
    }
  }

  fn picture(&self) -> Result<Value, Error> {
    let options = SvgRequest {
      pipeline: Some(SvgPipeline::resvg_safe()),
      ..SvgRequest::default()
    };
    let output = self.render(RenderRequest::svg(
      self.source,
      self.control.clone(),
      options,
    ))?;

    let Ok(svg) = output.into_svg();

    match svg {
      Some(rendered) => scene::picture(self.source, &rendered),
      None => Err(Error::Absent),
    }
  }
}

pub fn convert(source: &str) -> Result<Value, Error> {
  let Ok(length) = fitted::<_, u32>(source.chars().count());

  match length {
    0 => return Err(Error::Absent),
    1..=50_000 => {}
    _ => return Err(Error::TooLong),
  }

  #[cfg(target_arch = "wasm32")]
  let control = OperationControl::new();
  #[cfg(not(target_arch = "wasm32"))]
  let control = OperationControl::new().with_deadline(console_core_time::Duration::from_secs(2));
  let mut driver = Driver {
    source,
    renderer: Renderer::new(),
    control,
  };
  let Ok(first) = Conversion::initialize(&(), None);

  match Conversion::run_effects(first, 2, &mut driver, |context, work| {
    let Ok(reply) = context.perform(work);
    reply
  }) {
    Ok(Stage::Finished(result)) => result,
    Ok(Stage::Layout | Stage::Picture) | Err(_) => Err(Error::Incomplete),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_iteration::reject::*;
  #[test]

  fn flowchart_preserves_quoted_arrows_and_routed_links() -> Result<(), Box<dyn std::error::Error>>
  {
    let source = "flowchart LR\nA[\"A --> B\"] --> B((Done))";
    let scene = convert(source)?;
    let elements = scene
      .get("elements")
      .and_then(Value::as_array)
      .ok_or("missing elements")?;
    assert_eq!(elements.len(), 5);
    let text = elements
      .iter()
      .find_map(|e| e.get("text"))
      .ok_or("missing label")?;
    assert_eq!(text, "A --> B");
    let edge = elements
      .iter()
      .find(|e| e.get("type").and_then(Value::as_str) == Some("arrow"))
      .ok_or("missing arrow")?;
    assert_eq!(
      edge
        .pointer("/startBinding/elementId")
        .and_then(Value::as_str),
      Some("node-A")
    );
    assert_eq!(
      edge
        .pointer("/endBinding/elementId")
        .and_then(Value::as_str),
      Some("node-B")
    );
    Ok(())
  }

  #[test]

  fn lifelines_and_messages_remain_editable() -> Result<(), Error> {
    let scene =
      convert("sequenceDiagram\nparticipant X as Alice\nX->>Bob: Hello\nBob-->>X: Bye")?;
    let items = scene
      .get("elements")
      .and_then(Value::as_array)
      .ok_or(Error::Incomplete)?;
    let count = |kind: &str| {
      items
        .iter()
        .reject(|e| e.get("type").and_then(Value::as_str) != Some(kind))
        .count()
    };
    assert_eq!(count("line"), 2);
    assert_eq!(count("arrow"), 2);
    assert_eq!(count("text"), 6);
    Ok(())
  }

  #[test]

  fn unsupported_layout_is_kept_as_one_picture_with_source() -> Result<(), Error> {
    let source = "pie\n\"Done\":2\n\"Todo\":4";
    let scene = convert(source)?;
    assert_eq!(
      scene
        .pointer("/elements/0/customData/mermaid")
        .and_then(Value::as_str),
      Some(source)
    );
    assert_eq!(
      scene
        .pointer("/files/mermaid-image/mimeType")
        .and_then(Value::as_str),
      Some("image/svg+xml")
    );
    assert!(matches!(convert(""), Err(Error::Absent)));
    assert!(matches!(convert(&"x".repeat(50_001)), Err(Error::TooLong)));
    Ok(())
  }
}
