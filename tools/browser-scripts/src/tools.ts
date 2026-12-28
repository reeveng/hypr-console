import { match } from "effect/Boolean";
import { constant, constNull, constUndefined, constTrue, untupled } from "effect/Function";
import { value, when, exhaustive } from "effect/Match";
import { isUnknown, isNullish, isNotNullish, isFunction } from "effect/Predicate";
import { match as matchOption, liftPredicate, getOrUndefined, none } from "effect/Option";
import { perform, withInput } from "./decision.ts";
import { read } from "./reader.ts";

import { page, publish, type Zoom, type Page } from "./host.ts";

const LIMIT = 16_000;
const FIRST = 0;
const NORMAL = 100;
const ACTION = 0;
const INPUT = 1;

type Field = HTMLInputElement | HTMLTextAreaElement;

function field(node: Element | null): node is Field {
  return node instanceof HTMLInputElement || node instanceof HTMLTextAreaElement;
}

function selected() {
  const active = document.activeElement;

  return matchOption(liftPredicate(active, field), {
    onNone: pageSelection,
    onSome: withInput({ key: "active", run: fieldSelection }),
  });
}

function fieldSelection({ active }: { active: Field }) {
  const { selectionStart: start, selectionEnd: end } = active;

  return match(active.type === "password", {
    onFalse: rangeText.bind(globalThis, { active, end, start }),
    onTrue: constant(""),
  });
}

function rangeText({
  active,
  start,
  end,
}: {
  active: Field;
  start: number | null;
  end: number | null;
}) {
  return match(isNotNullish(start) && isNotNullish(end), {
    onFalse: pageSelection,
    onTrue: fieldText.bind(globalThis, { active, end: end!, start: start! }),
  });
}

function fieldText({ active, start, end }: { active: Field; start: number; end: number }) {
  return active.value.slice(start, Math.min(end, start + LIMIT));
}

function pageSelection() {
  return String(globalThis.getSelection() ?? "").slice(FIRST, LIMIT);
}

function zoom({ percent }: { percent: number }) {
  const { style } = document.documentElement;

  const run = match(percent === NORMAL, {
    onFalse: constant(setZoom.bind(globalThis, { percent, style })),
    onTrue: constant(resetZoom.bind(globalThis, { style })),
  });

  perform({ condition: Number.isFinite(percent), run });
}

function resetZoom({ style }: { style: CSSStyleDeclaration }) {
  const previous = page.consolePageZoom;

  perform({
    condition: Boolean(previous),
    run: restoreZoom.bind(globalThis, { previous: previous!, style }),
  });
}

function restoreZoom({ previous, style }: { previous: Zoom; style: CSSStyleDeclaration }) {
  style.setProperty("zoom", previous.value, previous.priority);
  publish({ consolePageZoom: getOrUndefined(none<Zoom>()) });
}

function setZoom({ style, percent }: { style: CSSStyleDeclaration; percent: number }) {
  const previous = page.consolePageZoom ?? {
    priority: style.getPropertyPriority("zoom"),
    value: style.getPropertyValue("zoom"),
  };

  publish({ consolePageZoom: previous });
  style.setProperty("zoom", `${percent}%`, "important");
}

type Direction = "previous" | "find";
type Search = { direction: Direction; query: string };
type Candidates = { first: Range | null; next: Range | null };

function search({ query, direction }: Search) {
  const native = page.find;

  return match(isFunction(native), {
    onFalse: searchText.bind(globalThis, { direction, query }),
    onTrue: findNative.bind(globalThis, { direction, native: native!, query }),
  });
}

function findNative({ query, direction, native }: Search & { native: NonNullable<Page["find"]> }) {
  return native.call(page, query, false, direction === "previous", true);
}

function searchText({ query, direction }: Search) {
  const selection = globalThis.getSelection();

  return match(Boolean(document.body) && Boolean(selection) && Boolean(query), {
    onFalse: constant(false),
    onTrue: scan.bind(globalThis, { direction, query, selection: selection! }),
  });
}

