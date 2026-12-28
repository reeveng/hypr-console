//! The first Segment, walked one level-1 element at a time.
//!
//! The walk reads Info, Tracks, the SeekHead, Cues, Chapters, Tags and
//! Attachments where they stand, and scans every Cluster's block headers into
//! the tracks' sample tables -- or, without an index asked for, stops at the
//! first Cluster. The SeekHead is followed twice besides: at the first Cluster,
//! for the Info and Tracks a cluster's blocks need, and after the walk, for
//! whatever a muxer put behind the clusters. An element is read once however
//! many routes reach it, by its position.
//!
//! A metadata element is read whole and handed to `meta`, unless it is larger
//! than `MAX_META`, which is a damaged size rather than a real one and is
//! skipped with a warning. Attachments are the exception: they are listed,
//! and their payload is located rather than read.

#[cfg(not(any(feature = "std", test)))]
use alloc::vec::Vec;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;

use alloc::collections::BTreeSet;

use console_core_byte_sources::ByteSource;
use console_core_extensible_binary_meta_language::{Size, string, uint};
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::fitted;

use crate::clusters::{add_blocks, numbers, scan_cluster};
use crate::demux::{MkvFile, OpenOptions};
use crate::ebml::{CrcMatch, verify_crc};
use crate::error::{Error, Warning};
use crate::identifiers::*;
use crate::meta::{
  Attachment, parse_chapters, parse_cues, parse_info, parse_seekhead, parse_tags, parse_tracks,
};
use crate::states::ElementBounds;
use crate::window::{Header, Span, Window};

const MAX_META: u64 = 256 << 20;

const SMALL_CHILD: u64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
  Headers,
  Everything,
  Late,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follow {
  Read,
  Skip,
}

impl From<bool> for Follow {
  fn from(read: bool) -> Self {
    match read {
      true => Self::Read,
      false => Self::Skip,
    }
  }
}

enum Checksum {
  Verify,
  Skip,
}

impl From<bool> for Checksum {
  fn from(verify: bool) -> Self {
    match verify {
      true => Self::Verify,
      false => Self::Skip,
    }
  }
}

impl Pass {
  fn follows(self, id: u32) -> Result<Follow, Never> {
    Ok(match (self, id) {
      (Pass::Headers, INFO | TRACKS)
      | (Pass::Everything, INFO | TRACKS | CUES | CHAPTERS | TAGS | ATTACHMENTS | SEEK_HEAD)
      | (Pass::Late, CUES | CHAPTERS | TAGS | ATTACHMENTS) => Follow::Read,
      (Pass::Headers | Pass::Everything | Pass::Late, _) => Follow::Skip,
    })
  }
}

pub(crate) struct Walking<'w, 'a, S: ByteSource + ?Sized> {
  pub(crate) window: &'w mut Window<'a, S>,
  pub(crate) file: &'w mut MkvFile,
  pub(crate) options: &'w OpenOptions,
  pub(crate) parsed: BTreeSet<u64>,
  pub(crate) at: u64,
}

fn check_crc(file: &mut MkvFile, at: u64, data: &[u8]) -> Result<(), Never> {
  let Ok(verified) = verify_crc(data);

  match verified {
    Some(verdict) => {
      file.crc_checked = file.crc_checked.within_limits_add(1);

      match verdict {
        CrcMatch::Matches => {}
        CrcMatch::Mismatch => {
          file.crc_errors.push(at);
          file.warnings.push(Warning::CrcMismatch { at });
        }
      }
    }
    None => {}
  }

  Ok(())
}

fn read_level1(file: &mut MkvFile, id: u32, data: &[u8]) -> Result<(), Never> {
  match id {
    SEEK_HEAD => {
      let Ok(entries) = parse_seekhead(data);

      file.seek_head.extend(entries);
    }
    INFO => {
      let Ok(info) = parse_info(data);

      file.info = info;
    }
    TRACKS => match file.tracks.len() {
      0 => {
        let Ok(tracks) = parse_tracks(data, file.info.timestamp_scale);

        file.tracks = tracks;
      }
      1.. => {}
    },
    CUES => {
      let Ok(()) = parse_cues(data, &mut file.cues);
    }
    CHAPTERS => {
      let Ok(()) = parse_chapters(data, &mut file.chapters);
    }
    TAGS => {
      let Ok(()) = parse_tags(data, &mut file.tags);
    }
    _ => {}
  }

  Ok(())
}

