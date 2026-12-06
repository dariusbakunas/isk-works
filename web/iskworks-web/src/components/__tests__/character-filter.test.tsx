import { expect, test } from "vitest";

import { hiddenCharacterIds, shownCharacterIds } from "../character-filter";

const ROSTER = [
  { connectionId: "a", characterName: "Alix Morgan" },
  { connectionId: "b", characterName: "Bryn Vale" },
  { connectionId: "c", characterName: "Cara Lind" },
];

test("no hidden characters is the empty, everyone selection", () => {
  expect(shownCharacterIds(ROSTER, new Set())).toEqual([]);
  expect(hiddenCharacterIds(ROSTER, [])).toEqual([]);
});

test("converts between hidden and selected characters", () => {
  expect(shownCharacterIds(ROSTER, new Set(["b"]))).toEqual(["a", "c"]);
  expect(hiddenCharacterIds(ROSTER, ["a", "c"])).toEqual(["b"]);
});

test("ignores hidden ids that are no longer in the roster", () => {
  expect(shownCharacterIds(ROSTER, new Set(["gone"]))).toEqual([]);
});