function scan({ selection, query, direction }: Search & { selection: Selection }) {
  const cursor = match(selection.rangeCount > FIRST, {
    onFalse: constNull,
    onTrue: selection.getRangeAt.bind(selection, FIRST),
  });
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const needle = query.replaceAll(/[.*+?^${}()|[\]\\]/gu, String.raw`\$&`);
  const pattern = new RegExp(needle, "giu");
  let found: Candidates = { first: constNull(), next: constNull() };

  for (
    let node = walker.nextNode();
    node;
    node = match(direction === "find" && Boolean(found.next), {
      onFalse: walker.nextNode.bind(walker),
      onTrue: constNull,
    })
  ) {
    const text = visibleText({ node });

    const matches = text.matchAll(pattern);
    let scanning = true;

    for (let step = matches.next(); step.done !== true && scanning; step = matches.next()) {
      const occurrence = step.value;
      const range = document.createRange();

      range.setStart(node, occurrence.index);
      range.setEnd(node, occurrence.index + occurrence[FIRST].length);
      found = candidate({ cursor, direction, found, range });
      scanning = direction === "previous" || !found.next;
    }
  }

  const target = found.next ?? found.first;

  return match(Boolean(target), {
    onFalse: constant(false),
    onTrue: highlight.bind(globalThis, { selection, target: target! }),
  });
}

function visibleText({ node }: { node: Node }) {
  const element = node.parentElement;
  const visible =
    element &&
    !element.closest("script, style, noscript, textarea, [hidden]") &&
    element.getClientRects().length > FIRST;

  return match(Boolean(visible), { onFalse: constant(""), onTrue: constant(node.nodeValue ?? "") });
}

function candidate({
  cursor,
  direction,
  found,
  range,
}: {
  cursor: Range | null;
  direction: Direction;
  found: Candidates;
  range: Range;
}): Candidates {
  const previous = direction === "previous";
  const after = !cursor || range.compareBoundaryPoints(Range.END_TO_START, cursor) >= FIRST;
  const before = !cursor || range.compareBoundaryPoints(Range.START_TO_END, cursor) <= FIRST;

  return {
    first: match(previous || !found.first, {
      onFalse: constant(found.first),
      onTrue: constant(range),
    }),
    next: match((previous && before) || (!previous && after && !found.next), {
      onFalse: constant(found.next),
      onTrue: constant(range),
    }),
  };
}

function highlight({ selection, target }: { selection: Selection; target: Range }) {
  const active = document.activeElement;

  perform({ condition: field(active), run: HTMLElement.prototype.blur.bind(active) });
  selection.removeAllRanges();
  selection.addRange(target);
  const parent = target.startContainer.parentElement;

  perform({
    condition: !isNullish(parent),
    run: scrollParent.bind(globalThis, { element: parent! }),
  });

  return constTrue();
}

function scrollParent({ element }: { element: Element }) {
  element.scrollIntoView({ block: "nearest" });
}

type Arguments = [action: string, input: string];

function command({ [ACTION]: action, [INPUT]: input }: Arguments) {
  try {
    const percent = Number(input);

    return value(action).pipe(
      when("article", read),
      when("selection", selected),
      when("stop", globalThis.stop.bind(globalThis)),
      when("zoom", zoom.bind(globalThis, { percent })),
      when("find", search.bind(globalThis, { direction: "find", query: input })),
      when("previous", search.bind(globalThis, { direction: "previous", query: input })),
      when(isUnknown, constUndefined),
      exhaustive,
    );
  } catch {
    return match(action === "find" || action === "previous", {
      onFalse: constant(""),
      onTrue: constant(false),
    });
  }
}

const run = untupled(command);

export const result = run("__CONSOLE_ACTION__", "__CONSOLE_INPUT__");
