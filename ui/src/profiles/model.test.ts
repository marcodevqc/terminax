import { describe, expect, it } from "vitest";
import { address, defaultDesktop, serialPortOk, blank, buildTree, defaultSerial, forwardError, forwardText, fromForm, jumpCandidates, loginRows, moveLogin, moveToFolder, OWN_TOR, parseQuick, routeChoice, routeLabel, sessionRoute, toggleLogin, validate, withProtocol, bulkApply, groupLogins, MIXED, shared, type Forward, type Profile, type SharedLogin } from "./model";

const form = (over: Partial<ReturnType<typeof blank>> = {}) => ({ ...blank(), host: "prod.example.com", ...over });

const p = (id: string, name: string, folder = "", tags: string[] = []): Profile => ({
  id, name, protocol: "ssh", host: `${name}.example.com`, port: 22, user: "deploy", logins: ["password"], key: null, jump: null, folder, tags, color: null,
});

describe("Profile validation", () => {
  it("accepts a host with the default port", () => {
    expect(validate(form())).toEqual({});
  });

  it("a Session log needs a full folder path, and FTP Profiles have none", () => {
    expect(validate(form({ log: { folder: "", raw: false, stamps: false } })).log).toBeDefined();
    expect(validate(form({ log: { folder: "logs", raw: false, stamps: false } })).log).toBeDefined();
    expect(validate(form({ log: { folder: "/var/log/me", raw: false, stamps: false } })).log).toBeUndefined();
    expect(validate(form({ log: { folder: "C:\\Logs", raw: true, stamps: false } })).log).toBeUndefined();
    expect(withProtocol(form({ log: { folder: "/l", raw: false, stamps: false } }), "ftp").log).toBeNull();
  });

  it("requires a host without spaces or a leading dash", () => {
    expect(validate(form({ host: "  " })).host).toBeDefined();
    expect(validate(form({ host: "a b" })).host).toBeDefined();
    expect(validate(form({ host: "-oProxyCommand=x" })).host).toBeDefined();
  });

  it("keeps the port within 1 to 65535", () => {
    for (const port of ["0", "65536", "", "22a", "-1", "2.5"]) expect(validate(form({ port })).port, port).toBeDefined();
    for (const port of ["1", "22", "65535"]) expect(validate(form({ port })).port, port).toBeUndefined();
  });

  it("rejects spaces in the user name and too many tags", () => {
    expect(validate(form({ user: "a b" })).user).toBeDefined();
    expect(validate(form({ tags: Array.from({ length: 33 }, (_, i) => `t${i}`).join(",") })).tags).toBeDefined();
  });

  it("names a Profile after its host when the name is empty, and trims", () => {
    const out = fromForm(form({ host: " db1 ", port: " 2222 ", tags: "a, b,, a" }));
    expect(out).toMatchObject({ name: "db1", host: "db1", port: 2222, tags: ["a", "b"] });
  });
});

describe("folders", () => {
  const all = [p("1", "web", "Work"), p("2", "db", "Work", ["sql"]), p("3", "nas", "Home"), p("4", "pi")];

  it("groups by folder, sorted, with loose Profiles apart", () => {
    const t = buildTree(all, "", null);
    expect(t.folders.map((f) => [f.name, f.profiles.map((x) => x.name)])).toEqual([["Home", ["nas"]], ["Work", ["db", "web"]]]);
    expect(t.loose.map((x) => x.name)).toEqual(["pi"]);
  });

  it("moving a Profile changes its folder and drops a folder left empty", () => {
    const moved = all.map((x) => (x.id === "3" ? moveToFolder(x, " Work ") : x));
    const t = buildTree(moved, "", null);
    expect(t.folders.map((f) => f.name)).toEqual(["Work"]);
    expect(t.folders[0]!.profiles.map((x) => x.name)).toEqual(["db", "nas", "web"]);
    expect(buildTree([moveToFolder(all[0]!, "")], "", null).loose).toHaveLength(1);
  });

  it("filters by every word and by tag", () => {
    expect(buildTree(all, "work db", null).folders[0]!.profiles.map((x) => x.id)).toEqual(["2"]);
    expect(buildTree(all, "", "sql").folders[0]!.profiles.map((x) => x.id)).toEqual(["2"]);
    expect(buildTree(all, "nothing", null)).toEqual({ folders: [], loose: [] });
  });

  it("filters 500 Profiles in 40 folders well under a frame", () => {
    const many = Array.from({ length: 500 }, (_, i) => p(String(i), `host-${i}`, `folder-${i % 40}`, [`t${i % 7}`]));
    const queries = ["h", "ho", "hos", "host", "host-", "host-4", "host-42"];
    const pass = () => {
      const t0 = performance.now();
      for (const q of queries) buildTree(many, q, null);
      return (performance.now() - t0) / queries.length;
    };
    pass(); // warm up: a cold JIT on a shared CI runner is not what users see
    // Best of three, under half a frame per keystroke.
    expect(Math.min(pass(), pass(), pass())).toBeLessThan(8);
  });
});

