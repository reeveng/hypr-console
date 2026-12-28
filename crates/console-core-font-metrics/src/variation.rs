//! Axes of variation in a variable font.

use alloc::vec;
use console_core_font_reading::{
  FontRef, TableProvider,
  tables::avar::Avar,
  tables::fvar::{self, Fvar},
  types::{Fixed, Tag},
};
use console_core_iteration::reject::*;

use crate::{
  instance::{Location, NormalizedCoord},
  setting::VariationSetting,
  string::NameId,
};

fn axis_record(
  axes: &AxisCollection<'_>,
  index: u64,
) -> core::result::Result<Option<fvar::VariationAxisRecord>, console_core_never::Never> {
  let checked_value = match axes.fvar.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  axis_record_in(checked_value, index)
}

fn axis_record_in(
  fvar: &Fvar<'_>,
  index: u64,
) -> core::result::Result<Option<fvar::VariationAxisRecord>, console_core_never::Never> {
  let axes = match fvar.axes() {
    Ok(value) => Some(value),
    Err(_invalid_axes) => None,
  };
  let axes_2 = match axes {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  Ok(::core::option::Option::<&_>::copied(axes_2.get({
    let Ok(position) = console_core_number_conversion::index(index);
    position
  })))
}

fn instance_record<'a>(
  instances: &NamedInstanceCollection<'a>,
  index: u64,
) -> core::result::Result<Option<fvar::InstanceRecord<'a>>, console_core_never::Never> {
  let fvar = match instances.axes.fvar.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };

  instance_record_in(fvar, index)
}

fn instance_record_in<'a>(
  fvar: &Fvar<'a>,
  index: u64,
) -> core::result::Result<Option<fvar::InstanceRecord<'a>>, console_core_never::Never> {
  let instances = match fvar.instances() {
    Ok(value) => Some(value),
    Err(_invalid_instances) => None,
  };
  let instances_2 = match instances {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let record = instances_2.get(index);

  instance_at(record)
}

fn instance_at<'a>(
  record: Result<fvar::InstanceRecord<'a>, console_core_font_reading::ReadError>,
) -> core::result::Result<Option<fvar::InstanceRecord<'a>>, console_core_never::Never> {
  Ok(match record {
    ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_),
    ::core::result::Result::Err(_unreadable_font_data) => ::core::option::Option::None,
  })
}

#[doc = " Axis of variation in a variable font."]
#[doc = ""]
#[doc = " In variable fonts, an axis usually refers to a single aspect of a"]
#[doc = " typeface's design that can be altered by the user."]
#[doc = ""]
#[doc = " See <https://fonts.google.com/knowledge/glossary/axis_in_variable_fonts>"]
#[derive(Clone)]
pub struct Axis {
  index: u64,
  record: fvar::VariationAxisRecord,
}

impl Axis {
  #[doc = " Returns the tag that identifies the axis."]
  #[must_use]
  pub fn tag(&self) -> core::result::Result<Tag, console_core_never::Never> {
    let Ok(axis_tag) = self.record.axis_tag();

    Ok(axis_tag)
  }

