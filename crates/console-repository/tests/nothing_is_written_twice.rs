//! A function written again somewhere else in the tree, found before it lands.
//!
//! The crate rule says a literal spelled in two crates means one of them is
//! guessing, and the same is true of a function. `clock` was written three
//! times, once each in the music player, the media viewer and the downloads,
//! and the walk along `PATH` that asks whether a program is installed was
//! written four times and gave four answers to an unset `PATH`. None of them
//! looked wrong in the diff that brought it, because the first copy was never
//! in that diff.
//!
//! `cargo dylint` cannot ask this for the reason `the_families` gives: a lint
//! sees one crate. So every function in `crates/` is read here with `syn`, and
//! what it says is reduced to its shape -- a local name is any local name and a
//! string is any string, while a method, a path and a type keep their names,
//! because those are what the function does rather than what it calls things.
//! Two shapes that share most of their runs of tokens are one function in two
//! places, and the fault names both.
//! Candidate pairs must share a run in their prefixes, ordered from rarest to
//! most frequent. Each prefix leaves fewer runs than the match requires.
//!
//! What is not compared is what the rules dictate. A trait impl has the shape
//! its trait gave it, and a test is a question asked in the shape every test
//! asks one, so neither is read. A body too short to be worth calling is not
//! read either, because a line of it is cheaper to write than to import.
//!
//! `ALIKE` is the groups that are alike and stay apart, each with the reason.
//! `NOT_YET` is the groups that were already in the tree the day this was
//! written, which is the ratchet the lints use: a new copy is red at once, and
//! folding an old one is deleting its line. A group on either that no longer
//! matches is a line to delete, the way an edge in `the_families` is.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use syn::visit::Visit;

use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

const SHORTEST: u32 = 60;

const RUN: u32 = 6;

const MET: u32 = 8;

const ALIKE_NUMERATOR: u32 = 7;
const ALIKE_DENOMINATOR: u32 = 10;

