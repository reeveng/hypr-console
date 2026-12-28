import { ensure } from "./decision.ts";
import { match } from "effect/Boolean";
import { constant } from "effect/Function";
import { clean } from "./links.ts";
import { signatures, trackers } from "./policy.ts";

function check({ input, expected = input }: { input: string; expected?: string }) {
  const actual = clean({ href: input });

  ensure({
    condition: actual === expected,
    message: `Cleaning ${input} gave ${actual}, expected ${expected}`,
  });
  ensure({
    condition: clean({ href: actual }) === actual,
    message: `Cleaning ${input} twice changed the result`,
  });
}

for (const key of trackers) {
  check({ expected: "/", input: `/?${key}=value` });
  check({ expected: "/?q=1&q=2#end", input: `/?q=1&${key.toUpperCase()}&q=2#end` });
}

for (const key of signatures) {
  check({ input: `/path?fbclid=1&${key.toUpperCase()}=required&utm_medium=email` });
}

check({ input: "/?utm_campaign=x&%73ig=required" });
check({
  expected: "/?q=a+b&q=%2f&#?gclid=4",
  input: "/?q=a+b&u%74m_source=x&q=%2f&&msclkid=3#?gclid=4",
});
check({ expected: "/?%ff=x&broken=%&bad%=3", input: "/?%ff=x&broken=%&gclid=y&bad%=3" });
check({ expected: "/#top", input: "/?fbclid=1&gclid=2#top" });
check({ expected: "/?&", input: "/?&utm_source=1&" });
check({ input: "/?next=utm_source&gclid_extra=2#?utm_campaign=x" });
check({ input: "/?next=https%3A%2F%2Fexample.org%2F%3Fgclid%3D1" });
check({ input: "/path#fragment?utm_source=x" });
check({ input: "/path?" });
const id = "Abcd-1234_X";
const watch = `https://www.youtube.com/watch?v=${id}`;

check({ expected: `${watch}&feature=shared`, input: watch });
check({ input: `${watch}&feature=shared` });
check({
  expected: `${watch}&t=3&list=p%2fQ&feature=shared#time`,
  input: `${watch}&feature=feed&t=3&si=a&feature=other&list=p%2fQ#time`,
});
check({
  expected: `${watch}&feature=shared`,
  input: `${watch}&%73i=a&u%74m_source=x&%66eature=feed`,
});
check({ input: `${watch}&si=a&sig=keep` });

for (const base of [
  `https://youtu.be/${id}`,
  `https://youtube.com/shorts/${id}`,
  `https://m.youtube.com/live/${id}`,
  `https://www.youtube-nocookie.com/embed/${id}`,
  `https://WWW.YOUTUBE.COM.:443/v/${id}`,
]) {
  check({ expected: `${base}?feature=shared#top`, input: `${base}#top` });
  check({ expected: `${base}?t=5&feature=shared`, input: `${base}?si=tracking&t=5` });
  check({ expected: `${base}?feature=shared`, input: `${base}?` });
}

for (const other of [
  "https://youtube.com/watch?v=",
  "https://youtube.com/playlist?list=a",
  "https://youtube.com/watch?list=b",
  "https://youtube.com/embed/videoseries?list=x",
  "https://youtube.com/embed/live_stream?channel=b",
  "https://youtube.com/shorts",
  "https://youtube.com/shorts/one/more",
  "https://youtu.be/",
  "https://youtu.be/robots.txt",
  "https://youtube.com.example.org/watch?v=abc",
  "https://notyoutube.com/watch?v=abc",
  "https://www.youtube.com@example.org/watch?v=a",
  `https://example.org/?next=${watch}`,
]) {
  const separator = match(other.includes("?"), { onFalse: constant("?"), onTrue: constant("&") });

  check({ input: `${other}${separator}si=keep&feature=original` });
}
