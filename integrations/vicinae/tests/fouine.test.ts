import { expect, mock, test } from "bun:test";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const dir = mkdtempSync(join(tmpdir(), "fouine-"));
const program = join(dir, "fouine");
mock.module("@vicinae/api", () => ({ getPreferenceValues: () => ({ program }) }));
const { clock, open, parts, plain, preview, search } = await import("../src/fouine");

const script = (body: string) => {
  writeFileSync(program, `#!/bin/sh\n${body}\n`);
  chmodSync(program, 0o755);
};
const never = new AbortController().signal;

test("un extrait se coupe à ses marques, sauf s'il en porte lui-même", () => {
  expect(parts("le **gaz** parfait").map((p) => p.found)).toEqual([false, true, false]);
  expect(plain("le **gaz**\n  parfait")).toBe("le gaz parfait");
  expect(parts("2**3")).toEqual([{ text: "2**3", found: false }]);
});

test("un document n'écrit pas de Markdown", () => {
  const h = { doc_id: 1, page: 1, snippet: "**gaz** ![x](http://a.b/c.png)" };
  expect(preview(h)).toBe("**gaz** \\!\\[x\\]\\(http\\:\\/\\/a\\.b\\/c\\.png\\)");
  expect(preview(h, "# Le gaz <img src=x>\ngazeux")).toBe("\\# Le **gaz** &lt;img src\\=x\\>  \ngazeux");
});

test("la requête passe telle quelle, l'erreur se lit", async () => {
  script(`printf '%s\\n' "$@" > "${dir}/args"; echo '{"hits":[]}'`);
  await search("-type:pdf $(id) 'x", never);
  expect((await Bun.file(`${dir}/args`).text()).split("\n").slice(-3)).toEqual(["--", "-type:pdf $(id) 'x", ""]);
  script("echo 'fouine: rien ici' >&2; exit 3");
  expect(search("x", never)).rejects.toThrow("rien ici");
  expect(open(4, ["--page", "2"])).rejects.toThrow("rien ici");
  rmSync(dir, { recursive: true });
  expect(clock(3725)).toBe("1:02:05");
});
