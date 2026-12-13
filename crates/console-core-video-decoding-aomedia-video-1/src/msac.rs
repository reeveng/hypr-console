//! Decode tile entropy using the decoder's shared input storage.

pub(crate) use console_core_aomedia_video_1_entropy_decoding::range::{
  CdfUpdates, EntropyBit, SubexpParameters, decode_bool, decode_bool_adapt, decode_bool_equi,
  decode_bools, decode_hi_tok, decode_subexp, decode_symbol_adapt4, decode_symbol_adapt8,
  decode_symbol_adapt16, decode_uniform,
};

pub(crate) type MsacContext = console_core_aomedia_video_1_entropy_decoding::range::RangeDecoder<
  crate::src::c_arc::CArc<[u8]>,
>;