const ALIKE: [(&[&str], &str); 174] = [
  (
    &[
      "crates/console-input-controller/tests/workspace/mod.rs::root",
      "crates/console-manifest-engine/tests/reading/mod.rs::root",
    ],
    "Each integration test resolves the checkout relative to its own compile-time package directory, including under nextest remapping.",
  ),
  (
    &[
      "crates/console-home-screen/src/bin/console-home.rs::worth_asking_after",
      "crates/console-input-controller/src/binds.rs::worth_asking_after",
      "crates/console-status-bar/src/watch.rs::surface_worth_asking_after",
      "crates/console-wallpaper/src/covered.rs::worth_waking_for",
    ],
    "each listener decides which compositor events matter to it, and naming every event with no wildcard is what makes a new one get considered by each",
  ),
  (
    &[
      "crates/console-panel-user-interface/src/surface.rs::looked_at",
      "crates/console-panel-user-interface/src/surface.rs::still_of",
    ],
    "two questions over Picture, whether it is a file on screen and whether it is a still, and the no-wildcard rule writes the variants out once per question",
  ),
  (
    &[
      "crates/console-program-contract/src/effect.rs::as_spawn",
      "crates/console-program-contract/src/effect.rs::as_file_write",
    ],
    "one accessor per variant of Effect, and the no-wildcard rule writes the other variants out in each",
  ),
  (
    &[
      "crates/console-bus/src/messages.rs::listed",
      "crates/console-bus/src/messages.rs::text",
      "crates/console-bus/src/messages.rs::truth",
    ],
    "each walks every variant of one value, and a walk over an enum with no wildcard arm is written out in full once per question asked of it",
  ),
  (
    &[
      "crates/console-test-stages/src/checking.rs::desktop",
      "crates/console-test-stages/src/checking.rs::here",
    ],
    "the stage's type decides which Body variant is asked for, and a function over two types is two functions",
  ),
  (
    &[
      "crates/console-core-color/src/palette.rs::out_of",
      "crates/console-status-bar/src/showing.rs::out_of",
    ],
    "each surface's Wearing names the colours it spends and no others, and the reading they share is find_color already",
  ),
  (
    &[
      "crates/console-core-webp-files/src/forward.rs::walsh_row",
      "crates/console-core-webp-files/src/inverse.rs::walsh_column",
    ],
    "the encoder's Walsh-Hadamard butterfly and the decoder's pair the four points differently and hand back their sums in a different order, as libwebp's two do; one written through the other is a permutation on each side of a call",
  ),
  (
    &[
      "crates/console-input-keymaps/src/xkb/kccgst/expr.rs::brace_list_of",
      "crates/console-input-keymaps/src/xkb/kccgst/expr.rs::bracket_list_of",
      "crates/console-input-keymaps/src/xkb/kccgst/expr.rs::call_of",
      "crates/console-input-keymaps/src/xkb/kccgst/expr.rs::key_name_of",
      "crates/console-input-keymaps/src/xkb/kccgst/expr.rs::path_of",
      "crates/console-input-keymaps/src/xkb/kccgst/expr.rs::string_of",
    ],
    "one accessor per variant of Expr, and the no-wildcard rule writes the other variants out in each",
  ),
  (
    &[
      "crates/console-input-keymaps/src/xkb/kccgst/parser.rs::parse_ident",
      "crates/console-input-keymaps/src/xkb/kccgst/parser.rs::parse_keyname",
      "crates/console-input-keymaps/src/xkb/kccgst/parser.rs::parse_string",
    ],
    "one per kind of token that carries a name, and the no-wildcard rule writes the other kinds out in each",
  ),
  (
    &[
      "crates/console-input-keymaps/src/xkb/kccgst/parser.rs::consume_token",
      "crates/console-input-keymaps/src/xkb/rmlvo/parser.rs::consume_token",
    ],
    "the keymap grammar and the rules grammar each have their own tokens and punctuation, and a step over two token types is two steps",
  ),
  (
    &[
      "crates/console-input-keymaps/src/xkb/kccgst/parser/error.rs::write_actual",
      "crates/console-input-keymaps/src/xkb/rmlvo/parser/error.rs::write_actual",
    ],
    "each names the tokens of its own grammar, and the rules grammar has group names where the keymap grammar has strings, key names and numbers",
  ),
  (
    &[
      "crates/console-input-keymaps/src/xkb/meaning/generated.rs::lowercase",
      "crates/console-input-keymaps/src/xkb/meaning/generated.rs::name",
    ],
    "generated from one list of words, the name each is written with and the lowercase it is matched by, and lowercasing the first at run time would hand back a String where a static was",
  ),
  (
    &[
      "crates/console-core-text-layout/src/buffer.rs::cursor_from_glyph_left",
      "crates/console-core-text-layout/src/buffer.rs::cursor_from_glyph_right",
    ],
    "the two edges of one glyph, each the other's mirror, and which byte and which affinity an edge takes turns on the run's direction",
  ),
  (
    &[
      "crates/console-core-text-layout/src/buffer.rs::draw",
      "crates/console-core-text-layout/src/buffer.rs::render",
    ],
    "draw hands each glyph to a callback through a renderer that holds the font system, which render takes beside its renderer, so one calling the other would lend the font system twice",
  ),
  (
    &[
      "crates/console-core-text-layout/src/font/fallback/mod.rs::common_fallback",
      "crates/console-core-text-layout/src/font/fallback/mod.rs::forbidden_fallback",
    ],
    "two lists cut out of one table by two ranges, and one function taking the range would hand every caller a range to get wrong",
  ),
  (
    &[
      "crates/console-core-video-decoding-advanced-video-coding/src/decoder.rs::flush",
      "crates/console-core-video-decoding-advanced-video-coding/src/decoder.rs::output_meta",
      "crates/console-core-video-decoding-advanced-video-coding/src/slicedec.rs::add_luma_block4",
      "crates/console-core-video-decoding-advanced-video-coding/src/slicedec.rs::add_luma_block8",
      "crates/console-core-video-decoding-aomedia-video-1/include/dav1d/picture.rs::narrow_guard",
      "crates/console-core-video-decoding-aomedia-video-1/include/dav1d/picture.rs::narrow_guard_mut",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::dct16_cols_avx512",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::dct32_cols_avx512",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::dct4_cols_avx512",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::dct8_cols_avx512",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::row_dct16_8bpc_block",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::row_dct32_8bpc_block",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::row_dct8_8bpc_block",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::inv_txfm_add_dct_dct_64x16_8bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::inv_txfm_add_dct_dct_64x32_8bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::simd_row_adst16_8bpc_8rows",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::simd_row_adst8_8bpc_8rows",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::simd_row_dct16_8bpc_8rows",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::simd_row_dct32_8bpc_8rows",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::simd_row_dct8_8bpc_8rows",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_16x32_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_16x8_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_32x16_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_32x8_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_64x16_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_64x32_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_8x4_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part09_identity_hybrid_16bpc.rs::inv_txfm_add_identity_identity_16x32_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part09_identity_hybrid_16bpc.rs::inv_txfm_add_identity_identity_16x8_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part09_identity_hybrid_16bpc.rs::inv_txfm_add_identity_identity_8x4_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/dav1d_api.rs::dav1d_data_props_unref",
      "crates/console-core-video-decoding-aomedia-video-1/src/dav1d_api.rs::dav1d_data_unref",
      "crates/console-core-video-decoding-aomedia-video-1/src/dav1d_api.rs::dav1d_get_decode_error_data_props",
      "crates/console-core-video-decoding-aomedia-video-1/src/dav1d_api.rs::dav1d_get_event_flags",
      "crates/console-core-video-decoding-aomedia-video-1/src/decode.rs::splat_intrabc_mv",
      "crates/console-core-video-decoding-aomedia-video-1/src/decode.rs::splat_intraref",
      "crates/console-core-video-decoding-aomedia-video-1/src/loopfilter.rs::iclip_diff",
      "crates/console-core-video-decoding-aomedia-video-1/src/owned_recon.rs::px",
      "crates/console-core-video-decoding-aomedia-video-1/src/owned_recon.rs::px_mut",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef.rs::cdef_filter_block_scalar_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef.rs::cdef_filter_block_scalar_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef.rs::padding_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef.rs::padding_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef_wasm.rs::cdef_filter_4x4_16bpc_wasm_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef_wasm.rs::cdef_filter_4x4_8bpc_wasm_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef_wasm.rs::cdef_filter_4x8_16bpc_wasm_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef_wasm.rs::cdef_filter_4x8_8bpc_wasm_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef_wasm.rs::cdef_filter_8x8_16bpc_wasm_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/cdef_wasm.rs::cdef_filter_8x8_8bpc_wasm_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::cfl_ac_420_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::cfl_ac_422_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::cfl_ac_444_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::cfl_pred_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::cfl_pred_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_128_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_128_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_128_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_128_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_left_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_left_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_left_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_left_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_top_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_top_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_top_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_dc_top_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_h_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_h_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_h_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_h_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_h_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_h_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_h_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_v_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_v_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_v_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_v_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_v_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_v_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_v_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_v_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::run_z1",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::run_z3",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_adst_adst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_adst_dct_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_adst_flipadst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_adst_identity_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_dct_adst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_dct_dct_32x32_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_dct_dct_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_dct_dct_8x8_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_dct_flipadst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_dct_identity_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_flipadst_adst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_flipadst_dct_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_flipadst_flipadst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_flipadst_identity_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_identity_adst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_identity_dct_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_identity_flipadst_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_identity_identity_4x4_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm.rs::inv_txfm_add_identity_identity_8x8_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::add_to_dst_8x16_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::dc_only_16x16_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::dc_only_16x16_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::inv_txfm_add_16x16_16bpc_neon",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::inv_txfm_add_16x16_8bpc_neon",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::scalar_dct4_1d",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::scalar_dct8_1d",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_32.rs::dc_only_32x32_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_32.rs::dc_only_32x32_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_32.rs::scalar_dct_dct_32x32_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::add_to_dst_8x8_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::dc_only_8x8_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::scalar_adst_adst_8x8",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::scalar_dct4_1d",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::scalar_dct8_1d",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::scalar_dct_dct_8x8",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::smull_smlal_q",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_8x8.rs::smull_smlsl_q",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_common.rs::transpose_4x4h",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_wht.rs::transpose_4x4h",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_parity.rs::run_cell",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_parity.rs::run_cell_16",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_parity.rs::sweep16",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_parity.rs::sweep_with",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::iclip_diff",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::loop_filter_4_8bpc_wd6_simd_v",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::loop_filter_4_8bpc_wd8_simd_v",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration.rs::wiener_filter7_8bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration.rs::wiener_filter7_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::boxsum_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::boxsum_8bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::avg_16bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::avg_16bpc_avx512_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::avg_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::avg_dispatch_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_16bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_8bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_dir_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_h_16bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_h_8bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_v_16bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::blend_v_8bpc_avx2_safe",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_bilin_16bpc_prep_direct_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_bilin_16bpc_prep_direct_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_bilin_16bpc_put_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_bilin_16bpc_put_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_bilin_8bpc_put_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_bilin_8bpc_put_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_filter_8tap_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_filter_8tap_16bpc_prep_direct_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::h_filter_bilin_8bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::mask_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::mask_dispatch_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::prep_8tap_16bpc_avx2_impl_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::prep_8tap_16bpc_avx512_impl_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_direct_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_direct_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_prep_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_prep_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_prep_direct_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_16bpc_prep_direct_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_8bpc_direct_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_8bpc_direct_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_bilin_8bpc_prep_direct_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_filter_8tap_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_filter_8tap_16bpc_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_filter_8tap_16bpc_prep_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::v_filter_8tap_16bpc_prep_avx512_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::w_avg_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_arm.rs::mc_put_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_arm.rs::v_filter_8tap_16bpc_neon",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_arm.rs::v_filter_8tap_16bpc_to_i16_neon",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_arm.rs::w_mask_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::avg_16bpc_wasm128",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::avg_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::avg_dispatch_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::mask_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::mask_dispatch_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::w_avg_16bpc_wasm128",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::w_avg_dispatch",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc_wasm.rs::w_avg_dispatch_inner",
      "crates/console-core-video-decoding-high-efficiency-video-coding/src/decoder.rs::flush",
      "crates/console-core-video-decoding-high-efficiency-video-coding/src/decoder.rs::output_meta",
    ],
    "AV1 codec kernels repeat the same shape per bit depth, instruction set, and transform size; each variant is a separate function and must stay apart.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/colr/closure.rs::v1_closure",
    ],
    "font table accessors are generated from one template, one function per table, each returning its own byte range or inner value.",
  ),
  (
    &[
      "crates/console-core-font-hinting/src/truetype/engine/data.rs::set_test_vectors",
      "crates/console-core-font-hinting/src/truetype/engine/graphics.rs::op_sfvfs",
      "crates/console-core-font-hinting/src/truetype/engine/graphics.rs::op_spvfs",
      "crates/console-core-font-hinting/src/truetype/engine/logical.rs::op_even",
      "crates/console-core-font-hinting/src/truetype/engine/logical.rs::op_odd",
      "crates/console-core-font-hinting/src/truetype/engine/outline.rs::set_test_vectors",
      "crates/console-core-font-hinting/src/truetype/projection.rs::dual_project",
      "crates/console-core-font-hinting/src/truetype/projection.rs::project",
      "crates/console-core-font-hinting/src/truetype/zone.rs::touch",
      "crates/console-core-font-hinting/src/truetype/zone.rs::untouch",
    ],
    "TrueType opcode handlers mirror each other across 16 and 8 bit paths and across conditional and unconditional forms.",
  ),
  (
    &[
      "crates/console-core-font-metrics/src/outline/metrics.rs::advance_width",
      "crates/console-core-font-metrics/src/outline/metrics.rs::lsb",
    ],
    "font metric accessors share a shape across CFF and TrueType sources and across advance and side-bearing.",
  ),
  (
    &[
      "crates/console-core-audio-decoding-interfaces/src/audio.rs::copy_interleaved_ref",
      "crates/console-core-audio-decoding-ogg-container/src/mappings/mod.rs::codec_params",
      "crates/console-core-audio-decoding-ogg-container/src/mappings/mod.rs::codec_params_mut",
      "crates/console-core-audio-decoding-uncompressed/tests/the_pcm.rs::shown_ref",
      "crates/console-core-audio-decoding-vorbis/src/reading.rs::span",
      "crates/console-core-audio-decoding-vorbis/src/reading.rs::span_mut",
      "crates/console-core-audio-decoding-vorbis/src/setup.rs::read_floors",
      "crates/console-core-audio-decoding-vorbis/src/setup.rs::read_residues",
      "crates/console-core-audio-decoding-wave-container/tests/the_aiffs.rs::chunk",
      "crates/console-core-audio-decoding-wave-container/tests/the_waves.rs::chunk",
      "crates/console-core-controls/src/picker.rs::lines",
      "crates/console-core-font-reading/src/font_data.rs::read_computed_array",
      "crates/console-core-font-reading/src/font_data.rs::read_with_args",
      "crates/console-core-font-reading/src/model/font/instance.rs::set_named_instance",
      "crates/console-core-font-reading/src/model/font/instance.rs::set_named_instance_with_overrides",
      "crates/console-core-font-reading/src/model/font/instance.rs::set_variations",
      "crates/console-core-font-reading/src/offset_array.rs::get",
      "crates/console-core-font-reading/src/ps/cff/font.rs::draw",
      "crates/console-core-font-reading/src/ps/cff/font.rs::subfont",
      "crates/console-core-font-reading/src/ps/cff/font.rs::subfont_hinted",
      "crates/console-core-font-reading/src/ps/cff/index.rs::get",
      "crates/console-core-font-reading/src/ps/cff/index.rs::size_in_bytes",
      "crates/console-core-font-reading/src/ps/type1.rs::draw",
      "crates/console-core-font-reading/src/tables/aat.rs::entries",
      "crates/console-core-font-reading/src/tables/aat.rs::segments",
      "crates/console-core-font-reading/src/tables/bitmap.rs::image_data_offset",
      "crates/console-core-font-reading/src/tables/bitmap.rs::image_format",
      "crates/console-core-font-reading/src/tables/bitmap.rs::index_format",
      "crates/console-core-font-reading/src/tables/cmap.rs::find_cmap12",
      "crates/console-core-font-reading/src/tables/cmap.rs::find_cmap14",
      "crates/console-core-font-reading/src/tables/cmap.rs::find_cmap4",
      "crates/console-core-font-reading/src/tables/glyf.rs::component_glyphs_and_flags",
      "crates/console-core-font-reading/src/tables/glyf.rs::components",
      "crates/console-core-font-reading/src/tables/gpos/closure.rs::closure_lookups",
      "crates/console-core-font-reading/src/tables/gpos/closure.rs::collect_features",
      "crates/console-core-font-reading/src/tables/gpos/closure.rs::collect_lookups",
      "crates/console-core-font-reading/src/tables/gsub/closure.rs::closure_lookups",
      "crates/console-core-font-reading/src/tables/gsub/closure.rs::collect_features",
      "crates/console-core-font-reading/src/tables/gsub/closure.rs::collect_lookups",
      "crates/console-core-font-reading/src/tables/layout.rs::population",
      "crates/console-core-font-reading/src/tables/layout/closure.rs::coverage",
      "crates/console-core-font-reading/src/tables/layout/feature.rs::get",
      "crates/console-core-font-reading/src/tables/layout/script.rs::get",
      "crates/console-core-font-reading/src/tables/layout/script.rs::index_for_tag",
      "crates/console-core-font-reading/src/tables/layout/script.rs::lang_sys_index_for_tag",
      "crates/console-core-font-reading/src/tables/trak.rs::per_size_values",
      "crates/console-core-font-reading/src/tables/trak.rs::size_table",
      "crates/console-core-font-reading/src/tables/variations.rs::active_tuples_at",
      "crates/console-core-font-reading/src/tables/variations.rs::intermediate_end_tuple",
      "crates/console-core-font-reading/src/tables/variations.rs::intermediate_start_tuple",
      "crates/console-core-font-reading/src/tables/variations.rs::tuples",
      "crates/console-core-font-reading/src/traversal.rs::offset",
      "crates/console-core-font-reading/src/traversal.rs::offset_to_array_of_scalars",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/progression.rs::component_position_resolution_layer_progression",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/progression.rs::layer_resolution_component_position_progression",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/progression.rs::position_component_resolution_layer_progression",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/progression.rs::resolution_layer_component_position_progression",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/progression.rs::resolution_position_component_layer_progression",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/tile.rs::code_block_height",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/tile.rs::code_block_width",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/tile.rs::num_precincts_x",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/j2c/tile.rs::num_precincts_y",
      "crates/console-core-path-rasterizer/src/mask.rs::submask",
      "crates/console-core-path-rasterizer/src/mask.rs::subpixmap",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::color_k",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::gamma_compress_22",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::gamma_compress_srgb",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::gamma_expand_22",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::gamma_expand_srgb",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::hue_k",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::load_8888_tail",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::luminosity_k",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::mask_2pt_conical_degenerates",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::mask_2pt_conical_nan",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::reflect",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::repeat",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::saturation_k",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::xy_to_2pt_conical_greater",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::xy_to_2pt_conical_smaller",
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::xy_to_2pt_conical_well_behaved",
      "crates/console-core-path-rasterizer/src/pipeline/lowp.rs::load_8888_tail",
      "crates/console-core-path-rasterizer/src/pixmap.rs::from_bytes",
      "crates/console-core-path-rasterizer/src/pixmap.rs::pixel",
      "crates/console-core-path-rasterizer/src/pixmap.rs::subpixmap",
      "crates/console-core-paths/src/f32x2_t.rs::max",
      "crates/console-core-paths/src/f32x2_t.rs::min",
      "crates/console-core-paths/src/path_geometry.rs::eval_cubic_pos_at",
      "crates/console-core-paths/src/path_geometry.rs::eval_quad_at",
      "crates/console-core-paths/src/rect.rs::bbox_transform",
      "crates/console-core-paths/src/rect.rs::round",
      "crates/console-core-paths/src/rect.rs::round_out",
      "crates/console-core-paths/src/transform.rs::is_skew",
      "crates/console-core-paths/src/transform.rs::is_translate",
      "crates/console-core-portable-document-interpreter/src/color.rs::from_rgb8",
      "crates/console-core-portable-document-interpreter/src/color.rs::from_rgba8",
      "crates/console-core-portable-document-interpreter/src/font/standard_font.rs::as_str",
      "crates/console-core-portable-document-interpreter/src/font/standard_font.rs::postscript_name",
      "crates/console-core-portable-document-interpreter/src/font/true_type.rs::map_code",
      "crates/console-core-portable-document-interpreter/src/font/true_type.rs::outline_glyph",
      "crates/console-core-portable-document-interpreter/src/font/type1.rs::map_code",
      "crates/console-core-portable-document-interpreter/src/font/type1.rs::outline_glyph",
      "crates/console-core-portable-document-syntax/src/crypto/aes.rs::aes_128_block_test",
      "crates/console-core-portable-document-syntax/src/crypto/aes.rs::aes_128_cbc_test",
      "crates/console-core-portable-document-syntax/src/crypto/aes.rs::aes_256_block_test",
      "crates/console-core-portable-document-syntax/src/crypto/aes.rs::aes_256_cbc_test",
      "crates/console-core-portable-document-syntax/src/crypto/aes.rs::inv_shift_rows",
      "crates/console-core-portable-document-syntax/src/crypto/aes.rs::shift_rows",
      "crates/console-core-portable-document-syntax/src/object/array.rs::array_impl",
      "crates/console-core-portable-document-syntax/src/object/array.rs::array_ref_impl",
      "crates/console-core-portable-document-text/src/lib.rs::from_upright",
      "crates/console-core-portable-document-text/src/lib.rs::to_upright",
      "crates/console-core-postscript-tokens/src/lib.rs::parse_name",
      "crates/console-core-postscript-tokens/src/lib.rs::parse_number",
      "crates/console-core-postscript-tokens/src/lib.rs::parse_string",
      "crates/console-core-scalable-vector-graphics-rasterizer/src/filter/mod.rs::apply_diffuse_lighting",
      "crates/console-core-scalable-vector-graphics-rasterizer/src/filter/mod.rs::apply_specular_lighting",
      "crates/console-core-scalable-vector-graphics-values/src/filter_functions.rs::parse_filter_length",
      "crates/console-core-scalable-vector-graphics-values/src/filter_functions.rs::parse_filter_positive_length",
      "crates/console-core-scalable-vector-graphics-values/src/font.rs::parse_font_families",
      "crates/console-core-scalable-vector-graphics-values/src/funciri.rs::from_str",
      "crates/console-core-scalable-vector-graphics-values/src/length.rs::parse_list_length",
      "crates/console-core-scalable-vector-graphics-values/src/number.rs::parse_list_number",
      "crates/console-core-scalable-vector-graphics-values/src/stream.rs::parse_list_number_or_percent",
      "crates/console-core-scalable-vector-graphics/src/parser/filter.rs::find_filter_with_primitives",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::find_pattern_with_children",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::process_fill",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::process_stroke",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::resolve_filter_attr",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::resolve_lg_attr",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::resolve_pattern_attr",
      "crates/console-core-scalable-vector-graphics/src/parser/paint_server.rs::resolve_rg_attr",
      "crates/console-core-scalable-vector-graphics/src/tree/geom.rs::to_non_zero_rect",
      "crates/console-core-scalable-vector-graphics/src/tree/geom.rs::to_rect",
      "crates/console-core-scalable-vector-graphics/src/tree/mod.rs::abs_bounding_box",
      "crates/console-core-scalable-vector-graphics/src/tree/mod.rs::abs_stroke_bounding_box",
      "crates/console-core-scalable-vector-graphics/src/tree/mod.rs::abs_transform",
      "crates/console-core-scalable-vector-graphics/src/tree/mod.rs::bounding_box",
      "crates/console-core-scalable-vector-graphics/src/tree/mod.rs::stroke_bounding_box",
      "crates/console-core-shapes/src/lib.rs::panels",
      "crates/console-core-text-shaping/src/hb/aat/layout_kerx_table.rs::apply_state_machine_kerning",
      "crates/console-core-text-shaping/src/hb/aat/layout_kerx_table.rs::collect_start_end_safe_to_break",
      "crates/console-core-text-shaping/src/hb/aat/layout_morx_table.rs::collect_start_end_safe_to_break",
      "crates/console-core-text-shaping/src/hb/buffer.rs::merge_clusters",
      "crates/console-core-text-shaping/src/hb/buffer.rs::merge_grapheme_clusters",
      "crates/console-core-text-shaping/src/hb/kerning.rs::apply_state_machine_kerning",
      "crates/console-core-text-shaping/src/hb/ot_shaper_indic.rs::setup_syllables",
      "crates/console-core-text-shaping/src/hb/ot_shaper_indic_machine.rs::found_syllable",
      "crates/console-core-text-shaping/src/hb/ot_shaper_khmer.rs::setup_syllables",
      "crates/console-core-text-shaping/src/hb/ot_shaper_myanmar.rs::setup_syllables",
      "crates/console-core-text-shaping/src/hb/ot_shaper_myanmar_machine.rs::found_syllable",
    ],
    "audio container, control, shape, and codec helper functions repeat the same read/write pattern per format and per codec.",
  ),
  (
    &[
      "crates/console-application-clipboard/src/ipc.rs::bind",
      "crates/console-paper/src/unix.rs::bind_server",
    ],
    "Clipboard binds a stream listener and wallpaper binds a datagram socket. Each protocol probes a stale peer differently.",
  ),
  (
    &[
      "crates/console-browser-renderer-chromium/src/chromium.rs::take_object",
      "crates/console-browser-renderer-chromium/src/chromium.rs::take_string",
    ],
    "The Chromium response reader extracts different JSON value types and reports the expected type on mismatch.",
  ),
  (
    &[
      "crates/console-compositor-service-wayland/src/desktop.rs::app_id",
      "crates/console-compositor-service-wayland/src/desktop.rs::title",
    ],
    "The compositor updates separate application identity and title fields in response to separate Wayland requests.",
  ),
  (
    &[
      "crates/console-compositor-service-wayland/src/lock_recovery/policy.rs::child",
      "crates/console-compositor-service-wayland/src/lock_recovery/policy.rs::child_mut",
    ],
    "The shared and exclusive accessors carry different borrow and aliasing guarantees.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/model/font/instance.rs::as_mut_slice",
      "crates/console-core-font-reading/src/model/font/instance.rs::as_slice",
    ],
    "The shared and exclusive accessors carry different borrow and aliasing guarantees.",
  ),
  (
    &[
      "crates/console-core-networking/src/slice_storage.rs::region",
      "crates/console-core-networking/src/slice_storage.rs::region_mut",
    ],
    "The shared and exclusive accessors carry different borrow and aliasing guarantees.",
  ),
  (
    &[
      "crates/console-wayland/src/surface/retained.rs::span",
      "crates/console-wayland/src/surface/retained.rs::span_mut",
    ],
    "The shared and exclusive accessors carry different borrow and aliasing guarantees.",
  ),
  (
    &[
      "crates/console-compositor-service-wayland/src/popup.rs::anchor_edges",
      "crates/console-compositor-service-wayland/src/popup.rs::gravity_edges",
    ],
    "XDG anchor and gravity map different protocol enums to the edges of the popup.",
  ),
  (
    &[
      "crates/console-compositor/src/lib.rs::paste_into",
      "crates/console-compositor/src/lib.rs::reveal_window",
    ],
    "The two compositor requests select different native operations and different fallback commands.",
  ),
  (
    &[
      "crates/console-core-aomedia-video-1-digital-signal-processing-aarch64/src/eight_tap.rs::h_filter_8tap_8bpc_dotprod",
      "crates/console-core-aomedia-video-1-digital-signal-processing-aarch64/src/eight_tap.rs::h_filter_8tap_8bpc_i8mm",
    ],
    "The AV1 tap filters have separate target features, output widths and accumulation paths.",
  ),
  (
    &[
      "crates/console-core-aomedia-video-1-digital-signal-processing-aarch64/src/eight_tap.rs::h_filter_8tap_8bpc_neon",
      "crates/console-core-aomedia-video-1-digital-signal-processing-aarch64/src/eight_tap.rs::h_filter_8tap_8bpc_put_neon",
    ],
    "The AV1 tap filters have separate target features, output widths and accumulation paths.",
  ),
  (
    &[
      "crates/console-core-aomedia-video-1-digital-signal-processing-x86/src/eight_tap.rs::h_filter_8tap_8bpc_avx512_inner",
      "crates/console-core-aomedia-video-1-digital-signal-processing-x86/src/eight_tap.rs::h_filter_8tap_8bpc_put_avx512_inner",
    ],
    "The AV1 tap filters have separate target features, output widths and accumulation paths.",
  ),
  (
    &[
      "crates/console-core-aomedia-video-1-digital-signal-processing-x86/src/eight_tap.rs::v_filter_8tap_8bpc_avx2_inner",
      "crates/console-core-aomedia-video-1-digital-signal-processing-x86/src/eight_tap.rs::v_filter_8tap_to_i16_avx2_inner",
    ],
    "The AV1 tap filters have separate target features, output widths and accumulation paths.",
  ),
  (
    &[
      "crates/console-core-aomedia-video-1-digital-signal-processing-x86/src/eight_tap.rs::v_filter_8tap_8bpc_avx512_inner",
      "crates/console-core-aomedia-video-1-digital-signal-processing-x86/src/eight_tap.rs::v_filter_8tap_to_i16_avx512_inner",
    ],
    "The AV1 tap filters have separate target features, output widths and accumulation paths.",
  ),
  (
    &[
      "crates/console-core-atomic-writes/src/lib.rs::hold_lock_file",
      "crates/console-operating-system-files/src/transactions.rs::open_user_lock_file",
    ],
    "The user lock refuses symlinks. The atomic writer opens its lock under the transaction directory policy.",
  ),
  (
    &[
      "crates/console-core-audio-decoding-free-lossless-audio-codec-and-vorbis-headers/src/flac/metadata.rs::printable_ascii_to_string",
      "crates/console-core-audio-decoding-metadata/src/playback/flac.rs::media_type",
    ],
    "The audio header and metadata parsers validate different fields and return errors owned by their formats.",
  ),
  (
    &[
      "crates/console-core-audio-decoding-free-lossless-audio-codec/src/demuxer.rs::timestamp",
      "crates/console-core-audio-decoding-moving-picture-experts-group-audio/src/demuxer.rs::desired_timestamp",
    ],
    "Frame, sample and timestamp checks use each codec's time base and seek error rules.",
  ),
  (
    &[
      "crates/console-core-audio-decoding-ogg-container/src/mappings/flac.rs::check_frame_number",
      "crates/console-core-audio-decoding-ogg-container/src/mappings/flac.rs::check_sample_number",
    ],
    "Frame, sample and timestamp checks use each codec's time base and seek error rules.",
  ),
  (
    &[
      "crates/console-core-color/src/lib.rs::darkest_clearing",
      "crates/console-core-color/src/lib.rs::lightest_clearing",
    ],
    "The two contrast searches move opposite bounds and return opposite ends of the acceptable interval.",
  ),
  (
    &[
      "crates/console-core-effect/src/async_effect/scope.rs::await_exit",
      "crates/console-core-effect/src/async_effect/scope.rs::join",
    ],
    "Joining propagates the child exit while observing it delivers the exit as a value to the parent.",
  ),
  (
    &[
      "crates/console-core-font-database/src/language.rs::primary_language",
      "crates/console-core-font-database/src/language.rs::region",
    ],
    "The locale table projects language and region separately for each supported language identifier.",
  ),
  (
    &[
      "crates/console-core-font-metrics/src/outline/autohint/metrics/blues.rs::cycle_backward",
      "crates/console-core-font-metrics/src/outline/autohint/metrics/blues.rs::cycle_forward",
    ],
    "The forward and backward contour walkers wrap at opposite endpoints.",
  ),
  (
    &[
      "crates/console-core-font-metrics/src/variation.rs::len",
    ],
    "Named instances and variation axes count different records in the variation table.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/font_data.rs::read_array_if_present",
      "crates/console-core-font-reading/src/font_data.rs::read_at_if_present",
    ],
    "Font reads differ in the result type, offset width or length guarantee required by the caller.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/ps/cff/font.rs::new",
      "crates/console-core-font-reading/src/ps/cff/font.rs::new_hinted",
    ],
    "Font reads differ in the result type, offset width or length guarantee required by the caller.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/ps/cff/index.rs::get",
      "crates/console-core-font-reading/src/ps/cff/index.rs::get_offset",
    ],
    "Font reads differ in the result type, offset width or length guarantee required by the caller.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/ps/cff/stack.rs::verify_at_least_len",
      "crates/console-core-font-reading/src/ps/cff/stack.rs::verify_exact_len",
    ],
    "Font reads differ in the result type, offset width or length guarantee required by the caller.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/ps/hinting.rs::values",
    ],
    "Font reads differ in the result type, offset width or length guarantee required by the caller.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/bitmap.rs::image_data_offset",
      "crates/console-core-font-reading/src/tables/bitmap.rs::image_format",
      "crates/console-core-font-reading/src/tables/bitmap.rs::index_format",
      "crates/console-core-font-reading/src/tables/bitmap.rs::offset_data",
    ],
    "Each OpenType subtable format has its own fields, sizes and offset base.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/bitmap.rs::read_big_metrics",
      "crates/console-core-font-reading/src/tables/bitmap.rs::read_small_metrics",
    ],
    "Each OpenType subtable format has its own fields, sizes and offset base.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/cmap.rs::map_codepoint",
    ],
    "Each OpenType subtable format has its own fields, sizes and offset base.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/gpos.rs::subtables",
      "crates/console-core-font-reading/src/tables/gsub.rs::subtables",
    ],
    "Each OpenType subtable format has its own fields, sizes and offset base.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/colr/closure.rs::verify_glyphs",
      "crates/console-core-font-reading/src/tables/colr/closure.rs::verify_members",
    ],
    "One test compares typed set members and the other compares the numeric identifiers of glyphs.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/gsub/closure.rs::lookup_budget",
      "crates/console-core-font-reading/src/tables/layout/closure.rs::lookup_budget",
    ],
    "The closure walkers budget different lookup types and the coverage formats store different representations of glyph sets.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/layout.rs::overlap",
    ],
    "The closure walkers budget different lookup types and the coverage formats store different representations of glyph sets.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/layout/feature.rs::get",
      "crates/console-core-font-reading/src/tables/layout/script.rs::get",
      "crates/console-core-font-reading/src/tables/layout/script.rs::lang_sys",
    ],
    "Language records, names and tags resolve their own offset arrays into different record types.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/name.rs::lang_tag",
      "crates/console-core-font-reading/src/tables/name.rs::string",
    ],
    "Language records, names and tags resolve their own offset arrays into different record types.",
  ),
  (
    &[
      "crates/console-core-font-reading/src/tables/name.rs::traverse_lang_tag",
      "crates/console-core-font-reading/src/tables/name.rs::traverse_string",
    ],
    "Language records, names and tags resolve their own offset arrays into different record types.",
  ),
  (
    &[
      "crates/console-core-joint-photographic-experts-group-2000-files/src/math.rs::max_f32",
      "crates/console-core-joint-photographic-experts-group-2000-files/src/math.rs::min_f32",
    ],
    "Minimum and maximum select opposite operands of the same lane comparison.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/wide/f32x8_t.rs::max",
      "crates/console-core-path-rasterizer/src/wide/f32x8_t.rs::min",
    ],
    "Minimum and maximum select opposite operands of the same lane comparison.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/wide/u16x16_t.rs::max",
      "crates/console-core-path-rasterizer/src/wide/u16x16_t.rs::min",
    ],
    "Minimum and maximum select opposite operands of the same lane comparison.",
  ),
  (
    &[
      "crates/console-core-networking/src/interface/polling/internet_protocol_version_4.rs::version_4_address",
      "crates/console-core-networking/src/interface/polling/internet_protocol_version_6.rs::version_6_address",
    ],
    "IPv4 and IPv6 have distinct address widths and header or prefix types.",
  ),
  (
    &[
      "crates/console-core-networking/src/interface/route.rs::remove_default_ipv4_route",
      "crates/console-core-networking/src/interface/route.rs::remove_default_ipv6_route",
    ],
    "IPv4 and IPv6 have distinct address widths and header or prefix types.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol.rs::pseudo_header_v4",
      "crates/console-core-networking/src/wire/internet_protocol.rs::pseudo_header_v6",
    ],
    "IPv4 and IPv6 have distinct address widths and header or prefix types.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::contains_subnet",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::contains_subnet",
    ],
    "IPv4 and IPv6 have distinct address widths and header or prefix types.",
  ),
  (
    &[
      "crates/console-core-networking/src/interface/polling/tests/internet_protocol_version_6.rs::hop_by_hop_skip_with_icmp",
      "crates/console-core-networking/src/interface/polling/tests/internet_protocol_version_6.rs::icmp_echo_reply_as_input",
      "crates/console-core-networking/src/interface/polling/tests/internet_protocol_version_6.rs::icmp_echo_request",
    ],
    "These packet and socket scenarios exercise different protocol responses, destinations and consumption rules.",
  ),
  (
    &[
      "crates/console-core-networking/src/interface/polling/tests/internet_protocol_version_6.rs::unknown_proto",
      "crates/console-core-networking/src/interface/polling/tests/internet_protocol_version_6.rs::unknown_proto_with_multicast_dst_address",
    ],
    "These packet and socket scenarios exercise different protocol responses, destinations and consumption rules.",
  ),
  (
    &[
      "crates/console-core-networking/src/socket/user_datagram_protocol.rs::test_peek_truncated_slice",
      "crates/console-core-networking/src/socket/user_datagram_protocol.rs::test_recv_truncated_slice",
    ],
    "These packet and socket scenarios exercise different protocol responses, destinations and consumption rules.",
  ),
  (
    &[
      "crates/console-core-networking/src/socket/transmission_control_protocol.rs::is_active",
      "crates/console-core-networking/src/socket/transmission_control_protocol.rs::is_open",
    ],
    "The socket states and buffer operations distinguish a connection from a listener and a peek from consuming data.",
  ),
  (
    &[
      "crates/console-core-networking/src/socket/user_datagram_protocol.rs::peek_slice",
      "crates/console-core-networking/src/socket/user_datagram_protocol.rs::receive_slice",
    ],
    "The socket states and buffer operations distinguish a connection from a listener and a peek from consuming data.",
  ),
  (
    &[
      "crates/console-core-networking/src/socket/user_datagram_protocol.rs::send",
      "crates/console-core-networking/src/socket/user_datagram_protocol.rs::send_with",
    ],
    "The socket states and buffer operations distinguish a connection from a listener and a peek from consuming data.",
  ),
  (
    &[
      "crates/console-core-networking/src/storage/ring_buffer.rs::dequeue_many",
      "crates/console-core-networking/src/storage/ring_buffer.rs::enqueue_many",
    ],
    "Ring buffer producers and consumers transfer in opposite directions and advance different cursors.",
  ),
  (
    &[
      "crates/console-core-networking/src/storage/ring_buffer.rs::dequeue_slice",
      "crates/console-core-networking/src/storage/ring_buffer.rs::enqueue_slice",
    ],
    "Ring buffer producers and consumers transfer in opposite directions and advance different cursors.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::protocol_type",
      "crates/console-core-networking/src/wire/ethernet.rs::ethertype",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_hardware_type",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_operation",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_protocol_type",
      "crates/console-core-networking/src/wire/ethernet.rs::set_ethertype",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_source_hardware_addr",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_source_protocol_addr",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_target_hardware_addr",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::set_target_protocol_addr",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::source_hardware_addr",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::source_protocol_addr",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::target_hardware_addr",
      "crates/console-core-networking/src/wire/address_resolution_protocol.rs::target_protocol_addr",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/ethernet.rs::set_dst_addr",
      "crates/console-core-networking/src/wire/ethernet.rs::set_src_addr",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_4.rs::set_checksum",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_4.rs::set_echo_ident",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_4.rs::set_echo_seq_no",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_6.rs::set_checksum",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_6.rs::set_echo_ident",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_6.rs::set_echo_seq_no",
      "crates/console-core-networking/src/wire/internet_group_management_protocol.rs::set_checksum",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_checksum",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_ident",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_total_len",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::set_nr_mcast_addr_rcrds",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_checksum",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_dst_port",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_src_port",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_urgent_at",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_window_len",
      "crates/console-core-networking/src/wire/user_datagram_protocol.rs::set_checksum",
      "crates/console-core-networking/src/wire/user_datagram_protocol.rs::set_dst_port",
      "crates/console-core-networking/src/wire/user_datagram_protocol.rs::set_len",
      "crates/console-core-networking/src/wire/user_datagram_protocol.rs::set_src_port",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_4.rs::set_msg_type",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_6.rs::set_msg_type",
      "crates/console-core-networking/src/wire/internet_group_management_protocol.rs::set_msg_type",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_6.rs::set_param_problem_ptr",
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_6.rs::set_pkt_too_big_mtu",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_group_management_protocol.rs::group_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::dst_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::src_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::dst_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::src_addr",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::mcast_addr",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::dest_addr",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::target_addr",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::prefix",
      "crates/console-core-networking/src/wire/version_6_routing.rs::home_address",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_group_management_protocol.rs::set_group_address",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_dst_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_src_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::set_dst_addr",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::set_src_addr",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::set_mcast_addr",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_dest_addr",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_target_addr",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::set_prefix",
      "crates/console-core-networking/src/wire/version_6_routing.rs::set_home_address",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::clear_flags",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_frag_offset",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_dscp",
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_ecn",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol_version_4.rs::set_next_header",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::set_next_header",
      "crates/console-core-networking/src/wire/version_6_extension_header.rs::set_next_header",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::set_payload_len",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::set_max_resp_code",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::set_num_srcs",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::set_traffic_class",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::set_version",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::clear_s_flag",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::set_qrv",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::reachable_time",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::retrans_time",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::router_lifetime",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::preferred_lifetime",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::valid_lifetime",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_neighbor_flags",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_router_flags",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::set_prefix_flags",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_reachable_time",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_retrans_time",
      "crates/console-core-networking/src/wire/neighbor_discovery.rs::set_router_lifetime",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::set_preferred_lifetime",
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::set_valid_lifetime",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::set_mtu",
      "crates/console-core-networking/src/wire/version_6_fragment.rs::set_ident",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::set_option_type",
      "crates/console-core-networking/src/wire/version_6_option.rs::set_option_type",
      "crates/console-core-networking/src/wire/version_6_routing.rs::set_routing_type",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::ack",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::cwr",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::ece",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::fin",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::ns",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::psh",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::rst",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::syn",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::urg",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::ack_number",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::seq_number",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_ack",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_cwr",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_ece",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_fin",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_ns",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_psh",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_rst",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_syn",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_urg",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_ack_number",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::set_seq_number",
    ],
    "Each wire accessor names its protocol field and fixes its offset, mask or byte order so callers never supply those values.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_4.rs::check_len",
      "crates/console-core-networking/src/wire/internet_group_management_protocol.rs::check_len",
      "crates/console-core-networking/src/wire/internet_protocol_version_6.rs::check_len",
      "crates/console-core-networking/src/wire/multicast_listener_discovery.rs::check_len",
    ],
    "Header lengths and checksum coverage depend on the protocol and which part of the packet has already been checked.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_control_message_protocol_version_4.rs::fill_checksum",
      "crates/console-core-networking/src/wire/internet_group_management_protocol.rs::fill_checksum",
    ],
    "Header lengths and checksum coverage depend on the protocol and which part of the packet has already been checked.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::verify_checksum",
      "crates/console-core-networking/src/wire/transmission_control_protocol.rs::verify_partial_checksum",
    ],
    "Header lengths and checksum coverage depend on the protocol and which part of the packet has already been checked.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/internet_protocol.rs::contains_addr",
      "crates/console-core-networking/src/wire/internet_protocol.rs::contains_subnet",
    ],
    "Subnet membership compares a network prefix while address membership tests one host.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::data",
      "crates/console-core-networking/src/wire/version_6_option.rs::data",
    ],
    "Packet options expose payloads after different fixed header layouts.",
  ),
  (
    &[
      "crates/console-core-networking/src/wire/neighbor_discovery_option.rs::data_mut",
      "crates/console-core-networking/src/wire/version_6_option.rs::data_mut",
    ],
    "Packet options expose payloads after different fixed header layouts.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/edge.rs::update",
    ],
    "Quadratic and cubic edges use different polynomial degrees and subdivision steps.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/scan/hairline.rs::cubic",
      "crates/console-core-path-rasterizer/src/scan/hairline.rs::quad",
    ],
    "Quadratic and cubic edges use different polynomial degrees and subdivision steps.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/path64/cubic64.rs::push_distinct",
      "crates/console-core-path-rasterizer/src/path64/quad64.rs::add_parameter",
    ],
    "The quadratic parameter set and cubic root set have different capacities and numeric acceptance criteria.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::gradient_channels",
      "crates/console-core-path-rasterizer/src/pipeline/lowp.rs::gradient_channels",
    ],
    "The raster pipelines operate on different lane counts, pixel formats and vector element types.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::interpolate_channels",
      "crates/console-core-path-rasterizer/src/pipeline/lowp.rs::interpolate_channels",
    ],
    "The raster pipelines operate on different lane counts, pixel formats and vector element types.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/pipeline/highp.rs::store_8888_tail",
      "crates/console-core-path-rasterizer/src/pipeline/lowp.rs::store_8888_tail",
    ],
    "The raster pipelines operate on different lane counts, pixel formats and vector element types.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/pipeline/mod.rs::bytes_at",
      "crates/console-core-path-rasterizer/src/pipeline/mod.rs::mask_from",
    ],
    "The raster pipelines operate on different lane counts, pixel formats and vector element types.",
  ),
  (
    &[
      "crates/console-core-path-rasterizer/src/wide/f32x8_t.rs::trunc_int",
      "crates/console-core-path-rasterizer/src/wide/i32x8_t.rs::to_f32x8",
    ],
    "The raster pipelines operate on different lane counts, pixel formats and vector element types.",
  ),
  (
    &[
      "crates/console-core-paths/src/path.rs::include",
      "crates/console-core-scalable-vector-graphics/src/text/colr.rs::add_point",
    ],
    "Path and SVG bounds receive points from different geometry types.",
  ),
  (
    &[
      "crates/console-core-paths/src/transform.rs::is_scale",
      "crates/console-core-paths/src/transform.rs::is_skew",
      "crates/console-core-paths/src/transform.rs::is_translate",
    ],
    "Each predicate selects a different part of the affine transform.",
  ),
  (
    &[
      "crates/console-core-portable-document-interpreter/src/font/outline.rs::char_code_to_unicode",
      "crates/console-core-portable-document-interpreter/src/font/outline.rs::outline_glyph",
    ],
    "PDF font dispatch visits the same font formats for separate mapping, outline and program queries.",
  ),
  (
    &[
      "crates/console-core-portable-document-interpreter/src/font/type1.rs::is_cff",
      "crates/console-core-portable-document-interpreter/src/font/type1.rs::is_type1",
    ],
    "PDF font dispatch visits the same font formats for separate mapping, outline and program queries.",
  ),
  (
    &[
      "crates/console-core-scalable-vector-graphics-rasterizer/src/filter/mod.rs::demultiply_alpha",
      "crates/console-core-scalable-vector-graphics-rasterizer/src/filter/mod.rs::multiply_alpha",
    ],
    "The SVG filter operations differ in alpha direction or transfer coefficients.",
  ),
  (
    &[
      "crates/console-core-scalable-vector-graphics/src/parser/filter.rs::convert_brightness_function",
      "crates/console-core-scalable-vector-graphics/src/parser/filter.rs::convert_contrast_function",
    ],
    "The SVG filter operations differ in alpha direction or transfer coefficients.",
  ),
  (
    &[
      "crates/console-core-single-instruction-multiple-data/src/floats.rs::color_mode",
      "crates/console-core-single-instruction-multiple-data/src/floats.rs::interleave",
      "crates/console-core-single-instruction-multiple-data/src/floats.rs::lift_mode",
    ],
    "Each operation dispatches across the same processors to kernels with different input and output types.",
  ),
  (
    &[
      "crates/console-core-single-instruction-multiple-data/src/lib.rs::source_over_mask_bgra",
      "crates/console-core-single-instruction-multiple-data/src/lib.rs::source_over_solid_bgra",
      "crates/console-core-single-instruction-multiple-data/src/lib.rs::weighted_pairs",
    ],
    "Each operation dispatches across the same processors to kernels with different input and output types.",
  ),
  (
    &[
      "crates/console-core-text-layout/src/shape.rs::push_span",
      "crates/console-core-text-layout/src/shape.rs::push_word",
    ],
    "A layout word and a style span accumulate different boundaries and attributes.",
  ),
  (
    &[
      "crates/console-core-text-shaping/src/hb/ot/mod.rs::feature",
      "crates/console-core-text-shaping/src/hb/ot/mod.rs::feature_tag",
      "crates/console-core-text-shaping/src/hb/ot/mod.rs::script",
    ],
    "Glyph bounds and script or feature records have distinct units and table types.",
  ),
  (
    &[
      "crates/console-core-text-shaping/src/hb/ot/mod.rs::feature_list",
      "crates/console-core-text-shaping/src/hb/ot/mod.rs::script_list",
    ],
    "Glyph bounds and script or feature records have distinct units and table types.",
  ),
  (
    &[
      "crates/console-core-video-decoding-advanced-video-coding/src/picture.rs::publish",
      "crates/console-core-video-decoding-high-efficiency-video-coding/src/picture.rs::publish",
    ],
    "The video codecs publish different frame row types with their own row indices.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part01_macros_and_2d_transforms.rs::inv_txfm_add_dct_dct_4x4_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part01_macros_and_2d_transforms.rs::inv_txfm_add_wht_wht_4x4_16bpc_avx2_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part01_macros_and_2d_transforms.rs::inv_txfm_add_dct_dct_4x4_8bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part01_macros_and_2d_transforms.rs::inv_txfm_add_wht_wht_4x4_8bpc_avx2_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::mac_madd_shr",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::mac_msub_shr",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::mac_madd_shr_v4",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::mac_msub_shr_v4",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::simd_row_dct16_8bpc_16rows_entry",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::simd_row_dct32_8bpc_16rows_entry",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part02_col_1d_avx512_pmaddwd.rs::store_avx512_row_lanes",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::store_avx2_row_lanes",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::dct8_col_pass_i16",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part04_rect_idtx_aspect.rs::dct8_row_pass_i16_simd",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part06_adst_flipadst_vh.rs::mixed8_row_adst",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part06_adst_flipadst_vh.rs::mixed8_row_dct",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part07_32x32_64x64_dct.rs::inv_txfm_add_dct_dct_32x32_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part07_32x32_64x64_dct.rs::inv_txfm_add_identity_identity_32x32_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part07_32x32_64x64_dct.rs::inv_txfm_add_identity_identity_32x32_8bpc_avx2_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_16x4_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part08_rect_dct_adst_16bpc.rs::inv_txfm_add_dct_dct_16x64_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part09_identity_hybrid_16bpc.rs::inv_txfm_add_identity_identity_16x4_16bpc_avx2_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part09_identity_hybrid_16bpc.rs::inv_txfm_add_identity_identity_16x8_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part09_identity_hybrid_16bpc.rs::inv_txfm_add_identity_identity_32x8_16bpc_avx2_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct32_odd_halves",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct32_odd_pairs",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct32_odd_quarters",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct64_odd_eighths",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct64_odd_halves",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct64_odd_pairs",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::butterfly_dct64_odd_quarters",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::inverse_adst16",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::inverse_adst8",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::rotate_dct32_odd_center",
      "crates/console-core-video-decoding-aomedia-video-1/src/itx_1d.rs::rotate_dct64_odd_center",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_h_16bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_smooth_v_16bpc_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_z2_8bpc_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/ipred.rs::ipred_z2_8bpc_v4x_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_16x16.rs::iadst_16_q",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/itx_arm_neon_32.rs::idct32_odd_q",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::filter_width16_lanes",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::filter_width6_lanes",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::filter_width8_lanes",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration.rs::wiener_filter7_16bpc_avx2_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration.rs::wiener_filter7_16bpc_avx512_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::box_vertical_16",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::box_vertical_8",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::selfguided_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::selfguided_8bpc",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::sgr_16bpc",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::sgr_8bpc",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::avg_dispatch_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::mask_dispatch_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::w_avg_dispatch_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::put_8tap_16bpc_avx2_impl_inner",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/mc.rs::put_8tap_16bpc_avx512_impl_inner",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-inverse-transforms/src/av1.rs::inverse_adst16",
      "crates/console-core-video-inverse-transforms/src/av1.rs::inverse_adst8",
    ],
    "Each transform or filter specializes its coefficients, block dimensions, bit depth or target instruction set.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/include/safe_simd/itx/part01_macros_and_2d_transforms.rs::transpose_4x4_i32",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::transpose_filter_lanes",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/loopfilter.rs::transpose_packed_rows",
    ],
    "The transform and filtering stages transpose different vector layouts under their own SIMD capability tokens.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/decode.rs::publish_inter_neighbors",
      "crates/console-core-video-decoding-aomedia-video-1/src/decode.rs::update_intrabc_context",
    ],
    "Inter prediction and intra block copying update different neighbor contexts.",
  ),
  (
    &[
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration.rs::scalar_sgr_stencil",
      "crates/console-core-video-decoding-aomedia-video-1/src/safe_simd/looprestoration_arm.rs::sgr_weighted_scalar",
    ],
    "The guided filter stencil and its weighted sum read the same neighbors with different weights.",
  ),
  (
    &[
      "crates/console-core-video-decoding-vp9/src/tile/recon.rs::round_q2",
      "crates/console-core-video-decoding-vp9/src/tile/recon.rs::round_q4",
    ],
    "The VP9 rounding operations have two and four fractional bits respectively.",
  ),
  (
    &[
      "crates/console-core-video-decoding/src/decoder.rs::from_avc",
      "crates/console-core-video-decoding/src/decoder.rs::from_hevc",
    ],
    "AVC and HEVC descriptions carry separate codec configuration types.",
  ),
  (
    &[
      "crates/console-core-webp-files/src/forward.rs::walsh_row",
      "crates/console-core-webp-files/src/inverse.rs::pass",
      "crates/console-core-webp-files/src/inverse.rs::walsh_column",
    ],
    "The Walsh row and column passes traverse different axes and apply stage-specific scaling.",
  ),
  (
    &[
      "crates/console-device/src/bin/console-update.rs::prepare_configuration_directory",
      "crates/console-device/src/bin/console-update.rs::prepare_release_directory",
    ],
    "Configuration and release directories require different creation modes and validation.",
  ),
  (
    &[
      "crates/console-draw-painting/src/panel.rs::fill_rounded",
      "crates/console-draw-painting/src/panel.rs::fill_rounded_ground",
    ],
    "Rounded backgrounds and ordinary fills differ in coverage, and mask rows and color rows have different pixel representations.",
  ),
  (
    &[
      "crates/console-draw-painting/src/text.rs::blit_color_rows",
      "crates/console-draw-painting/src/text.rs::blit_mask_rows",
    ],
    "Rounded backgrounds and ordinary fills differ in coverage, and mask rows and color rows have different pixel representations.",
  ),
  (
    &[
      "crates/console-home-screen/src/lib.rs::file",
      "crates/console-home-screen/src/shape.rs::at",
    ],
    "Orientation chooses state and configuration files independently in different base directories.",
  ),
  (
    &[
      "crates/console-input-dictation/src/comparing.rs::compiling",
      "crates/console-input-dictation/src/comparing.rs::configuring",
    ],
    "CMake configuration selects backend flags and compilation selects a target. The two build phases have different argument lists.",
  ),
  (
    &[
      "crates/console-input-dictation/src/lib.rs::compiling",
      "crates/console-input-dictation/src/lib.rs::configuring",
    ],
    "CMake configuration selects backend flags and compilation selects a target. The two build phases have different argument lists.",
  ),
  (
    &[
      "crates/console-notifications/src/saying.rs::forget",
      "crates/console-notifications/src/saying.rs::write",
    ],
    "Forgetting clears stored notification state and writing persists the current count.",
  ),
  (
    &[
      "crates/console-operating-system-linux-vulkan/src/device.rs::read",
      "crates/console-operating-system-linux-vulkan/src/device.rs::write",
    ],
    "Reading fills an exclusive buffer while writing transfers from a shared buffer through a different system operation.",
  ),
  (
    &[
      "crates/console-operating-system-processes/src/pipe.rs::read_some",
      "crates/console-operating-system-processes/src/pipe.rs::write_some",
    ],
    "Reading fills an exclusive buffer while writing transfers from a shared buffer through a different system operation.",
  ),
  (
    &[
      "crates/console-package-manager-flatpak/src/lib.rs::install",
      "crates/console-package-manager-flatpak/src/lib.rs::remove",
    ],
    "The package manager exposes installation and removal as distinct commands with separate arguments.",
  ),
  (
    &[
      "crates/console-panel-user-interface-strip/src/keys.rs::driven",
      "crates/console-panel-user-interface-strip/src/keys.rs::sought",
    ],
    "Directional traversal and pointer hit testing choose a control from different input and geometry.",
  ),
  (
    &[
      "crates/console-panel-user-interface/src/surface.rs::chosen_toward",
      "crates/console-panel-user-interface/src/surface.rs::chosen_under",
    ],
    "Directional traversal and pointer hit testing choose a control from different input and geometry.",
  ),
  (
    &[
      "crates/console-status-bar/src/bin/console-bar/waking.rs::native_surfaces",
      "crates/console-status-bar/src/bin/console-bar/waking.rs::resume_source",
    ],
    "Each bar source owns a distinct event subscription and callback lifetime.",
  ),
  (
    &[
      "crates/console-status-bar/src/watch.rs::watch",
      "crates/console-status-bar/src/watch.rs::watching_notifications",
    ],
    "Each bar source owns a distinct event subscription and callback lifetime.",
  ),
  (
    &[
      "crates/console-core-font-metrics/src/bitmap.rs::iter",
      "crates/console-core-font-metrics/src/variation.rs::iter",
    ],
    "Axes, named instances and bitmap strikes iterate different table records.",
  ),
  (
    &[
      "crates/console-core-font-metrics/src/outline/autohint/recorder.rs::record_ip_after",
      "crates/console-core-font-metrics/src/outline/autohint/recorder.rs::record_ip_before",
    ],
    "Interpolation before and after the touched points records different hint commands.",
  ),
  (
    &[
      "crates/console-core-text-shaping/src/hb/buffer.rs::unsafe_to_concat",
      "crates/console-core-text-shaping/src/hb/buffer.rs::unsafe_to_concat_from_outbuffer",
    ],
    "The two spans start in different glyph buffers and use different positions.",
  ),
];

