import { describe, expect, it } from "vitest";
import { asks, fill, movePinned, offered, parse, type Snippet } from "./model";

const ctx = { "profile.host": "web-1.example.net", "profile.user": "deploy", "profile.port": "22", "profile.name": "web-1", cwd: "/srv/app" };

describe("Snippet variables", () => {
  it("splits text and variables, with defaults", () => {
    expect(parse("tail -n {{lines:50}} {{file}}")).toEqual([
      { text: "tail -n " },
      { name: "lines", default: "50" },
      { text: " " },
      { name: "file", default: null },
    ]);
  });

  it("asks only for what the Pane cannot fill, once each, in order", () => {
    expect(asks("scp {{file}} {{profile.user}}@{{profile.host}}:{{dest:/tmp}} && ls {{file}}", { "profile.user": "deploy", "profile.host": "web-1" })).toEqual([
      { name: "file", default: null },
      { name: "dest", default: "/tmp" },
    ]);
  });

  it("fills from the Pane and from answers", () => {
    expect(fill("cd {{cwd}} && ssh {{profile.user}}@{{profile.host}} -p {{profile.port}} {{cmd:uptime}}", {}, ctx)).toBe(
      "cd /srv/app && ssh deploy@web-1.example.net -p 22 uptime",
    );
    expect(fill("echo {{x}}", { x: "hi" }, ctx)).toBe("echo hi");
  });

  it("writes a literal {{ as {{{{, and leaves malformed braces as text", () => {
    expect(fill("echo {{{{x}}", {}, ctx)).toBe("echo {{x}}");
    expect(fill("awk '{print $1}' {{ broken", {}, ctx)).toBe("awk '{print $1}' {{ broken");
    expect(fill("a {{bad name}} b", {}, ctx)).toBe("a {{bad name}} b");
    expect(parse("{{}}")).toEqual([{ text: "{{}}" }]);
  });

  it("never fills a secret: unknown profile fields are asked like any other name", () => {
    expect(asks("{{profile.password}}")).toEqual([{ name: "profile.password", default: null }]);
    expect(fill("{{profile.password}}", {}, ctx)).toBe("");
  });

  it("a default can hold colons", () => {
    expect(parse("{{url:http://x:8080}}")).toEqual([{ name: "url", default: "http://x:8080" }]);
  });
});

describe("offered", () => {
  const sn = (id: string, profiles: string[]): Snippet => ({ id, name: id, body: "x", tags: [], profiles, run: false, pinned: false });
  it("global ones everywhere, scoped ones only for their Profiles", () => {
    const all = [sn("g", []), sn("p1", ["web"]), sn("p2", ["db"])];
    expect(offered(all, "web").map((s) => s.id)).toEqual(["g", "p1"]);
    expect(offered(all, null).map((s) => s.id)).toEqual(["g"]);
  });
});

describe("Pane values are not trusted blindly", () => {
  it("a cwd or host holding shell syntax is asked for, shown pre-filled, never typed by itself", () => {
    for (const bad of ["/tmp; rm -rf ~", "/x$(id)", "/x`id`", "/a\nb", "/a b"]) {
      const c = { ...ctx, cwd: bad };
      expect(asks("cd {{cwd}}", c)).toEqual([{ name: "cwd", default: bad }]);
      expect(() => fill("cd {{cwd}}", {}, c)).toThrow();
      expect(fill("cd {{cwd}}", { cwd: "/srv" }, c)).toBe("cd /srv");
    }
    expect(asks("ssh {{profile.host}}", { ...ctx, "profile.host": "h;reboot" })).toEqual([{ name: "profile.host", default: "h;reboot" }]);
  });
  it("plain values fill silently", () => {
    expect(asks("cd {{cwd}} && ls ~/x-1_2.txt", ctx)).toEqual([]);
  });

  it("a Pane value the Pane does not have is asked for, never typed as nothing", () => {
    expect(asks("cd {{cwd}} && rm -rf *", {})).toEqual([{ name: "cwd", default: null }]);
    expect(asks("ssh {{profile.host:localhost}}", {})).toEqual([]);
    expect(() => fill("cd {{cwd}} && rm -rf *", {}, {})).toThrow();
  });
});

describe("movePinned", () => {
  const sn = (id: string, pinned = true): Snippet => ({ id, name: id, body: "x", tags: [], profiles: [], run: false, pinned });
  it("moves among the shown buttons, keeping unpinned ones where they were", () => {
    const list = [sn("a"), sn("hidden", false), sn("b"), sn("c")];
    const shown = list.filter((s) => s.pinned);
    expect(movePinned(list, shown, "a", 1).map((s) => s.id)).toEqual(["hidden", "b", "a", "c"]);
    expect(movePinned(list, shown, "c", -2).map((s) => s.id)).toEqual(["c", "a", "hidden", "b"]);
    expect(movePinned(list, shown, "a", -1)).toBe(list);
  });
});