  #[doc = " Returns the index of the axis in its owning collection."]
  #[must_use]
  pub fn index(
    &self,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    console_core_never::Never,
  > {
    let Ok(index) = console_core_number_conversion::index(self.index);

    Ok(index)
  }

  #[doc = " Returns the localized string identifier for the name of the axis."]
  #[must_use]
  pub fn name_id(&self) -> core::result::Result<NameId, console_core_never::Never> {
    let Ok(axis_name_id) = self.record.axis_name_id();

    Ok(axis_name_id)
  }

  #[doc = " Returns true if the axis should be hidden in user interfaces."]
  #[must_use]
  pub fn is_hidden(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Visibility, console_core_never::Never> {
    const AXIS_HIDDEN_FLAG: u16 = 0x1;
    let Ok(flags) = self.record.flags();

    Ok(crate::explicit_answers::Visibility::from(
      flags & AXIS_HIDDEN_FLAG != 0,
    ))
  }

  #[doc = " Returns the minimum value of the axis."]
  #[must_use]
  pub fn min_value(&self) -> core::result::Result<f32, console_core_never::Never> {
    let Ok(min_value) = self.record.min_value();
    min_value.to_f32()
  }

  #[doc = " Returns the default value of the axis."]
  #[must_use]
  pub fn default_value(&self) -> core::result::Result<f32, console_core_never::Never> {
    let Ok(default_value) = self.record.default_value();
    default_value.to_f32()
  }

  #[doc = " Returns the maximum value of the axis."]
  #[must_use]
  pub fn max_value(&self) -> core::result::Result<f32, console_core_never::Never> {
    let Ok(max_value) = self.record.max_value();
    max_value.to_f32()
  }

  #[doc = " Returns a normalized coordinate for the given user coordinate."]
  #[doc = ""]
  #[doc = " The value will be clamped to the range specified by the minimum"]
  #[doc = " and maximum values."]
  #[doc = ""]
  #[doc = " This does not apply any axis variation remapping."]
  #[must_use]
  #[cfg_attr(
    dylint_lib = "explicit067_no_unit_less_quantity",
    expect(
      explicit067_no_unit_less_quantity,
      reason = "The selected variation axis defines the numeric domain of this coordinate"
    )
  )]
  pub fn normalize(
    &self,
    coord: f32,
  ) -> core::result::Result<NormalizedCoord, console_core_never::Never> {
    let Ok(value) = self
      .record
      .normalize({
        let Ok(value) = Fixed::from_f64(f64::from(coord));
        value
      })
      .to_f2dot14();

    Ok(value)
  }
}

#[doc = " Collection of axes in a variable font."]
#[doc = ""]
#[doc = " Converts user ([fvar](https://learn.microsoft.com/en-us/typography/opentype/spec/fvar))"]
#[doc = " locations to normalized locations. See [`Self::location`]."]
#[doc = ""]
#[doc = " See the [`Axis`] type for more detail."]
#[derive(Clone)]
pub struct AxisCollection<'a> {
  fvar: Option<Fvar<'a>>,
  avar: Option<Avar<'a>>,
}

impl<'a> AxisCollection<'a> {
  #[doc = " Creates a new axis collection from the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, console_core_never::Never> {
    let fvar = match font.fvar() {
      Ok(value) => Some(value),
      Err(_missing_fvar_table) => None,
    };
    let avar = match font.avar() {
      Ok(value) => Some(value),
      Err(_missing_avar_table) => None,
    };