describe("login methods", () => {
  it("needs at least one, and a key for the key method", () => {
    expect(validate(form({ logins: [] })).logins).toBeDefined();
    expect(validate(form({ logins: ["key"], key: null })).key).toBeDefined();
    expect(validate(form({ logins: ["key"], key: "k1" })).key).toBeUndefined();
  });

  it("lists chosen methods first, in order, then the rest", () => {
    expect(loginRows(["agent", "password"]).map((r) => `${r.login}:${r.on}`)).toEqual(["agent:true", "password:true", "key:false", "keyboard-interactive:false"]);
  });

  it("toggles to the end and moves within bounds", () => {
    expect(toggleLogin(["password"], "agent")).toEqual(["password", "agent"]);
    expect(toggleLogin(["password", "agent"], "password")).toEqual(["agent"]);
    expect(moveLogin(["password", "agent"], "agent", -1)).toEqual(["agent", "password"]);
    expect(moveLogin(["password", "agent"], "password", -1)).toEqual(["password", "agent"]);
    expect(moveLogin(["password", "agent"], "key", 1)).toEqual(["password", "agent"]);
  });
});

describe("Jump Host choices", () => {
  it("leaves out the Profile itself and any whose chain comes back to it", () => {
    const all = [
      { ...p("a", "a"), jump: null },
      { ...p("b", "b"), jump: "a" },
      { ...p("c", "c"), jump: "b" },
      { ...p("d", "d"), jump: null },
      { ...p("e", "e"), jump: "e" },
    ];
    expect(jumpCandidates(all, "a").map((x) => x.id)).toEqual(["d", "e"]);
    expect(jumpCandidates(all, "c").map((x) => x.id)).toEqual(["a", "b", "d", "e"]);
  });
});

describe("Protocols", () => {
  it("moves the port with the protocol only while it was the default", () => {
    expect(withProtocol(form(), "ftps-implicit").port).toBe("990");
    expect(withProtocol(form({ port: "2222" }), "telnet").port).toBe("2222");
    expect(withProtocol(withProtocol(form(), "telnet"), "ssh").port).toBe("22");
  });

  it("keeps only what the protocol uses", () => {
    const ssh = form({ logins: ["key", "agent"], key: "k1", jump: "j", follow: "bash" });
    const telnet = withProtocol(ssh, "telnet");
    expect(telnet).toMatchObject({ logins: [], key: null, jump: null, follow: null });
    expect(validate(telnet)).toEqual({});
    expect(withProtocol(ssh, "ftp").logins).toEqual(["password"]);
    expect(withProtocol(form({ protocol: "ftp", logins: ["anonymous"] }), "ftps-explicit").logins).toEqual(["anonymous"]);
    expect(withProtocol(form({ protocol: "ftp", logins: ["anonymous"] }), "ssh").logins).toEqual(["password"]);
  });

  it("refuses logins the protocol cannot use", () => {
    expect(validate(form({ protocol: "ftp", logins: ["key"] })).logins).toBeTruthy();
    expect(validate(form({ logins: ["anonymous"] })).logins).toBeTruthy();
    expect(validate(form({ protocol: "ftp", logins: ["anonymous"] }))).toEqual({});
    expect(validate(form({ protocol: "ftp", logins: ["password"] })).user).toBeTruthy();
    expect(validate(form({ protocol: "ftp", logins: ["password"], user: "media" }))).toEqual({});
  });

  it("offers only SSH Profiles as Jump Hosts", () => {
    const all = [p("a", "a"), { ...p("t", "t"), protocol: "telnet" as const }];
    expect(jumpCandidates(all, "x").map((x) => x.id)).toEqual(["a"]);
  });
});

