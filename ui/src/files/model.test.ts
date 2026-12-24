import { describe, expect, it } from "vitest";
import { breadcrumbs, folderHint, formatMode, formatSize, FOLLOW_LINES, joinPath, parentPath, parseOctal, sortEntries, typeahead, visible, type Entry } from "./model";

const e = (name: string, kind: Entry["kind"] = "file", size = 0, modified: number | null = null): Entry => ({ name, kind, size, modified, mode: null, target: null });

describe("file panel model", () => {
  it("puts folders first, then sorts by the chosen column", () => {
    const list = [e("b.txt", "file", 10), e("zdir", "dir"), e("A.txt", "file", 30), e("adir", "dir"), e("c.txt", "file", 20)];
    expect(sortEntries(list, "name", "asc").map((x) => x.name)).toEqual(["adir", "zdir", "A.txt", "b.txt", "c.txt"]);
    expect(sortEntries(list, "name", "desc").map((x) => x.name)).toEqual(["zdir", "adir", "c.txt", "b.txt", "A.txt"]);
    expect(sortEntries(list, "size", "desc").map((x) => x.name)).toEqual(["adir", "zdir", "A.txt", "c.txt", "b.txt"]);
    // Numbers in names sort as numbers.
    expect(sortEntries([e("f10"), e("f9"), e("f1")], "name", "asc").map((x) => x.name)).toEqual(["f1", "f9", "f10"]);
  });

  it("hides dot files unless asked", () => {
    const list = [e(".bashrc"), e("notes"), e(".ssh", "dir")];
    expect(visible(list, false).map((x) => x.name)).toEqual(["notes"]);
    expect(visible(list, true)).toHaveLength(3);
  });

  it("walks paths without ever producing an empty or relative one", () => {
    expect(parentPath("/home/alice/")).toBe("/home");
    expect(parentPath("/home")).toBe("/");
    expect(parentPath("/")).toBe("/");
    expect(joinPath("/", "etc")).toBe("/etc");
    expect(joinPath("/home/a", "-rf")).toBe("/home/a/-rf");
    expect(breadcrumbs("/var/log/nginx")).toEqual([
      { name: "/", path: "/" },
      { name: "var", path: "/var" },
      { name: "log", path: "/var/log" },
      { name: "nginx", path: "/var/log/nginx" },
    ]);
  });

  it("shows sizes and permissions the way ls does", () => {
    expect(formatSize(0)).toBe("0 B");
    expect(formatSize(1536)).toBe("1.5 KB");
    expect(formatSize(10 * 1024 ** 3)).toBe("10 GB");
    expect(formatMode(0o755, "dir")).toBe("drwxr-xr-x");
    expect(formatMode(0o4755, "file")).toBe("-rwsr-xr-x");
    expect(formatMode(0o640, "link")).toBe("lrw-r-----");
    expect(formatMode(null, "file")).toBe("");
    expect(parseOctal("644")).toBe(0o644);
    expect(parseOctal("0755")).toBe(0o755);
    expect(parseOctal("4755")).toBe(0o4755);
    for (const bad of ["", "8", "77777", "rwx", "-1", "6 4 4"]) expect(parseOctal(bad)).toBeNull();
  });

  it("selects by typed prefix, cycling from the current row", () => {
    const names = ["alpha", "beta", "bravo", "charlie"].map((n) => e(n));
    expect(typeahead(names, "b", 0)).toBe(1);
    expect(typeahead(names, "b", 1)).toBe(2);
    expect(typeahead(names, "br", 1)).toBe(2);
    expect(typeahead(names, "B", 3)).toBe(1);
    expect(typeahead(names, "x", 0)).toBe(-1);
  });

  it("takes a folder from OSC 7 only when it is a plain absolute path", () => {
    expect(folderHint("/home/alice/src")).toBe("/home/alice/src");
    expect(folderHint("/home/alice/src/")).toBe("/home/alice/src");
    for (const bad of [null, "", "relative/path", "C:/Users/x", "/a\u0000b", "/a\nb", "/x" + "y".repeat(5000), "\u001b]0;pwned"]) expect(folderHint(bad as string | null)).toBeNull();
  });

  it("offers one line per shell that installs the hook and keeps itself out of history", () => {
    for (const line of Object.values(FOLLOW_LINES)) {
      expect(line.startsWith(" ")).toBe(true);
      expect(line).not.toContain("\n");
      expect(line).toContain("\\e]7;file://");
    }
    expect(FOLLOW_LINES.bash).toContain('history -d "$__t"');
    expect(FOLLOW_LINES.zsh).toContain("precmd_functions+=(__terminax_osc7)");
  });
});
