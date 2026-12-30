pub mod controls;
pub mod observation;
pub mod viewer_input;

#[doc = "The guest advances this control-page word when covering a private seat."]
pub const VIEWER_SEAT_EPOCH: u64 = 32;

use console_core_effect::channel_schema::{Choices, Variant};
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_time::Duration;

use super::{Delivery, Grant, Subscription};
use console_core_effect::portable::{Effect, ScopeError, using};

pub trait Session {
  type Checkpoint;
  type Error;

  fn lock(&mut self) -> Result<(), Self::Error>;

  fn checkpoint(&mut self, state: &Self::Checkpoint) -> Result<(), Self::Error>;

  fn restore(&mut self) -> Result<Option<Self::Checkpoint>, Self::Error>;

  fn log_out(&mut self) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to lock the session"]
pub fn lock<P: Session>() -> impl Effect<(), P::Error, P> {
  P::lock
}

#[must_use = "run the effect to persist the session"]
pub fn checkpoint<P: Session>(state: &P::Checkpoint) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.checkpoint(state)
}

#[must_use = "run the effect to read the last checkpoint"]
pub fn restore<P: Session>() -> impl Effect<Option<P::Checkpoint>, P::Error, P> {
  P::restore
}

#[must_use = "run the effect to end the session"]
pub fn log_out<P: Session>() -> impl Effect<(), P::Error, P> {
  P::log_out
}

pub trait Power {
  type Reading;
  type Policy;
  type Error;

  fn power(&mut self) -> Result<Self::Reading, Self::Error>;

  fn apply_policy(&mut self, policy: Self::Policy) -> Result<Self::Reading, Self::Error>;

  fn suspend(&mut self) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to observe power"]
pub fn power<P: Power>() -> impl Effect<P::Reading, P::Error, P> {
  P::power
}

#[must_use = "run the effect to change the power policy"]
pub fn apply_policy<P: Power>(policy: P::Policy) -> impl Effect<P::Reading, P::Error, P> {
  move |provider: &mut P| provider.apply_policy(policy)
}

#[must_use = "run the effect to suspend"]
pub fn suspend<P: Power>() -> impl Effect<(), P::Error, P> {
  P::suspend
}

#[doc = "Time between a key or tap and the first frame requested by the"]
#[doc = "ConsoleOS VM viewer. USB events are delivered immediately."]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewerDelay {
  #[default]
  Immediate,
  Four,
  Eight,
  Twelve,
  Sixteen,
}

impl ViewerDelay {
  pub const FILE: &str = "consoleos-input-delay-ms";
  pub const OPTIONS: [Self; 5] = [
    Self::Immediate,
    Self::Four,
    Self::Eight,
    Self::Twelve,
    Self::Sixteen,
  ];

  const SETTINGS: Choices<Self> = Choices(&[
    Variant {
      encoded: "0",
      value: Self::Immediate,
    },
    Variant {
      encoded: "4",
      value: Self::Four,
    },
    Variant {
      encoded: "8",
      value: Self::Eight,
    },
    Variant {
      encoded: "12",
      value: Self::Twelve,
    },
    Variant {
      encoded: "16",
      value: Self::Sixteen,
    },
  ]);

  pub fn from_setting(text: &str) -> Result<Self, Never> {
    Ok(match Self::SETTINGS.decode_trimmed(text) {
      Ok(option) => option,
      Err(_unknown) => Self::Immediate,
    })
  }

  pub fn milliseconds(self) -> Result<u64, Never> {
    Ok(match self {
      Self::Immediate => 0,
      Self::Four => 4,
      Self::Eight => 8,
      Self::Twelve => 12,
      Self::Sixteen => 16,
    })
  }
}

pub trait Input {
  type Source;
  type Event;
  type Error;

  fn capture_input(&mut self, source: Self::Source) -> Result<Subscription, Self::Error>;

  fn next_input(
    &mut self,
    subscription: Subscription,
  ) -> Result<Delivery<Self::Event>, Self::Error>;

