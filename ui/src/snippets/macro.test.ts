import { describe, expect, it } from "vitest";
import { asks, fill } from "./model";
import { fillSteps, isMacro, plainText, Recorder, replay, steps, waitLine, type Io } from "./macro";

describe("recording a macro", () => {
  it("keeps typed lines and turns an unechoed line into {{password}}", () => {
    let screen = "";
    const r = new Recorder(() => screen);
    screen = "$ ssh deploy@db";
    r.feed("ssh deploy@db\r");
    r.wait("password:");
    screen = "deploy@db's password: ";
    r.feed("hunter2\r");
    screen = "db$ uptime";
    r.feed("upx\x7fti");
    r.feed("me\r");
    expect(r.body()).toBe("ssh deploy@db\n{{wait:password:}}\n{{password}}\nuptime");
  });

  it("never judges a line edited with arrows a password, and escapes typed braces", () => {
    const r = new Recorder(() => "$ ");
    r.feed("\x1b[A\r");
    r.feed("");
    const s = new Recorder(() => "$ awk '{{print}}'");
    s.feed("awk '{{print}}'\r");
    expect(r.body()).toBe("\x1b[A");
    expect(s.body()).toBe("awk '{{{{print}}'");
  });
});

describe("replaying a macro", () => {
  it("asks for the password, then types each line, waiting where told", async () => {
    const body = "ssh {{profile.host}}\n{{wait:password:}}\n{{password}}\n{{wait:$ }}\nuptime";
    expect(isMacro(body)).toBe(true);
    expect(asks(body, { "profile.host": "db" }).map((a) => a.name)).toEqual(["password"]);
    const list = fillSteps(steps(body), (t) => fill(t, { password: "s3cret" }, { "profile.host": "db" }));
    const log: string[] = [];
    const io: Io = { send: (l) => log.push(`send ${l}`), waitFor: async (t) => (log.push(`wait ${t}`), true), stopped: () => false };
    await replay(list, io);
    expect(log).toEqual(["send ssh db", "wait password:", "send s3cret", "wait $ ", "send uptime"]);
  });

  it("stops with an error when the text never shows, and when stopped", async () => {
    const sent: string[] = [];
    const io: Io = { send: (l) => sent.push(l), waitFor: async () => false, stopped: () => false };
    await expect(replay(steps("a\n{{wait:ready}}\nb"), io, 2000)).rejects.toThrow("“ready” did not appear within 2 s");
    expect(sent).toEqual(["a"]);
    let n = 0;
    await replay(steps("a\nb\nc"), { ...io, send: () => n++, stopped: () => n >= 2 });
    expect(n).toBe(2);
  });

  it("waits match output as shown, and a wait line cannot be broken by its text", () => {
    expect(plainText("\x1b[1mdeploy\x1b[0m@db's \x1b]0;t\x07password: ")).toBe("deploy@db's password: ");
    expect(steps(waitLine("a}}b\nc"))).toEqual([{ wait: "a} }b c" }]);
    expect(isMacro("echo {{wait}}")).toBe(false);
  });
});

describe("macro safety", () => {
  it("a filled value cannot add a line or a control key", () => {
    const body = "echo {{msg}}\n{{wait:$ }}\nls";
    const f = (answers: Record<string, string>) => fillSteps(steps(body), (t) => fill(t, answers, {}));
    expect(f({ msg: "hi" })[0]).toEqual({ send: "echo hi" });
    expect(() => f({ msg: "hi\nrm -rf ~" })).toThrow("line break");
    expect(() => f({ msg: "x\x03" })).toThrow("control key");
    // Keys recorded into the body itself (arrows) are still typed.
    expect(fillSteps(steps("\x1b[A"), (t) => t)).toEqual([{ send: "\x1b[A" }]);
    expect(() => fillSteps(steps("\x1b[A {{x}}"), (t) => t.replace("{{x}}", "\x1b[B"))).toThrow("control key");
  });

  it("fails closed: an unechoed line with editing keys, and an unfinished one, become {{password}}", () => {
    const r = new Recorder(() => "Password: ");
    r.feed("hun\x1b[Dter2\r");
    r.feed("wrong\x15");
    r.feed("left over");
    expect(r.body()).toBe("{{password}}\n{{password}}");
    const w = new Recorder(() => "$ ls -la");
    w.feed("rm stuff\x17\x17ls -la\r");
    w.feed("oops\x03");
    expect(w.body()).toBe("ls -la");
  });
});