const NOT_YET: [&[&str]; 0] = [
];

const KEYWORDS: [&str; 30] = [
  "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "false",
  "fn", "for", "if", "impl", "in", "let", "loop", "match", "move", "mut", "pub", "ref", "return",
  "self", "static", "struct", "super", "true", "while",
];

type Pair = (String, String, f64);

fn root() -> Result<PathBuf, Never> {
  let crate_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
  let workspace = match crate_directory.ancestors().nth(2) {
    Some(parent) => parent,
    None => crate_directory,
  };

  match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::canonicalize(&workspace),
  ) {
    Ok(found) => Ok(found),
    Err(_not_there) => Ok(workspace.to_path_buf()),
  }
}

struct Written {
  named: String,
  shape: BTreeSet<u64>,
}

#[derive(Clone, Copy)]
enum Closing {
  End,
  Top,
}

struct Level {
  trees: Vec<TokenTree>,
  at: u32,
  closing: Closing,
}

#[derive(Clone, Copy)]
enum Meaning {
  Named,
  AnyName,
}

impl From<bool> for Meaning {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Named,
      false => Self::AnyName,
    }
  }
}

fn meaning(
  said: &str,
  (before, after): (Option<&TokenTree>, Option<&TokenTree>),
) -> Result<Meaning, Never> {
  let called = after.is_some_and(|after_2| match after_2 {
    TokenTree::Group(group) => group.delimiter() == Delimiter::Parenthesis,
    TokenTree::Punct(punct) => punct.as_char() == ':' || punct.as_char() == '!',
    TokenTree::Ident(_) | TokenTree::Literal(_) => false,
  });

  let reached = before.is_some_and(|before_2| match before_2 {
    TokenTree::Punct(punct) => punct.as_char() == '.' || punct.as_char() == ':',
    TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Literal(_) => false,
  });

  let meant = KEYWORDS.contains(&said)
    || said.starts_with(|first: char| first.is_uppercase())
    || called
    || reached;

  Ok(Meaning::from(meant))
}