  fn release_input(&mut self, subscription: Subscription) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to capture input"]
pub fn capture_input<P: Input>(source: P::Source) -> impl Effect<Subscription, P::Error, P> {
  move |provider: &mut P| provider.capture_input(source)
}

#[doc = "Run the body on the open handle and release it on success or failure."]
#[must_use]
pub fn with_input<P: Input, Value, BodyError, Work>(
  source: P::Source,
  body: impl FnOnce(Subscription) -> Work,
) -> impl Effect<Value, ScopeError<P::Error, BodyError>, P>
where
  Work: Effect<Value, BodyError, P>,
{
  using(capture_input(source), body, release_input)
}

#[must_use = "run the effect to receive input"]
pub fn next_input<P: Input>(
  subscription: Subscription,
) -> impl Effect<Delivery<P::Event>, P::Error, P> {
  move |provider: &mut P| provider.next_input(subscription)
}

#[must_use = "run the effect to release input"]
pub fn release_input<P: Input>(subscription: Subscription) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.release_input(subscription)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presentation {
  Presented,
  Discarded,
}

#[doc = "Drawing operations use upright pixel coordinates. The provider owns"]
#[doc = "rotation, clipping, channel order and the message area below the page."]
#[doc = "Colours are 0x00RRGGBB. A letter uses an eight by eight mask with"]
#[doc = "square dots of the given pixel size. A discarded reservation leaves"]
#[doc = "text mode available to the caller."]
pub trait DrawingSurface {
  fn picture_size(&self) -> Result<Size<u64>, Never>;

  fn magnification(&self) -> Result<u64, Never>;

  fn messages_below(
    &mut self,
    origin: Point<u64>,
    background: u32,
  ) -> Result<Presentation, Never>;

  fn graphics(&self) -> Result<Presentation, Never>;

  fn rectangle(&mut self, origin: Point<u64>, size: Size<u64>, colour: u32) -> Result<(), Never>;

  fn letter(
    &mut self,
    origin: Point<u64>,
    character: char,
    scale: u64,
    colour: u32,
  ) -> Result<(), Never>;
}

pub trait DisplayPresentation {
  type Output;
  type Frame;
  type Error;

  fn present(
    &mut self,
    output: Self::Output,
    frame: Self::Frame,
  ) -> Result<Presentation, Self::Error>;
}

pub trait ScreenCapture {
  type Output;
  type Frame;
  type Error;

  fn capture_screen(
    &mut self,
    grant: Grant,
    output: Self::Output,
  ) -> Result<Self::Frame, Self::Error>;
}

#[must_use = "run the effect to present the frame"]
pub fn present<P: DisplayPresentation>(
  output: P::Output,
  frame: P::Frame,
) -> impl Effect<Presentation, P::Error, P> {
  move |provider: &mut P| provider.present(output, frame)
}

#[must_use = "run the effect to capture the output"]
pub fn capture_screen<P: ScreenCapture>(
  grant: Grant,
  output: P::Output,
) -> impl Effect<P::Frame, P::Error, P> {
  move |provider: &mut P| provider.capture_screen(grant, output)
}

pub trait Compositor {
  type Surface;
  type Layout;
  type Error;

  fn focus(&mut self, surface: Self::Surface) -> Result<Self::Surface, Self::Error>;

  fn arrange(&mut self, layout: Self::Layout) -> Result<Self::Layout, Self::Error>;
}

#[must_use = "run the effect to request focus"]
pub fn focus<P: Compositor>(surface: P::Surface) -> impl Effect<P::Surface, P::Error, P> {
  move |provider: &mut P| provider.focus(surface)
}

#[must_use = "run the effect to apply the layout"]
pub fn arrange<P: Compositor>(layout: P::Layout) -> impl Effect<P::Layout, P::Error, P> {
  move |provider: &mut P| provider.arrange(layout)
}

pub trait Panels {
  type Panel;
  type View;
  type Error;

  fn show(&mut self, view: Self::View) -> Result<Self::Panel, Self::Error>;

  fn update(&mut self, panel: Self::Panel, view: Self::View) -> Result<(), Self::Error>;