    Ok(Self { fvar, avar })
  }

  #[doc = " Returns the number of variation axes in the font."]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(
    &self,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    console_core_never::Never,
  > {
    Ok(
      match self.fvar.as_ref().map(|fvar| {
        let Ok(axis_count) = fvar.axis_count();
        let Ok(migrated_value) = console_core_number_conversion::index(axis_count);
        migrated_value
      }) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
      },
    )
  }

  #[doc = " Returns true if the collection is empty."]
  #[must_use]
  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    Ok(crate::explicit_answers::Emptiness::from(
      (match self.len() {
        Ok(position) => position,
      }) == 0,
    ))
  }

  #[doc = " Returns the axis at the given index."]
  #[must_use]
  pub fn get(
    &self,
    index: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> core::result::Result<Option<Axis>, console_core_never::Never> {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(index);
    let Ok(record) = axis_record(self, fixed_index);
    let record_2 = match record {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(Axis {
      index: fixed_index,
      record: record_2,
    }))
  }

  #[doc = " Returns the axis with the given tag."]
  #[doc = ""]
  #[doc = " # Examples"]
  #[doc = ""]
  #[doc = " ```rust"]
  #[doc = " # use console_core_font_metrics::prelude::*;"]
  #[doc = " # fn wrapper(font: &FontRef) {"]
  #[doc = " let Ok(opsz) = Tag::new(b\"opsz\");"]
  #[doc = " let Ok(axis) = font.axes().get_by_tag(opsz);"]
  #[doc = " assert_eq!(axis.map(|axis| axis.tag()), Some(Ok(opsz)));"]
  #[doc = " # }"]
  #[doc = " ```"]
  #[must_use]
  pub fn get_by_tag(
    &self,
    tag: Tag,
  ) -> core::result::Result<Option<Axis>, console_core_never::Never> {
    Ok(
      ({
        let Ok(explicit_value) = self.iter();
        explicit_value
      })
      .find(|axis| {
        ({
          let Ok(explicit_value) = axis.tag();
          explicit_value
        }) == tag
      }),
    )
  }

  #[doc = " Given an iterator of variation settings in user space, computes an"]
  #[doc = " ordered sequence of normalized coordinates."]
  #[doc = ""]
  #[doc = " * Setting selectors that don't match an axis are ignored."]
  #[doc = " * Setting values are clamped to the range of their associated axis"]
  #[doc = "   before normalization."]
  #[doc = " * If more than one setting for an axis is provided, the last one is"]
  #[doc = "   used."]
  #[doc = " * Omitted settings are set to 0.0, representing the default position"]
  #[doc = "   in variation space."]
  #[doc = ""]
  #[doc = " # Examples"]
  #[doc = ""]
  #[doc = " ```rust"]
  #[doc = " # use console_core_font_metrics::prelude::*;"]
  #[doc = " # fn wrapper(font: &FontRef) {"]
  #[doc = " let location = font.axes().location([(\"wght\", 250.0), (\"wdth\", 75.0)]);"]
  #[doc = " # }"]
  #[doc = " ```"]
  #[must_use]
  pub fn location<I>(
    &self,
    settings: I,
  ) -> core::result::Result<Location, console_core_never::Never>
  where
    I: IntoIterator,
    I::Item: Into<VariationSetting>,
  {
    let Ok(mut location) = Location::new(match self.len() {
      Ok(position) => position,
    });
    let Ok(()) = self.location_to_slice(settings, {
      let Ok(explicit_value) = location.coords_mut();
      explicit_value
    });

    Ok(location)
  }

  #[doc = " Given an iterator of variation settings in user space, computes an"]
  #[doc = " ordered sequence of normalized coordinates and stores them in the"]
  #[doc = " target slice."]
  #[doc = ""]
  #[doc = " * Setting selectors that don't match an axis are ignored."]
  #[doc = " * Setting values are clamped to the range of their associated axis"]
  #[doc = "   before normalization."]
  #[doc = " * If more than one setting for an axis is provided, the last one is"]
  #[doc = "   used."]
  #[doc = " * If no setting for an axis is provided, the associated coordinate is"]
  #[doc = "   set to the normalized value 0.0, representing the default position"]
  #[doc = "   in variation space."]
  #[doc = ""]
  #[doc = " # Examples"]
  #[doc = ""]
  #[doc = " ```rust"]
  #[doc = " # use console_core_font_metrics::prelude::*;"]
  #[doc = " # fn wrapper(font: &FontRef) {"]
  #[doc = " let axes = font.axes();"]
  #[doc = " let Ok(count) = axes.len();"]
  #[doc = " let mut location = vec![NormalizedCoord::default(); count];"]
  #[doc = " let Ok(()) = axes.location_to_slice([(\"wght\", 250.0), (\"wdth\", 75.0)], &mut location);"]
  #[doc = " # }"]
  #[doc = " ```"]
  pub fn location_to_slice<I>(
    &self,
    settings: I,
    location: &mut [NormalizedCoord],
  ) -> core::result::Result<(), console_core_never::Never>
  where
    I: IntoIterator,
    I::Item: Into<VariationSetting>,
  {
    match self.fvar.as_ref() {
      Some(fvar) => {
        fvar.user_to_normalized(
          self.avar.as_ref(),
          settings
            .into_iter()
            .map(
              <_ as ::core::convert::Into<crate::setting::Setting<::core::primitive::f32>>>::into,
            )
            .map(|setting| {
              (
                setting.selector,
                ({
                  let Ok(value) = Fixed::from_f64(f64::from(setting.value));
                  value
                }),
              )
            }),
          location,
        );
      }
      None => {
        location.fill(NormalizedCoord::default());
      }
    };

    Ok(())
  }

  #[doc = " Given an iterator of variation settings in user space, returns a"]
  #[doc = " new iterator yielding those settings that are valid for this axis"]
  #[doc = " collection."]
  #[doc = ""]
  #[doc = " * Setting selectors that don't match an axis are dropped."]
  #[doc = " * If more than one setting for an axis is provided, the last one is"]
  #[doc = "   retained."]
  #[doc = " * Setting values are clamped to the range of their associated axis."]
  #[doc = ""]
  #[doc = " # Examples"]
  #[doc = ""]
  #[doc = " ```rust"]
  #[doc = " # use console_core_font_metrics::prelude::*;"]
  #[doc = " # fn wrapper(font: &FontRef) {"]
  #[doc = " // Assuming a font contains a single \"wght\" (weight) axis with range"]
  #[doc = " // 100-900:"]
  #[doc = " let axes = font.axes();"]
  #[doc = " let Ok(settings) = axes"]
  #[doc = "     .resolve_settings([(\"wght\", 400.0), (\"opsz\", 100.0), (\"wght\", 1200.0)]);"]
  #[doc = " let resolved: Vec<_> = settings.collect();"]
  #[doc = " // The first \"wght\" and \"opsz\" settings are dropped and the final"]
  #[doc = " // \"wght\" axis is clamped to the maximum value of 900."]
  #[doc = " assert_eq!(&resolved, &[(\"wght\", 900.0).into()]);"]
  #[doc = " # }"]
  #[doc = " ```"]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn resolve_settings<I>(
    &self,
    settings: I,
  ) -> core::result::Result<
    impl Iterator<Item = VariationSetting> + Clone,
    console_core_never::Never,
  >
  where
    I: IntoIterator,
    I::Item: Into<VariationSetting>,
  {
    #[derive(Copy, Clone, Default)]
    #[cfg_attr(
      dylint_lib = "explicit067_no_unit_less_quantity",
      expect(
        explicit067_no_unit_less_quantity,
        reason = "Each tagged axis supplies its own numeric domain for the value and both clamp bounds"
      )
    )]
    struct Entry {
      tag: Tag,
      min: f32,
      max: f32,
      value: f32,
      present: bool,
    }

    let mut results = vec![
      Entry::default();
      match self.len() {
        Ok(position) => position,
      }
      .min(65_535)
    ];

    let Ok(axes) = self.iter();

    for (axis, result) in axes.zip(&mut results) {
      let Ok(tag) = axis.tag();
      let Ok(min) = axis.min_value();
      let Ok(max) = axis.max_value();
      let Ok(value) = axis.default_value();
      *result = Entry {
        tag,
        min,
        max,
        value,
        present: false,
      };
    }

    for setting in settings {
      let Ok(()) = apply_setting(&mut results, Into::<VariationSetting>::into(setting));
    }

    fn apply_setting(
      results: &mut [Entry],
      setting: crate::setting::Setting<f32>,
    ) -> core::result::Result<(), console_core_never::Never> {
      for entry in results {
        match console_core_computer_concepts::Equality::from(entry.tag == setting.selector) {
          console_core_computer_concepts::Equality::Equal => {
            entry.value = setting.value.max(entry.min).min(entry.max);
            entry.present = true;
          }
          console_core_computer_concepts::Equality::Unequal => {}
        }
      }

      Ok(())
    }

    Ok(
      results
        .into_iter()
        .reject(|entry| !entry.present)
        .map(|entry| {
          let Ok(explicit_value) = VariationSetting::new(entry.tag, entry.value);
          explicit_value
        }),
    )
  }

  #[doc = " Returns an iterator over the axes in the collection."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter(
    &self,
  ) -> core::result::Result<impl Iterator<Item = Axis> + 'a + Clone, console_core_never::Never>
  {
    let copy = self.clone();

    Ok(
      (0..(match self.len() {
        Ok(position) => position,
      }))
        .flat_map(move |i| {
          let Ok(explicit_value) = copy.get(i);
          explicit_value
        }),
    )
  }
}