fn flatten(stream: TokenStream) -> Result<Vec<String>, Never> {
  let walking = vec![Level {
    trees: stream.into_iter().collect(),
    at: 0,
    closing: Closing::Top,
  }];
  let flattened =
    console_core_iteration::iterate((Vec::new(), walking), |(mut into, mut walking_2)| {
      let top = match walking_2.last_mut() {
        Some(top) => top,
        None => return Ok(Step::Halt(into)),
      };

      let Ok(at) = index(top.at);
      let tree = top.trees.get(at).cloned();
      let before = at
        .checked_sub(1)
        .and_then(|before| top.trees.get(before))
        .cloned();
      let after = top.trees.get(at.saturating_add(1)).cloned();

      top.at = top.at.saturating_add(1);

      match tree {
        None => {
          let closing = top.closing;

          walking_2.pop();

          match closing {
            Closing::End => into.push("end".to_string()),
            Closing::Top => {}
          }
        }
        Some(TokenTree::Group(group)) => {
          into.push(format!("{:?}", group.delimiter()));
          walking_2.push(Level {
            trees: group.stream().into_iter().collect(),
            at: 0,
            closing: Closing::End,
          });
        }
        Some(TokenTree::Punct(punct)) => into.push(punct.as_char().to_string()),
        Some(TokenTree::Literal(literal)) => {
          let said = literal.to_string();

          match said.as_bytes().first() {
            Some(b'"' | b'r') => into.push("\"\"".to_string()),
            Some(_) | None => into.push(said),
          }
        }
        Some(TokenTree::Ident(ident)) => {
          let said = ident.to_string();
          let Ok(meant) = meaning(&said, (before.as_ref(), after.as_ref()));

          match meant {
            Meaning::Named => into.push(said),
            Meaning::AnyName => into.push("_".to_string()),
          }
        }
      }

      Ok(Step::Again((into, walking_2)))
    });

  Ok(match flattened {
    Ok(into) => into,
    Err(_endless) => Vec::new(),
  })
}

