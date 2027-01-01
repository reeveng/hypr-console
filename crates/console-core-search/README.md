# Plain text search

Use `console_core_search::Search` when a caller needs to ask for results by
text. The implementation chooses its output and error types. An app can use
domain values directly, without formatting rows or starting a worker.

```rust
use console_core_search::{Catalogue, Search, Term};

let mut catalogue = Catalogue::default();
let Ok(title) = Term::new("Power & Sleep");
let Ok(alias) = Term::new("Restart");
let Ok(()) = catalogue.add("power", [title, alias]);

let Ok(hits) = catalogue.search("rest");
assert_eq!(hits, ["power"]);
```

- For a small collection, add one item with all its names to `Catalogue`.
  It lowercases each name once and returns each matching item once. An
  exact match beats a prefix, which beats a substring. Ties keep insertion
  order. An empty query matches every item with a name.
- To filter without reordering or cloning items, use `Catalogue::matching`.
  [Books](../console-application-books-library/src/lib.rs) prepares the
  titles when the shelf loads and keeps its alphabetical order as you type.
- For a stream of names, prepare one `Query` and call `matches_text` as
  each name arrives. [Files](../console-application-files/src/looking.rs)
  skips empty input and searches beneath the current folder. Files and
  the launcher share a bounded breadth-first
  [folder queue](../console-operating-system-directory-listing/src/queue.rs). Each
  caller controls the roots, visibility rules, read effects and limits.
- To prioritize fields, pass them to `Query::first_field` in order.
  [Music](../console-application-music/src/looking.rs) takes the better
  match of title and filename before considering artist and other tags.
  Within a field, `word_rank` prefers a whole string, then a prefix, then
  a match after a non-alphanumeric character, then any other substring.
  An empty query has no word rank.
- For an existing index, keep its storage and use `Query::rank` on prepared
  `Term` values. [File search](../console-application-device-launcher/src/search/paths.rs)
  keeps separate bounded heaps for files and folders.
- For launcher integration, also implement
  [`Provider`](../console-device-launcher-search/src/lib.rs). Declare sections,
  services and a worker name. Supply a revision for changing data and
  return the revision actually searched with the entries. Register the
  provider in [`ProviderId`](../console-application-device-launcher/src/search.rs) and its
  `ALL` list. A fallible provider maps its error to the launcher's
  `SearchFault`. [Settings](../console-application-settings/src/search.rs)
  shows how to turn typed matches into commands without running them.
  The default stream runs one search on demand. A larger provider overrides
  `stream` and declares a finite `PULLS` budget. Yield `Batch::Preview` with
  the current ranked sections, `Batch::Checkpoint` when nothing changed
  and `Batch::Finished` once. The launcher can stop between pulls.
- For an incremental walk with immediate effect replies, adapt the
  pending transition with [`stream::Machine`](../console-core-effect-stream/src/machine.rs).
  [Files](../console-application-files/src/looking.rs) projects only the
  newly found rows after each batch, then transfers the final state.

## Query behavior

Treat user input as literal text. A colon, a dash or a quote can be part
of a filename. Settings owns its extra rules for spaces, hyphens and
the word “settings”. Keep those rules local and apply them to both terms
and input. If advanced syntax becomes useful, give it an explicit entry
point. [PostgreSQL's query constructors](https://www.postgresql.org/docs/current/textsearch-controls.html)
show how callers can opt into a different interpretation of user input.

## Choosing an index

[GNOME search providers](https://developer.gnome.org/documentation/tutorials/search-provider.html)
support refining a previous search as the user types. Only reuse candidates
when the revision is unchanged and the retained set covers all possible
matches. A search for “map” can miss “roadmap” if it only searches the
first 12 results for “ma”. Keep complete candidates or query the index again.

[Application search](../console-device-applications/src/narrow.rs) uses a rare byte
pair to narrow candidates, then verifies each full name. It preserves usage
order inside its prefix and substring groups. Keep that ordering policy
with applications.

[SQLite FTS5](https://www.sqlite.org/fts5.html) supports dedicated prefix
indexes and a trigram tokenizer for substring matching. Short searches still
need attention. [PostgreSQL's trigram documentation](https://www.postgresql.org/docs/current/pgtrgm.html)
describes the full scan needed for patterns with no usable trigrams.
Before adding an index, compare one- and two-character queries, common
prefixes, rare substrings, memory use and update costs on the target device.