#[doc = " Named instance of a variation."]
#[doc = ""]
#[doc = " A set of fixed axis positions selected by the type designer and assigned a"]
#[doc = " name."]
#[doc = ""]
#[doc = " See <https://fonts.google.com/knowledge/glossary/instance>"]
#[derive(Clone)]
pub struct NamedInstance<'a> {
  axes: AxisCollection<'a>,
  record: fvar::InstanceRecord<'a>,
}

impl<'a> NamedInstance<'a> {
  #[doc = " Returns the string identifier for the subfamily name of the instance."]
  #[must_use]
  pub fn subfamily_name_id(&self) -> core::result::Result<NameId, console_core_never::Never> {
    Ok(self.record.subfamily_name_id)
  }

  #[doc = " Returns the string identifier for the PostScript name of the instance."]
  #[must_use]
  pub fn postscript_name_id(
    &self,
  ) -> core::result::Result<Option<NameId>, console_core_never::Never> {
    Ok(self.record.post_script_name_id)
  }

  #[doc = " Returns an iterator over the ordered sequence of user space coordinates"]
  #[doc = " that define the instance, one coordinate per axis."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn user_coords(
    &self,
  ) -> core::result::Result<impl Iterator<Item = f32> + 'a + Clone, console_core_never::Never> {
    Ok(self.record.coordinates.iter().map(|coord| {
      let Ok(coordinate) = coord.get();
      let Ok(value) = coordinate.to_f32();
      value
    }))
  }

  #[doc = " Computes a location in normalized variation space for this instance."]
  #[doc = ""]
  #[doc = " # Examples"]
  #[doc = ""]
  #[doc = " ```rust"]
  #[doc = " # use console_core_font_metrics::prelude::*;"]
  #[doc = " # fn wrapper(font: &FontRef) {"]
  #[doc = " let Ok(instance) = font.named_instances().get(0);"]
  #[doc = " let instance = match instance {"]
  #[doc = "     Some(instance) => instance,"]
  #[doc = "     None => return,"]
  #[doc = " };"]
  #[doc = " let Ok(location) = instance.location();"]
  #[doc = " # }"]
  #[doc = " ```"]
  #[must_use]
  pub fn location(&self) -> core::result::Result<Location, console_core_never::Never> {
    let Ok(mut location) = Location::new(match self.axes.len() {
      Ok(position) => position,
    });
    let Ok(()) = self.location_to_slice({
      let Ok(explicit_value) = location.coords_mut();
      explicit_value
    });

    Ok(location)
  }

  #[doc = " Computes a location in normalized variation space for this instance and"]
  #[doc = " stores the result in the given slice."]
  #[doc = ""]
  #[doc = " # Examples"]
  #[doc = ""]
  #[doc = " ```rust"]
  #[doc = " # use console_core_font_metrics::prelude::*;"]
  #[doc = " # fn wrapper(font: &FontRef) {"]
  #[doc = " let Ok(instance) = font.named_instances().get(0);"]
  #[doc = " let instance = match instance {"]
  #[doc = "     Some(instance) => instance,"]
  #[doc = "     None => return,"]
  #[doc = " };"]
  #[doc = " let Ok(coords) = instance.user_coords();"]
  #[doc = " let mut location = vec![NormalizedCoord::default(); coords.count()];"]
  #[doc = " let Ok(()) = instance.location_to_slice(&mut location);"]
  #[doc = " # }"]
  #[doc = " ```"]
  pub fn location_to_slice(
    &self,
    location: &mut [NormalizedCoord],
  ) -> core::result::Result<(), console_core_never::Never> {
    let settings = ({
      let Ok(explicit_value) = self.axes.iter();
      explicit_value
    })
    .map(|axis| {
      let Ok(explicit_value) = axis.tag();
      explicit_value
    })
    .zip({
      let Ok(explicit_value) = self.user_coords();
      explicit_value
    });
    let Ok(()) = self.axes.location_to_slice(settings, location);

    Ok(())
  }
}