fn shape(body: &syn::Block) -> Result<Option<BTreeSet<u64>>, Never> {
  let Ok(tokens) = flatten(body.to_token_stream());
  let Ok(long) = fitted::<_, u32>(tokens.len());
  let Ok(run) = index(RUN);

  Ok(
    match ::core::cmp::PartialOrd::partial_cmp(&(long), &(SHORTEST)) {
      Some(::core::cmp::Ordering::Less) => None,
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => Some(
        tokens
          .windows(run.max(1))
          .map(|run_2| {
            let mut hasher = DefaultHasher::new();
            run_2.hash(&mut hasher);
            hasher.finish()
          })
          .collect(),
      ),
    },
  )
}

#[derive(Clone, Copy)]
enum Caller {
  ByATest,
  ByTheTree,
}

fn asked_by(attributes: &[syn::Attribute]) -> Result<Caller, Never> {
  let test = attributes
    .iter()
    .any(|attribute| attribute.path().is_ident("test"));

  Ok(match Membership::from(test) {
    Membership::Included => Caller::ByATest,
    Membership::Excluded => Caller::ByTheTree,
  })
}

struct Reading<'a> {
  file: &'a str,
  found: &'a mut Vec<Written>,
}

impl Reading<'_> {
  fn keep(
    &mut self,
    (ident, attributes, body): (&syn::Ident, &[syn::Attribute], &syn::Block),
  ) -> Result<(), Never> {
    let Ok(line) = fitted::<_, u32>(ident.span().start().line);
    let Ok(asked) = asked_by(attributes);
    let Ok(shape) = shape(body);

    match (asked, shape) {
      (Caller::ByTheTree, Some(shape_2)) => self.found.push(Written {
        named: format!("{}::{ident}:{line}", self.file),
        shape: shape_2,
      }),
      (Caller::ByATest, _) | (Caller::ByTheTree, None) => {}
    }

    Ok(())
  }
}