fn read_attached<S: ByteSource + ?Sized>(
  window: &mut Window<'_, S>,
  child: Header,
  mut attachment: Attachment,
  limit: u64,
) -> Result<Attachment, Error> {
  let Ok(body) = child.body(limit);
  let size = body.end.within_limits_subtract(body.start);

  match (child.id, size <= SMALL_CHILD) {
    (FILE_DATA, _) => {
      attachment.data_offset = body.start;
      attachment.data_size = size;
    }
    (_, false) => {}
    (_, true) => {
      let value = window.peek(body)?;
      let Ok(()) = read_string(child, &mut attachment, value);
    }
  }

  Ok(attachment)
}

fn read_string(child: Header, attachment: &mut Attachment, value: &[u8]) -> Result<(), Never> {
  let Ok(said) = string(value);
  let Ok(number) = uint(value);

  match child.id {
    FILE_NAME => attachment.name = said,
    FILE_MEDIA_TYPE => attachment.media_type = said,
    FILE_DESCRIPTION => attachment.description = Some(said),
    FILE_UID => attachment.uid = number,
    _ => {}
  }

  Ok(())
}

impl<'w, 'a, S: ByteSource + ?Sized> Walking<'w, 'a, S> {
  pub(crate) fn step(self) -> Result<Step<Self, Self>, Error> {
    let segment_end = self.file.segment_end;

    match ::core::cmp::PartialOrd::partial_cmp(&(self.at), &(segment_end)) {
      Some(::core::cmp::Ordering::Less) => {}
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {
        return Ok(Step::Halt(self));
      }
    }

    let found = self.window.header(Span {
      start: self.at,
      end: segment_end,
    })?;
    let header = match found {
      Some(header) => header,
      None => return self.past_damage(),
    };

    self.step_with_header(segment_end, header)
  }

  fn step_with_header(
    mut self,
    segment_end: u64,
    header: Header,
  ) -> Result<Step<Self, Self>, Error> {
    match header.id {
      CLUSTER => self.cluster(&header),
      SEEK_HEAD | INFO | TRACKS | CUES | CHAPTERS | TAGS | ATTACHMENTS => {
        let end = self.level1(&header, segment_end)?;

        self.at = end;

        Ok(Step::Again(self))
      }
      EBML | SEGMENT => Ok(Step::Halt(self)),
      _ => self.unlisted(&header),
    }
  }

  fn past_damage(mut self) -> Result<Step<Self, Self>, Error> {
    let from = self.at;
    let found = self.window.resync(Span {
      start: from.within_limits_add(1),
      end: self.file.segment_end,
    })?;

    Ok(match found {
      Some(to) => {
        self.file.warnings.push(Warning::Resynced { from, to });
        self.at = to;

        Step::Again(self)
      }
      None => Step::Halt(self),
    })
  }

  fn cluster(mut self, header: &Header) -> Result<Step<Self, Self>, Error> {
    let segment_end = self.file.segment_end;

    let follow_headers = self
      .file
      .first_cluster
      .map_or(Follow::Read, |_| Follow::Skip);

    match follow_headers {
      Follow::Skip => {}
      Follow::Read => {
        self.file.first_cluster = Some(header.at);
        self.follow_seek_head(Pass::Headers)?;

        match Follow::from(self.options.index) {
          Follow::Read => {}
          Follow::Skip => return Ok(Step::Halt(self)),
        }
      }
    }

    self.cluster_with_segment_end(header, segment_end)
  }

  fn cluster_with_segment_end(
    mut self,
    header: &Header,
    segment_end: u64,
  ) -> Result<Step<Self, Self>, Error> {
    let Ok(numbers) = numbers(&self.file.tracks);
    let (info, blocks) = scan_cluster(
      self.window,
      header,
      segment_end,
      &numbers,
      &mut self.file.warnings,
    )?;
    let Ok(data_start) = header.data_start();

    match (Checksum::from(self.options.verify_crc), header.size) {
      (Checksum::Verify, Size::Known(_)) => {
        let data = self.window.read_vec(Span {
          start: data_start,
          end: info.end,
        })?;
        let Ok(()) = check_crc(self.file, header.at, &data);
      }
      (Checksum::Verify, Size::Unknown) | (Checksum::Skip, _) => {}
    }

    let Ok(cluster) = fitted::<_, u32>(self.file.clusters.len());
    let Ok(()) = add_blocks(self.file, cluster, &blocks);

    self.file.clusters.push(info);
    self.at = info.end.max(data_start);

    Ok(Step::Again(self))
  }

