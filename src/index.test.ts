import { expect, test } from "vitest";
import css from "./index.css?raw";

function colourNames(selector: string) {
  const block = css.slice(css.indexOf(`${selector} {`)).split("}")[0] ?? "";
  return (block.match(/--[\w-]+(?=:)/g) ?? []).sort();
}

test("dark mode sets every colour that light mode sets", () => {
  const light = colourNames(":root");
  expect(light).toContain("--ink");
  expect(colourNames(':root[data-theme="dark"]')).toEqual(light);
});