#[doc = " Collection of named instances in a variable font."]
#[doc = ""]
#[doc = " See the [`NamedInstance`] type for more detail."]
#[derive(Clone)]
pub struct NamedInstanceCollection<'a> {
  axes: AxisCollection<'a>,
}

impl<'a> NamedInstanceCollection<'a> {
  #[doc = " Creates a new instance collection from the given font."]
  #[must_use]
  pub fn new(font: &FontRef<'a>) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      axes: ({
        let Ok(explicit_value) = AxisCollection::new(font);
        explicit_value
      }),
    })
  }

  #[doc = " Returns the number of instances in the collection."]
  #[must_use]
  #[expect(
    clippy::len_without_is_empty,
    reason = "is_empty returns the named Emptiness outcome"
  )]
  pub fn len(
    &self,
  ) -> core::result::Result<
    ::console_core_application_programming_interface_compatibility::NativeSize,
    console_core_never::Never,
  > {
    Ok(
      match self.axes.fvar.as_ref().map(|fvar| {
        let Ok(instance_count) = fvar.instance_count();
        let Ok(migrated_value) = console_core_number_conversion::index(instance_count);
        migrated_value
      }) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
      },
    )
  }

  #[doc = " Returns true if the collection is empty."]
  #[must_use]
  pub fn is_empty(
    &self,
  ) -> core::result::Result<crate::explicit_answers::Emptiness, console_core_never::Never> {
    Ok(crate::explicit_answers::Emptiness::from(
      (match self.len() {
        Ok(position) => position,
      }) == 0,
    ))
  }

  #[doc = " Returns the instance at the given index."]
  #[must_use]
  pub fn get(
    &self,
    index: ::console_core_application_programming_interface_compatibility::NativeSize,
  ) -> core::result::Result<Option<NamedInstance<'a>>, console_core_never::Never> {
    let Ok(position) = console_core_number_conversion::fixed_index(index);
    let Ok(record) = instance_record(self, position);
    let record_2 = match record {
      Some(explicit_value) => explicit_value,
      None => return Ok(None),
    };

    Ok(Some(NamedInstance {
      axes: self.axes.clone(),
      record: record_2,
    }))
  }

  #[doc = " Returns an iterator over the instances in the collection."]
  #[must_use = "iterators are lazy and must be consumed"]
  pub fn iter(
    &self,
  ) -> core::result::Result<
    impl Iterator<Item = NamedInstance<'a>> + 'a + Clone,
    console_core_never::Never,
  > {
    let copy = self.clone();

    Ok(
      (0..(match self.len() {
        Ok(position) => position,
      }))
        .flat_map(move |i| {
          let Ok(explicit_value) = copy.get(i);
          explicit_value
        }),
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::MetadataProvider;
  use console_core_font_fixtures::VAZIRMATN_VAR;
  use console_core_font_reading::FontRef;

  #[test]
  fn axis() -> ::core::result::Result<(), &'static str> {
    let font = FontRef::from_index(VAZIRMATN_VAR, 0)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let Ok(found) = font.axes().get(0);
    let axis = found.ok_or("missing weight axis")?;
    let Ok(position) = match axis.index() {
      Ok(raw) => console_core_number_conversion::fixed_index(raw),
    };
    let Ok(tag) = axis.tag();
    let Ok(weight) = Tag::new(b"wght");
    let Ok(minimum) = axis.min_value();
    let Ok(default) = axis.default_value();
    let Ok(maximum) = axis.max_value();
    let Ok(name_id) = axis.name_id();
    let Ok(expected_id) = NameId::new(257);

    assert_eq!(position, 0);
    assert_eq!(tag, weight);
    assert_eq!(minimum, 100.0);
    assert_eq!(default, 400.0);
    assert_eq!(maximum, 900.0);
    assert_eq!(name_id, expected_id);

    let Ok(localized) = font.localized_strings(name_id).english_or_first();
    let label = localized.ok_or("missing axis name")?;
    assert_eq!(label.to_string(), "Weight");
    Ok(())
  }

  #[test]
  fn named_instances() -> ::core::result::Result<(), &'static str> {
    let font = FontRef::from_index(VAZIRMATN_VAR, 0)
      .map_err(|_unreadable_fixture| "could not read glyph fixture")?;
    let named_instances = font.named_instances();

    for (index, id, label, coordinate) in [
      (0, 258, "Thin", -1.0),
      (3, 261, "Regular", 0.0),
      (6, 264, "Bold", 0.6776123),
    ] {
      let Ok(found) = named_instances.get(index);
      let instance = found.ok_or("missing weight instance")?;
      let Ok(name_id) = instance.subfamily_name_id();
      let Ok(expected_id) = NameId::new(id);
      assert_eq!(name_id, expected_id);

      let Ok(localized) = font.localized_strings(name_id).english_or_first();
      let name = localized.ok_or("missing subfamily name")?;
      assert_eq!(name.to_string(), label);

      let Ok(location) = instance.location();
      let Ok(coords) = location.coords();
      let Ok(expected) = NormalizedCoord::from_f32(coordinate);
      assert_eq!(coords, &[expected]);
    }

    Ok(())
  }

  #[test]
  fn location() -> ::core::result::Result<(), console_core_font_reading::ReadError> {
    let font = FontRef::from_index(VAZIRMATN_VAR, 0)?;
    let axes = font.axes();
    let Ok(weight) = Tag::new(b"wght");
    let Ok(found) = axes.get_by_tag(weight);
    let axis = found.ok_or(console_core_font_reading::ReadError::OutOfBounds)?;
    let Ok(default) = axis.default_value();
    let Ok(maximum) = axis.max_value();

    for (weight_value, normalized) in [
      (-1000.0, -1.0),
      (100.0, -1.0),
      (200.0, -0.5),
      (400.0, 0.0),
      (default + (maximum - default) * 0.8, 0.83875),
      (900.0, 1.0),
      (1251.5, 1.0),
    ] {
      let Ok(location) = axes.location([("wght", weight_value)]);
      let Ok(coords) = location.coords();
      let Ok(expected) = NormalizedCoord::from_f32(normalized);
      assert_eq!(coords, &[expected]);
    }

    Ok(())
  }

  #[test]
  fn resolves_axis_settings() -> ::core::result::Result<(), console_core_font_reading::ReadError>
  {
    let font = FontRef::from_index(VAZIRMATN_VAR, 0)?;

    let axes = {
      let value = font.axes();
      value
    };

    let drop_missing: Vec<_> = ({
      let Ok(explicit_value) = axes.resolve_settings(&[("slnt", 25.0), ("wdth", 50.0)]);
      explicit_value
    })
    .collect();
    assert_eq!(&drop_missing, &[]);

    let clamp: Vec<_> = ({
      let Ok(explicit_value) = axes.resolve_settings(&[("wght", 50.0)]);
      explicit_value
    })
    .collect();
    assert_eq!(
      &clamp,
      &[
        <crate::setting::Setting<::core::primitive::f32> as ::core::convert::From<(
          &::core::primitive::str,
          ::core::primitive::f32
        )>>::from(("wght", 100.0))
      ]
    );

    let drop_missing_and_clamp: Vec<_> = ({
      let Ok(explicit_value) = axes.resolve_settings(&[("slnt", 25.0), ("wght", 1000.0)]);
      explicit_value
    })
    .collect();
    assert_eq!(
      &drop_missing_and_clamp,
      &[
        <crate::setting::Setting<::core::primitive::f32> as ::core::convert::From<(
          &::core::primitive::str,
          ::core::primitive::f32
        )>>::from(("wght", 900.0))
      ]
    );

    let drop_duplicate_and_missing: Vec<_> = ({
      let Ok(explicit_value) =
        axes.resolve_settings(&[("wght", 400.0), ("opsz", 100.0), ("wght", 120.5)]);
      explicit_value
    })
    .collect();
    assert_eq!(
      &drop_duplicate_and_missing,
      &[
        <crate::setting::Setting<::core::primitive::f32> as ::core::convert::From<(
          &::core::primitive::str,
          ::core::primitive::f32
        )>>::from(("wght", 120.5))
      ]
    );
    ::core::result::Result::Ok(())
  }
}