describe("routes", () => {
  const socks = { kind: "socks5" as const, host: "proxy.lan", port: 1080, user: "", ownTor: false };

  it("checks the proxy like the backend does", () => {
    expect(validate(form({ route: socks }))).toEqual({});
    expect(validate(form({ route: { ...socks, host: "a b" } })).proxyHost).toBeDefined();
    expect(validate(form({ route: { ...socks, port: 0 } })).proxyPort).toBeDefined();
    expect(validate(form({ route: { ...socks, user: "a b" } })).proxyUser).toBeDefined();
  });

  it("sends onion addresses through Tor only, and FTP never through the built-in client", () => {
    expect(validate(form({ host: "abc.onion" })).route).toBeDefined();
    expect(validate(form({ host: "abc.onion", route: { kind: "tor" } }))).toEqual({});
    expect(validate(form({ host: "abc.onion", route: OWN_TOR }))).toEqual({});
    expect(validate(withProtocol(form({ route: { kind: "tor" } }), "ftp")).route).toBeUndefined();
    expect(validate({ ...withProtocol(form(), "ftp"), route: { kind: "tor" } }).route).toBeDefined();
  });

  it("a Session goes the way the backend sends it", () => {
    const jump = { ...p("j", "bastion"), route: socks };
    const dest = { ...p("d", "app"), jump: "j" };
    expect(sessionRoute(dest, [jump, dest])).toEqual(socks);
    expect(sessionRoute(dest, [jump, dest], true)).toEqual({ kind: "tor" });
    expect(sessionRoute({ ...dest, route: { kind: "tor" } }, [jump, dest])).toEqual({ kind: "tor" });
    expect(sessionRoute(p("x", "plain"), null)).toEqual({ kind: "direct" });
    const loop = { ...p("l", "loop"), jump: "l" };
    expect(sessionRoute(loop, [loop])).toEqual({ kind: "direct" });
  });

  it("names each route for the status bar", () => {
    expect([undefined, { kind: "tor" } as const, OWN_TOR, socks].map(routeLabel)).toEqual([null, "via Tor", "via own Tor", "via proxy.lan:1080"]);
    expect([undefined, { kind: "tor" } as const, OWN_TOR, socks].map(routeChoice)).toEqual(["direct", "tor", "own-tor", "socks5"]);
  });
});

describe("quick connect", () => {
  it("reads user@host:port, with IPv6 in brackets", () => {
    expect(parseQuick("root@10.0.0.5:2222", "ssh")).toMatchObject({ user: "root", host: "10.0.0.5", port: 2222, protocol: "ssh" });
    expect(parseQuick("box", "telnet")).toMatchObject({ user: "", host: "box", port: 23, logins: [] });
    expect(parseQuick("me@[::1]:22", "ssh")).toMatchObject({ host: "::1", port: 22 });
  });

  it("says what is wrong instead", () => {
    for (const bad of ["", "a b", "me@host:0", "me@host:99999", "-oProxyCommand=x", "x.onion"]) expect(typeof parseQuick(bad, "ssh"), bad).toBe("string");
  });
});

describe("forwards", () => {
  const f = (over: Partial<Forward> = {}): Forward => ({ kind: "local", listenPort: 8080, allInterfaces: false, targetHost: "db", targetPort: 5432, ...over });

  it("needs a target except for dynamic forwards", () => {
    expect(forwardError(f())).toBeNull();
    expect(forwardError(f({ targetHost: "" }))).not.toBeNull();
    expect(forwardError(f({ targetPort: 70000 }))).not.toBeNull();
    expect(forwardError(f({ listenPort: 0 }))).not.toBeNull();
    expect(forwardError(f({ kind: "dynamic", targetHost: "", targetPort: 0 }))).toBeNull();
  });

  it("are for SSH only, and marked when one is wrong", () => {
    expect(validate(form({ forwards: [f()] }))).toEqual({});
    expect(validate(form({ forwards: [f({ targetHost: "" })] })).forwards).toBeDefined();
    expect(withProtocol(form({ forwards: [f()] }), "telnet").forwards).toEqual([]);
  });

  it("read as ssh writes them", () => {
    expect(forwardText(f())).toBe("-L 8080:db:5432");
    expect(forwardText(f({ kind: "remote", allInterfaces: true }))).toBe("-R *:8080:db:5432");
    expect(forwardText(f({ kind: "dynamic" }))).toBe("-D 8080");
  });
});