impl<'ast> Visit<'ast> for Reading<'_> {
  fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
    let Ok(()) = self.keep((&item.sig.ident, &item.attrs, &item.block));

    syn::visit::visit_item_fn(self, item);
  }

  fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
    match Membership::from(item.trait_.is_some()) {
      Membership::Included => {}
      Membership::Excluded => syn::visit::visit_item_impl(self, item),
    }
  }

  fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
    let Ok(()) = self.keep((&item.sig.ident, &item.attrs, &item.block));

    syn::visit::visit_impl_item_fn(self, item);
  }
}

fn read(top: &Path, files: &[PathBuf]) -> Result<Vec<Written>, Never> {
  let mut found = Vec::new();

  for at in files {
    let said = match console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_text(at),
    ) {
      Ok(said) => said,
      Err(_unreadable) => continue,
    };
    let parsed = match syn::parse_file(&said) {
      Ok(parsed) => parsed,
      Err(_not_rust_syn_reads) => continue,
    };
    let file = match at.strip_prefix(top) {
      Ok(inside) => inside.display().to_string(),
      Err(_outside_the_tree) => at.display().to_string(),
    };

    Reading {
      file: &file,
      found: &mut found,
    }
    .visit_file(&parsed);
  }

  Ok(found)
}

fn scan_sources() -> Result<Vec<Written>, Never> {
  let Ok(top) = root();
  let Ok(files) = console_repository::sources::LocalSources::run(
    console_repository::sources::under(&top.join("crates")),
  );
  let Ok(hands) =
    fitted::<_, u32>(std::thread::available_parallelism().map_or(1, |hands| hands.get()));
  let Ok(many) = fitted::<_, u32>(files.len());
  let Ok(each) = index(many.div_ceil(hands.max(1)).max(1));
  let shares = files.chunks(each.max(1));
  let mut batches = Vec::new();
  batches.resize_with(shares.len().min(files.len()), Vec::new);

  let (top_2, output) = (&top, &mut batches);

  std::thread::scope(move |scope| {
    for (share, written) in shares.zip(output) {
      #[cfg_attr(
        dylint_lib = "explicit103_no_thread_per_item",
        expect(
          explicit103_no_thread_per_item,
          reason = "this fixture exercises isolated simultaneous repository readers, each with a statically limited share of work"
        )
      )]
      scope.spawn(move || {
        let Ok(read) = read(top_2, share);

        *written = read;
      });
    }
  });

  Ok(batches.into_iter().flatten().collect())
}