  fn unlisted(mut self, header: &Header) -> Result<Step<Self, Self>, Error> {
    let segment_end = self.file.segment_end;
    let Ok(body) = header.body(segment_end);
    let Ok(bounds) = header.overruns(segment_end);

    match (header.size, bounds, header.id) {
      (Size::Unknown, _, _) => {
        let end = self.window.unknown_end(body)?;

        self.at = end;

        Ok(Step::Again(self))
      }
      (Size::Known(_), ElementBounds::Within, _)
      | (Size::Known(_), ElementBounds::Overrun, VOID) => {
        self.at = body.end;

        Ok(Step::Again(self))
      }
      (Size::Known(_), ElementBounds::Overrun, _) => {
        let found = self.window.resync(Span {
          start: header.at.within_limits_add(1),
          end: segment_end,
        })?;

        self.unlisted_for_overrun(header, found)
      }
    }
  }

  fn unlisted_for_overrun(
    mut self,
    header: &Header,
    found: Option<u64>,
  ) -> Result<Step<Self, Self>, Error> {
    Ok(match found {
      Some(to) => {
        self.file.warnings.push(Warning::OversizedElement {
          id: header.id,
          at: header.at,
          to,
        });
        self.at = to;

        Step::Again(self)
      }
      None => Step::Halt(self),
    })
  }

  pub(crate) fn follow_seek_head(&mut self, pass: Pass) -> Result<(), Error> {
    let segment_end = self.file.segment_end;
    let entries = self.file.seek_head.clone();

    for entry in entries {
      let Ok(followed) = pass.follows(entry.id);
      let at = match (
        followed,
        self.file.segment_data_start.checked_add(entry.position),
      ) {
        (Follow::Read, Some(at)) => at,
        (Follow::Read, None) | (Follow::Skip, _) => continue,
      };

      let follow = match Follow::from(!self.parsed.contains(&at)) {
        Follow::Read => Follow::from(at < segment_end),
        Follow::Skip => Follow::Skip,
      };

      match follow {
        Follow::Skip => continue,
        Follow::Read => {}
      }

      let found = self.window.header(Span {
        start: at,
        end: segment_end,
      })?;

      match found.reject(|header| header.id != entry.id) {
        Some(header) => {
          let _read_to = self.level1(&header, segment_end)?;
        }
        None => self
          .file
          .warnings
          .push(Warning::MissedSeek { id: entry.id, at }),
      }
    }

    Ok(())
  }

  fn level1(&mut self, header: &Header, limit: u64) -> Result<u64, Error> {
    let (start, end) = self.level1_data_start(header, limit)?;
    let Ok(bounds) = header.overruns(limit);

    let Ok(()) = self.level1_bounds(header, bounds);

    match Follow::from(self.parsed.insert(header.at)) {
      Follow::Read => {}
      Follow::Skip => return Ok(end),
    }

    let size = end.within_limits_subtract(start);

    match (header.id, size > MAX_META) {
      (ATTACHMENTS, _) => self.attachments(Span { start, end })?,
      (_, true) => self.file.warnings.push(Warning::TooLarge {
        id: header.id,
        at: header.at,
        size,
      }),
      (_, false) => {
        let data = self.window.read_vec(Span { start, end })?;

        let Ok(()) = self.level1_verify_crc(header, &data);

        let Ok(()) = read_level1(self.file, header.id, &data);
      }
    }

    Ok(end)
  }

  fn level1_data_start(&mut self, header: &Header, limit: u64) -> Result<(u64, u64), Error> {
    let Ok(start) = header.data_start();
    let end = match header.size {
      Size::Unknown => self.window.unknown_end(Span { start, end: limit })?,
      Size::Known(_) => {
        let Ok(end) = header.end(limit);

        end
      }
    };
    Ok((start, end))
  }

  fn level1_bounds(&mut self, header: &Header, bounds: ElementBounds) -> Result<(), Never> {
    match bounds {
      ElementBounds::Overrun => self.file.warnings.push(Warning::TruncatedElement {
        id: header.id,
        at: header.at,
      }),
      ElementBounds::Within => {}
    }

    Ok(())
  }

  fn level1_verify_crc(&mut self, header: &Header, data: &[u8]) -> Result<(), Never> {
    match Checksum::from(self.options.verify_crc) {
      Checksum::Verify => {
        let Ok(()) = check_crc(self.file, header.at, data);
      }
      Checksum::Skip => {}
    }

    Ok(())
  }

  fn attachments(&mut self, span: Span) -> Result<(), Error> {
    let found = self.window.siblings(
      span,
      Vec::new(),
      |window, header, mut found: Vec<Attachment>| {
        match header.id {
          ATTACHED_FILE => {
            let Ok(body) = header.body(span.end);
            let attachment =
              window.siblings(body, Attachment::default(), |window_2, child, held| {
                read_attached(window_2, child, held, body.end)
              })?;

            found.push(attachment);
          }
          _ => {}
        }

        Ok(found)
      },
    )?;

    self.file.attachments.extend(found);

    Ok(())
  }
}
