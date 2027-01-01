//! Prefer the workspace implementation of a library capability.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_span;

use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::macros::root_macro_call_first_node;
use rustc_hir::{
  Expr, HirId, Item, ItemKind, Node, Path, UseKind,
  def_id::{DefId, LOCAL_CRATE},
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_span::Span;

dylint_linting::declare_late_lint! {
    /// EXPLICIT133: Prefer the workspace implementation of a library capability.
    pub EXPLICIT133_PREFER_WORKSPACE_CRATES,
    Warn,
    "Prefer the workspace implementation of a library capability"
}

fn replacement(library: &str) -> Option<(&'static str, &'static str)> {
  Some(match library {
    "hex" | "base16ct" => ("console_core_bytes", "hex::{encode, decode, decode_pair}"),
    "base64" | "base64ct" => (
      "console_core_bytes",
      "base64::{encode, decode, decode_canonical}",
    ),
    "crc32fast" => ("console_core_checksums", "crc32::{of, update}"),
    "adler" | "adler2" => ("console_core_checksums", "adler32::of"),
    "md5" => ("console_core_checksums", "md5::digest"),
    "sha2" => ("console_core_checksums", "{sha256, sha384, sha512}"),
    "flate2" | "miniz_oxide" => ("console_core_deflate", "{inflate, deflate, zlib, gzip}"),
    "zip" => ("console_core_zip_files", "{entries, find, extract}"),
    "weezl" => ("console_core_lempel_ziv_welch", "decode"),
    "ogg" => ("console_core_ogg_pages", "{Page, Packets}"),
    "symphonia" => (
      "console_core_audio_decoding",
      "{codec_registry, format_probe}",
    ),
    "roxmltree" => ("console_core_extensible_markup", "Document"),
    "xmlwriter" => ("console_core_extensible_markup_writer", "XmlWriter"),
    "xmlparser" => ("console_core_markup_tokens", "tokenize"),
    "simplecss" => ("console_core_cascading_style_sheets", "StyleSheet"),
    "svgtypes" => ("console_core_scalable_vector_graphics_values", "PathParser"),
    "usvg" => ("console_core_scalable_vector_graphics", "Tree"),
    "resvg" => ("console_core_scalable_vector_graphics_rasterizer", "render"),
    "tiny_skia_path" => ("console_core_paths", "{Path, PathBuilder}"),
    "tiny_skia" => ("console_core_path_rasterizer", "{Pixmap, Paint}"),
    "fast_image_resize" => ("console_core_picture_scaling", "{scaled, catmull_rom}"),
    "qrcode" | "qrcodegen" => ("console_core_quick_response_codes", "encoded"),
    "jpeg_decoder" | "zune_jpeg" => (
      "console_core_joint_photographic_experts_group_files",
      "decoded_as_stored",
    ),
    "gif" => (
      "console_core_graphics_interchange_format_files",
      "decoded_frame",
    ),
    "image_webp" => ("console_core_webp_files", "decoded"),
    "png" => (
      "console_core_portable_network_graphics_files",
      "{measured, decoded, encoded}",
    ),
    "image" => (
      "console_core_raster_image_decoding",
      "{measured, decoded, encoded}",
    ),
    "fontdb" => ("console_operating_system_font_database", "Database"),
    "read_fonts" | "ttf_parser" => ("console_core_font_reading", "FontRef"),
    "font_types" => ("console_core_font_types", "{GlyphId, Fixed}"),
    "rustybuzz" => ("console_core_text_shaping", "shape"),
    "unicode_segmentation" => ("console_core_text_boundaries", "UnicodeSegmentation"),
    "unicode_bidi" => ("console_core_text_direction", "BidiInfo"),
    "unicode_linebreak" => ("console_core_line_breaking", "linebreaks"),
    "unicode_script" => ("console_core_writing_scripts", "UnicodeScript"),
    "unicode_vo" => ("console_core_vertical_orientation", "orientation"),
    "log" => ("console_core_logging", "emit"),
    "tracing" => ("console_core_tracing", "Span"),
    "uuid" => ("console_core_universally_unique_identifiers", "Uuid"),
    "arrayvec" => ("console_core_fixed_capacity_vectors", "FixedVec"),
    "phf" => ("console_core_perfect_hash", "Map"),
    "clap" | "argh" | "lexopt" | "pico_args" => {
      ("console_core_arguments", "{Command, read, read_with}")
    }
    "shell_words" => ("console_core_shells", "{quote_word, join}"),
    "ini" | "configparser" => ("console_core_initialization_files", "{fields, assignments}"),
    "tempdir" | "tempfile" => ("console_operating_system_temporary_directories", "{fresh, private}"),
    "walkdir" => ("console_operating_system_directory_listing", "recursive"),
    "dirs" | "dirs_next" | "directories" | "directories_next" => {
      ("console_device_locations", "{Base, Folder, home}")
    }
    "macaddr" => ("console_core_media_access_control_addresses", "Address"),
    "percent_encoding" | "urlencoding" => ("console_core_percent_decoding", "decoded"),
    "data_url" => ("console_core_uniform_resource_locators", "DataUrl::process"),
    "rayon" => ("console_operating_system_workers", "{map, for_each, FifoPool}"),
    _ => return None,
  })
}

fn check(cx: &LateContext<'_>, id: DefId, span: Span) {
  if id.is_local() || span.in_external_macro(cx.sess().source_map()) {
    return;
  }
  let library = cx.tcx.crate_name(id.krate);
  if let Some((owner, api)) = replacement(library.as_str())
    && cx.tcx.crate_name(LOCAL_CRATE).as_str() != owner
  {
    span_lint_and_help(
      cx,
      EXPLICIT133_PREFER_WORKSPACE_CRATES,
      span,
      format!("`{library}` overlaps an existing workspace library"),
      None,
      format!(
        "prefer `{owner}::{api}` for supported operations. Document any capability the workspace API lacks"
      ),
    );
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit133PreferWorkspaceCrates {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let Some(call) = root_macro_call_first_node(cx, expr) {
      check(cx, call.def_id, call.span);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let ItemKind::Use(path, kind) = item.kind
      && kind != UseKind::ListStem
      && let Some(id) = path.res.iter().flatten().find_map(|res| res.opt_def_id())
    {
      check(cx, id, path.span);
    }
  }

  fn check_path(&mut self, cx: &LateContext<'_>, path: &Path<'_>, site: HirId) {
    // An imported function can be used many times. Report its import once,
    // and check fully qualified paths independently at their crate root.
    if !matches!(
      cx.tcx.hir_node(site),
      Node::Item(Item {
        kind: ItemKind::Use(..),
        ..
      })
    ) && let Some(id) = path
      .segments
      .iter()
      .find_map(|segment| segment.res.opt_def_id())
      && id.is_crate_root()
    {
      check(cx, id, path.span);
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