describe("editing many Profiles", () => {
  const a: Profile = { ...p("a", "web1", "Prod", ["web", "eu"]), color: "#d9a441", stats: true };
  const b: Profile = { ...p("b", "web2", "Prod", ["eu", "web"]), color: null, route: { kind: "tor" } };
  const ftp: Profile = { ...p("f", "files", "Prod"), protocol: "ftp", port: 21 };

  it("shows shared values, and mixed ones as mixed", () => {
    expect(shared([a, b], "folder")).toBe("Prod");
    expect(shared([a, b], "tags")).toEqual(["web", "eu"]);
    expect(shared([a, b], "color")).toBe(MIXED);
    expect(shared([a, b], "route")).toBe(MIXED);
  });

  it("changes only the fields edited, leaving every other one exactly as it was", () => {
    const [na, nb] = bulkApply([a, b], { folder: " Staging " });
    expect(na).toEqual({ ...a, folder: "Staging" });
    expect(nb).toEqual({ ...b, folder: "Staging" });
    expect(bulkApply([a, b], {})).toEqual([a, b]);
  });

  it("a Login goes to SSH Profiles only and brings its fields; Tor never to FTP", () => {
    const ops: SharedLogin = { id: "ops", name: "Ops", user: "root", logins: ["agent"], key: null };
    const [na, nf] = bulkApply([a, ftp], { login_id: "ops", route: { kind: "tor" } }, [ops]);
    expect(na).toMatchObject({ login_id: "ops", user: "root", logins: ["agent"], route: { kind: "tor" } });
    expect(nf).toEqual(ftp);
    const [own] = bulkApply([na!], { login_id: null }, [ops]);
    expect(own).toMatchObject({ login_id: null, user: "root" });
  });

  it("groups imported Profiles that share a user and login into one Login", () => {
    const c = { ...p("c", "db"), user: "admin" };
    const { logins, profiles } = groupLogins([a, b, c, ftp]);
    expect(logins).toHaveLength(1);
    expect(logins[0]).toMatchObject({ name: "deploy", user: "deploy", logins: ["password"] });
    expect(profiles.map((x) => x.login_id ?? null)).toEqual([logins[0]!.id, logins[0]!.id, null, null]);
    expect(groupLogins([a, b], logins).logins).toHaveLength(0);
  });
});

describe("Serial Profiles (M7-02)", () => {
  it("validate the line, not a host, and drop network-only fields", () => {
    const f = withProtocol({ ...blank(), name: "console", host: "x", logins: ["password"] }, "serial");
    expect(f.logins).toEqual([]);
    expect(validate(f).serial).toMatch(/port/);
    const ok = { ...f, serial: defaultSerial("/dev/ttyUSB0") };
    expect(validate(ok)).toEqual({});
    const p = fromForm(ok);
    expect(p.host).toBe("/dev/ttyUSB0");
    expect(address(p)).toBe("serial:///dev/ttyUSB0 115200 8N1");
    expect(validate({ ...ok, serial: { ...ok.serial, baud: 0 } }).serial).toMatch(/baud/);
    expect(withProtocol(ok, "ssh").serial).toBeNull();
  });
});

it("accepts only device paths as serial ports", () => {
  for (const ok of ["/dev/ttyUSB0", "COM3", "com10", "\\\\.\\COM12"]) expect(serialPortOk(ok)).toBe(true);
  for (const bad of ["\\\\host\\share", "UNC\\host\\x", "/etc/passwd", "/dev/../etc", "/dev/x\\..\\..\\UNC\\h\\s", "COM0", "COM1234", "//h/s"]) expect(serialPortOk(bad)).toBe(false);
});

it("X11 forwarding is for SSH only", () => {
  const f = { ...blank(), host: "h", x11: { trusted: false } };
  expect(withProtocol(f, "telnet").x11).toBeNull();
  expect(withProtocol(f, "serial").x11).toBeNull();
  expect(withProtocol(f, "ssh").x11).toEqual({ trusted: false });
});

describe("desktop Profiles", () => {
  const ssh = { ...blank(), host: "box", user: "ann", key: "k1", forwards: [{ kind: "local" as const, listenPort: 1, allInterfaces: false, targetHost: "h", targetPort: 2 }] };

  it("RDP keeps the user and Jump Host, drops what only SSH uses, and gets desktop settings", () => {
    const f = withProtocol({ ...ssh, jump: "j" }, "rdp");
    expect([f.port, f.user, f.jump, f.key, f.logins, f.forwards]).toEqual(["3389", "ann", "j", null, [], []]);
    expect(f.desktop).toEqual({ domain: "", nla: true, clipboard: true, view_only: false });
    expect(validate(f)).toEqual({});
    expect(validate({ ...f, desktop: { ...f.desktop!, domain: "CORP LAN" } }).domain).toBeTruthy();
  });

  it("VNC has no user, domain or NLA off, and leaving desktops drops the settings", () => {
    const f = withProtocol({ ...withProtocol(ssh, "rdp"), desktop: { domain: "CORP", nla: false, clipboard: true, view_only: false } }, "vnc");
    expect([f.port, f.user, f.desktop]).toEqual(["5900", "", { domain: "", nla: true, clipboard: false, view_only: false }]);
    expect(validate({ ...f, user: "x" }).user).toBeTruthy();
    expect(withProtocol(f, "ssh").desktop).toBeNull();
  });
});

describe("desktop defaults", () => {
  it("a VNC Profile without settings keeps the clipboard off when another switch changes", () => {
    const d = defaultDesktop("vnc");
    expect({ ...d, view_only: true }.clipboard).toBe(false);
    expect(defaultDesktop("rdp").clipboard).toBe(true);
  });
});