  fn dismiss(&mut self, panel: Self::Panel) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to show the panel"]
pub fn show<P: Panels>(view: P::View) -> impl Effect<P::Panel, P::Error, P> {
  move |provider: &mut P| provider.show(view)
}

#[must_use = "run the effect to change the panel"]
pub fn update<P: Panels>(panel: P::Panel, view: P::View) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.update(panel, view)
}

#[must_use = "run the effect to dismiss the panel"]
pub fn dismiss<P: Panels>(panel: P::Panel) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.dismiss(panel)
}

pub trait Clipboard {
  type Offer;
  type Format;
  type Contents;
  type Error;

  fn offer(&mut self, contents: Self::Contents) -> Result<Self::Offer, Self::Error>;

  fn paste(
    &mut self,
    offer: Self::Offer,
    format: Self::Format,
  ) -> Result<Self::Contents, Self::Error>;

  fn withdraw(&mut self, offer: Self::Offer) -> Result<(), Self::Error>;
}

#[must_use = "run the effect to offer clipboard contents"]
pub fn offer<P: Clipboard>(contents: P::Contents) -> impl Effect<P::Offer, P::Error, P> {
  move |provider: &mut P| provider.offer(contents)
}

#[must_use = "run the effect to request the selected format"]
pub fn paste<P: Clipboard>(
  offer: P::Offer,
  format: P::Format,
) -> impl Effect<P::Contents, P::Error, P> {
  move |provider: &mut P| provider.paste(offer, format)
}

#[must_use = "run the effect to withdraw the clipboard offer"]
pub fn withdraw<P: Clipboard>(offer: P::Offer) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.withdraw(offer)
}

pub trait AudioPlayback {
  type Route;
  type Samples;
  type Error;

  fn play(&mut self, route: Self::Route, samples: Self::Samples) -> Result<(), Self::Error>;

  fn drain(&mut self, route: Self::Route) -> Result<(), Self::Error>;

  fn discard(&mut self, route: Self::Route) -> Result<(), Self::Error>;
}

pub trait AudioCapture {
  type Route;
  type Samples;
  type Error;

  fn record(&mut self, grant: Grant, route: Self::Route) -> Result<Self::Samples, Self::Error>;
}

#[must_use = "run the effect to play the samples"]
pub fn play<P: AudioPlayback>(
  route: P::Route,
  samples: P::Samples,
) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.play(route, samples)
}

#[must_use = "run the effect to record samples"]
pub fn record<P: AudioCapture>(
  grant: Grant,
  route: P::Route,
) -> impl Effect<P::Samples, P::Error, P> {
  move |provider: &mut P| provider.record(grant, route)
}

#[must_use = "run the effect to drain queued samples"]
pub fn drain<P: AudioPlayback>(route: P::Route) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.drain(route)
}

#[must_use = "run the effect to discard queued samples"]
pub fn discard<P: AudioPlayback>(route: P::Route) -> impl Effect<(), P::Error, P> {
  move |provider: &mut P| provider.discard(route)
}

pub trait MediaPlayer {
  type Item;
  type Playback;
  type Error;

  fn select(&mut self, item: Self::Item) -> Result<Self::Playback, Self::Error>;

  fn pause(&mut self) -> Result<Self::Playback, Self::Error>;

  fn resume(&mut self) -> Result<Self::Playback, Self::Error>;

  fn seek(&mut self, position: Duration) -> Result<Self::Playback, Self::Error>;
}

#[must_use = "run the effect to select the item"]
pub fn select<P: MediaPlayer>(item: P::Item) -> impl Effect<P::Playback, P::Error, P> {
  move |provider: &mut P| provider.select(item)
}

#[must_use = "run the effect to pause playback"]
pub fn pause<P: MediaPlayer>() -> impl Effect<P::Playback, P::Error, P> {
  P::pause
}

#[must_use = "run the effect to resume playback"]
pub fn resume<P: MediaPlayer>() -> impl Effect<P::Playback, P::Error, P> {
  P::resume
}

#[must_use = "run the effect to seek to the requested position"]
pub fn seek<P: MediaPlayer>(position: Duration) -> impl Effect<P::Playback, P::Error, P> {
  move |provider: &mut P| provider.seek(position)
}