fn similar_pairs() -> Result<Vec<Pair>, Never> {
  let Ok(every) = scan_sources();
  let mut frequency = HashMap::<u64, u32>::new();

  for function in &every {
    for run in &function.shape {
      let count = frequency.entry(*run).or_default();
      *count = count.saturating_add(1);
    }
  }

  let mut holding = HashMap::<u64, Vec<(u32, &Written)>>::new();
  let mut alike = Vec::new();

  for (function, at) in every.iter().zip(0u32..) {
    let Ok(prefix) = candidate_prefix(function, &frequency);
    let mut met = HashSet::new();

    for run in prefix {
      let holders = holding.entry(run).or_default();

      for (earlier, former) in holders.iter() {
        match Membership::from(met.insert(*earlier)) {
          Membership::Included => {
            let Ok(pair) = compare(former, function);
            alike.extend(pair);
          }
          Membership::Excluded => {}
        }
      }

      holders.push((at, function));
    }
  }

  alike.sort_by(|one, other| {
    other
      .2
      .total_cmp(&one.2)
      .then_with(|| one.0.cmp(&other.0))
      .then_with(|| one.1.cmp(&other.1))
  });

  Ok(alike)
}

fn candidate_prefix(
  function: &Written,
  frequency: &HashMap<u64, u32>,
) -> Result<Vec<u64>, Never> {
  let Ok(length) = fitted::<_, u32>(function.shape.len());
  let shared = length
    .saturating_mul(ALIKE_NUMERATOR)
    .div_ceil(ALIKE_DENOMINATOR)
    .max(MET);
  let Ok(prefix) = index(length.saturating_add(1).saturating_sub(shared));
  let mut runs: Vec<u64> = function.shape.iter().copied().collect();
  runs.sort_unstable_by_key(|run| {
    let sightings = match frequency.get(run) {
      Some(count) => *count,
      None => 0,
    };

    (sightings, *run)
  });
  runs.truncate(prefix);

  Ok(runs)
}

