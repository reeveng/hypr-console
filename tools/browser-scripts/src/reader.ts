import { match } from "effect/Boolean";
import { constant } from "effect/Function";
import { isNullish } from "effect/Predicate";

const TEXT_LIMIT = 16_000;
const BLOCKS = "h1, h2, h3, h4, p, li, blockquote, pre";
const NESTED = "p, li, blockquote, pre";
const IGNORED =
  "nav, aside, footer, form, button, script, style, noscript, [hidden], [aria-hidden=true]";
const FIRST = 0;
const BETWEEN = "\n\n";

function section({ block }: { block: HTMLElement }) {
  const readable =
    isNullish(block.closest(IGNORED)) &&
    block.getClientRects().length > FIRST &&
    isNullish(block.querySelector(NESTED));

  return match(readable, { onFalse: constant(""), onTrue: words.bind(globalThis, { block }) });
}

function rendered({ element }: { element: HTMLElement }) {
  // Only rendered text belongs in the article. textContent would expose hidden descendants.
  // oxlint-disable-next-line unicorn/prefer-dom-node-text-content
  return element.innerText.trim();
}

function words({ block }: { block: HTMLElement }) {
  return rendered({ element: block }).replaceAll(/\s+/gu, " ");
}

function fallback({ root }: { root: HTMLElement }) {
  return rendered({ element: root }).slice(FIRST, TEXT_LIMIT);
}

function extract({ root }: { root: HTMLElement }) {
  const sections: string[] = [];
  let remaining = TEXT_LIMIT;
  const blocks = root.querySelectorAll<HTMLElement>(BLOCKS).values();

  for (let block = blocks.next(); block.done !== true && remaining > FIRST; block = blocks.next()) {
    const text = section({ block: block.value });

    for (const content of match(Boolean(text), {
      onFalse: constant([]),
      onTrue: constant([text]),
    })) {
      sections.push(content.slice(FIRST, remaining));
      remaining -= content.length + BETWEEN.length;
    }
  }

  return match(sections.length === FIRST && root !== document.body, {
    onFalse: sections.join.bind(sections, BETWEEN),
    onTrue: fallback.bind(globalThis, { root }),
  });
}

export function read() {
  try {
    const root =
      document.querySelector<HTMLElement>('main article, [role="main"] article') ??
      document.querySelector<HTMLElement>('article, main, [role="main"]') ??
      document.body;

    return extract({ root });
  } catch {
    return "";
  }
}