fn compare(one: &Written, other: &Written) -> Result<Option<Pair>, Never> {
  let Ok(first) = fitted::<_, u32>(one.shape.len());
  let Ok(second) = fitted::<_, u32>(other.shape.len());
  let minimum = first
    .max(second)
    .saturating_mul(ALIKE_NUMERATOR)
    .div_ceil(ALIKE_DENOMINATOR);

  match ::core::cmp::PartialOrd::partial_cmp(&(first.min(second)), &(minimum.max(MET))) {
    Some(::core::cmp::Ordering::Greater | ::core::cmp::Ordering::Equal) => {}
    Some(::core::cmp::Ordering::Less) | None => return Ok(None),
  }

  let Ok(shared) = fitted::<_, u32>(one.shape.intersection(&other.shape).count());
  let either = first.saturating_add(second).saturating_sub(shared).max(1);
  let score = f64::from(shared) / f64::from(either);
  let threshold = f64::from(ALIKE_NUMERATOR) / f64::from(ALIKE_DENOMINATOR);

  Ok(
    match Membership::from(shared >= MET && score >= threshold) {
      Membership::Included => Some((one.named.clone(), other.named.clone(), score)),
      Membership::Excluded => None,
    },
  )
}

fn without_line(named: &str) -> Result<&str, Never> {
  Ok(
    named
      .rsplit_once(':')
      .map_or(named, |(named_2, _line)| named_2),
  )
}

fn groups(pairs: &[Pair]) -> Result<Vec<BTreeSet<String>>, Never> {
  let mut held: Vec<BTreeSet<String>> = Vec::new();

  for (one, other, _) in pairs {
    let (touching, apart): (Vec<BTreeSet<String>>, Vec<BTreeSet<String>>) = held
      .into_iter()
      .partition(|group| group.contains(one) || group.contains(other));

    let mut joined: BTreeSet<String> = touching.into_iter().flatten().collect();
    joined.insert(one.clone());
    joined.insert(other.clone());

    held = apart;
    held.push(joined);
  }

  held.sort();

  Ok(held)
}

fn let_through() -> Result<impl Iterator<Item = &'static [&'static str]>, Never> {
  Ok(
    ALIKE
      .iter()
      .map(|(group, _why)| *group)
      .chain(NOT_YET.iter().copied()),
  )
}

fn allowed() -> Result<BTreeSet<(&'static str, &'static str)>, Never> {
  let Ok(every) = let_through();

  Ok(
    every
      .flat_map(|group| {
        group
          .iter()
          .flat_map(move |one| group.iter().map(move |other| (*one, *other)))
      })
      .collect(),
  )
}

#[test]
fn no_function_is_written_twice() {
  let Ok(pairs) = similar_pairs();
  let Ok(allowed) = allowed();

  let twice: Vec<Pair> = pairs
    .into_iter()
    .filter(|(one, other, _)| {
      let (Ok(one_2), Ok(other_2)) = (without_line(one), without_line(other));

      !allowed.contains(&(one_2, other_2))
    })
    .collect();

  let Ok(grouped) = groups(&twice);

  let said: Vec<String> = grouped
    .into_iter()
    .map(|group| group.into_iter().collect::<Vec<String>>().join("\n    "))
    .collect();

  assert!(
    said.is_empty(),
    "a function written again is one of them guessing; call the other, or put the group on ALIKE with why:\n\n    {}",
    said.join("\n\n    ")
  );
}

#[test]
fn every_group_let_stay_is_still_alike() {
  let Ok(pairs) = similar_pairs();
  let Ok(allowed) = allowed();
  let Ok(every) = let_through();

  let met: BTreeSet<&str> = pairs
    .iter()
    .filter_map(|(one, other, _)| {
      let (Ok(one_2), Ok(other_2)) = (without_line(one), without_line(other));

      match Membership::from(allowed.contains(&(one_2, other_2))) {
        Membership::Included => Some([one_2, other_2]),
        Membership::Excluded => None,
      }
    })
    .flatten()
    .collect();

  let stale: Vec<String> = every
    .flatten()
    .filter(|member| !met.contains(**member))
    .map(|member| member.to_string())
    .collect();

  assert!(
    stale.is_empty(),
    "a function no longer alike the rest of its group is a line to delete rather than a permission to keep: {stale:?}"
  );
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
