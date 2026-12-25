//! Profiles: saved recipes for reaching one host, stored in the Vault.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Login {
    Password,
    Key,
    Agent,
    KeyboardInteractive,
    /// FTP's `anonymous` user.
    Anonymous,
}

/// How a Profile reaches its host. Profiles saved before there was a choice are SSH.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    #[default]
    Ssh,
    Telnet,
    Ftp,
    /// `AUTH TLS` on the FTP port.
    FtpsExplicit,
    /// TLS from the first byte, usually on port 990.
    FtpsImplicit,
    /// A device on a serial port (M7-01); the settings are in `Profile::serial`.
    Serial,
    /// A Windows desktop (M7-04); settings in `Profile::desktop`.
    Rdp,
    /// A VNC desktop (M7-06); settings in `Profile::desktop`.
    Vnc,
}

impl Protocol {
    pub fn default_port(self) -> u16 {
        match self {
            Protocol::Ssh => 22,
            Protocol::Telnet => 23,
            Protocol::Ftp | Protocol::FtpsExplicit => 21,
            Protocol::FtpsImplicit => 990,
            Protocol::Serial => 0,
            Protocol::Rdp => 3389,
            Protocol::Vnc => 5900,
        }
    }

    /// A remote desktop, shown on a canvas instead of a terminal.
    pub fn is_desktop(self) -> bool {
        matches!(self, Protocol::Rdp | Protocol::Vnc)
    }

    pub fn is_ftp(self) -> bool {
        matches!(
            self,
            Protocol::Ftp | Protocol::FtpsExplicit | Protocol::FtpsImplicit
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub user: String,
    /// Login methods, tried in this order. Profiles saved with a single `login` still open.
    #[serde(alias = "login", deserialize_with = "one_or_many")]
    pub logins: Vec<Login>,
    /// A key id from the Vault's keys, for `Login::Key`.
    #[serde(default)]
    pub key: Option<String>,
    /// Another Profile's id, used as the Jump Host.
    #[serde(default)]
    pub jump: Option<String>,
    /// One level of folders; empty means the top level.
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// `#rrggbb`
    #[serde(default)]
    pub color: Option<String>,
    /// Type the folder-following hook (ADR 0009) for this shell after each login.
    #[serde(default)]
    pub follow: Option<FollowShell>,
    /// The user asked not to be warned again that this Profile's protocol is not encrypted
    /// (Telnet, plain FTP). Cleared when the protocol, host or port changes.
    #[serde(default)]
    pub plain_ok: bool,
    /// Server Stats for this Profile; `None` follows the setting.
    #[serde(default)]
    pub stats: Option<bool>,
    /// How the Session reaches the host (ADR 0013). Profiles saved before routes are direct.
    #[serde(default)]
    pub route: Route,
    /// SSH port forwards started after each login (ADR 0017).
    #[serde(default)]
    pub forwards: Vec<Forward>,
    /// Log each Session made from it (ADR 0018); never for a Burner Session.
    #[serde(default)]
    pub log: Option<LogSpec>,
    /// The shared Login (M6-08) whose user, login methods and key it uses. They are copied in
    /// when either is saved, so everything that connects reads the Profile's own fields.
    #[serde(default)]
    pub login_id: Option<String>,
    /// A Serial Profile's port and line settings.
    #[serde(default)]
    pub serial: Option<crate::serial::SerialSpec>,
    /// X11 forwarding (M7-03); `None` is off.
    #[serde(default)]
    pub x11: Option<X11Forward>,
    /// RDP and VNC settings; `None` is the defaults.
    #[serde(default)]
    pub desktop: Option<DesktopSpec>,
}

/// RDP and VNC settings (M7-04, M7-06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopSpec {
    /// RDP: the Windows domain; empty for none.
    #[serde(default)]
    pub domain: String,
    /// RDP: Network Level Authentication, the password checked before the server draws.
    #[serde(default = "yes")]
    pub nla: bool,
    /// Clipboard text shared with the desktop (on by default, M7-04); never for a Burner Session.
    #[serde(default = "yes")]
    pub clipboard: bool,
    /// VNC: watch only, no keys or pointer sent.
    #[serde(default)]
    pub view_only: bool,
}

fn yes() -> bool {
    true
}

impl Default for DesktopSpec {
    fn default() -> Self {
        DesktopSpec {
            domain: String::new(),
            nla: true,
            clipboard: true,
            view_only: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct X11Forward {
    /// The display's own cookie instead of an untrusted one (OpenSSH's -Y rather than -X).
    #[serde(default)]
    pub trusted: bool,
}

/// A Login (M6-08): a user, login methods and key that several SSH Profiles share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedLogin {
    pub id: String,
    pub name: String,
    pub user: String,
    pub logins: Vec<Login>,
    #[serde(default)]
    pub key: Option<String>,
}

pub const MAX_LOGINS: usize = 500;

/// The limits a list of Logins must keep before it goes into the Vault.
pub fn validate_logins(all: &[SharedLogin]) -> Result<()> {
    if all.len() > MAX_LOGINS {
        return Err(bad("more than 500 Logins"));
    }
    let mut ids = std::collections::HashSet::new();
    for l in all {
        let id_ok = !l.id.is_empty()
            && l.id.len() <= 64
            && l.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !id_ok || !ids.insert(l.id.as_str()) {
            return Err(bad("a Login id is malformed or repeats"));
        }
        if l.name.trim().is_empty() || !text(&l.name, 100) {
            return Err(bad("a Login needs a name of up to 100 characters"));
        }
        // An SSH Profile's rules, which the Login's fields become.
        let probe = Profile {
            user: l.user.clone(),
            logins: l.logins.clone(),
            key: l.key.clone(),
            login_id: None,
            ..probe()
        };
        probe.validate()?;
    }
    Ok(())
}

/// A valid SSH Profile to check shared fields against.
fn probe() -> Profile {
    Profile {
        id: "probe".into(),
        name: "probe".into(),
        protocol: Protocol::Ssh,
        host: "probe".into(),
        port: 22,
        user: String::new(),
        logins: vec![Login::Password],
        key: None,
        jump: None,
        folder: String::new(),
        tags: Vec::new(),
        color: None,
        follow: None,
        plain_ok: false,
        stats: None,
        route: Route::Direct,
        forwards: Vec::new(),
        log: None,
        login_id: None,
        serial: None,
        x11: None,
        desktop: None,
    }
}

impl Profile {
    /// This Profile with Login `l`'s fields.
    pub fn with_login(&self, l: &SharedLogin) -> Profile {
        Profile {
            user: l.user.clone(),
            logins: l.logins.clone(),
            key: l.key.clone(),
            login_id: Some(l.id.clone()),
            ..self.clone()
        }
    }
}

/// Where and how a Profile's Sessions are logged (M6-06).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogSpec {
    pub folder: String,
    #[serde(default)]
    pub raw: bool,
    #[serde(default)]
    pub stamps: bool,
}

/// An SSH Port Forward: where it listens and where its connections go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    pub kind: ForwardKind,
    /// Here for local and dynamic forwards, on the server for remote ones.
    pub listen_port: u16,
    /// Listen on every interface instead of loopback only.
    #[serde(default)]
    pub all_interfaces: bool,
    /// Beyond the server for local forwards, here for remote ones; unused for dynamic.
    #[serde(default)]
    pub target_host: String,
    #[serde(default)]
    pub target_port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForwardKind {
    /// `-L`: a port here reaches a host beyond the server.
    Local,
    /// `-R`: a port on the server reaches a host here.
    Remote,
    /// `-D`: a SOCKS5 port here; the server makes the connections.
    Dynamic,
}

/// Most forwards one Profile or Session may have.
pub const MAX_FORWARDS: usize = 32;

impl Forward {
    pub fn validate(&self) -> Result<()> {
        if self.listen_port == 0 {
            return Err(bad(
                "a forward's listening port must be between 1 and 65535",
            ));
        }
        if self.kind != ForwardKind::Dynamic {
            if !host_ok(&self.target_host) {
                return Err(bad(
                    "a forward's target host is required and cannot contain spaces",
                ));
            }
            if self.target_port == 0 {
                return Err(bad("a forward's target port must be between 1 and 65535"));
            }
        }
        Ok(())
    }
}

/// A Profile's Proxy Route. With Jump Hosts it carries the first hop only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Route {
    #[default]
    Direct,
    /// The password, if any, is the Vault secret [`Route::password_key`].
    #[serde(rename_all = "camelCase")]
    Socks5 {
        host: String,
        port: u16,
        /// Empty offers no login.
        #[serde(default)]
        user: String,
        /// The "My own Tor service" preset (ADR 0014): only how the UI shows it.
        #[serde(default)]
        own_tor: bool,
    },
    /// The built-in Tor client.
    Tor,
}

impl Route {
    /// The Vault secret holding Profile `id`'s SOCKS5 password, for this proxy and user only:
    /// a saved password never goes to another proxy. `None` when the route has no login.
    pub fn password_key(&self, id: &str) -> Option<String> {
        match self {
            Route::Socks5 {
                host, port, user, ..
            } if !user.is_empty() => Some(format!("proxy-password:{id}:{host}:{port}:{user}")),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FollowShell {
    Bash,
    Zsh,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Login>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(Login),
        Many(Vec<Login>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(l) => vec![l],
        OneOrMany::Many(v) => v,
    })
}

/// A host as the dialogs accept it. A leading '-' could read as an option to any tool it is handed to.
fn host_ok(h: &str) -> bool {
    !(h.is_empty()
        || h.len() > 253
        || h.starts_with('-')
        || h.chars().any(|c| c.is_whitespace() || c.is_control()))
}

fn bad(msg: &str) -> Error {
    Error::Profile(msg.into())
}

/// Plain text: no control characters, at most `max` characters.
fn text(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(char::is_control)
}

impl Profile {
    /// The same rules the dialog shows inline; checked again here because the UI is not trusted.
    pub fn validate(&self) -> Result<()> {
        let id_ok = !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !id_ok {
            return Err(bad("invalid id"));
        }
        if self.name.trim().is_empty() || !text(&self.name, 100) {
            return Err(bad("a name of up to 100 characters is required"));
        }
        if self.protocol == Protocol::Serial {
            // No host, user or login: the device is the port, and it logs in inside the terminal.
            let spec = self
                .serial
                .as_ref()
                .ok_or_else(|| bad("choose a serial port"))?;
            spec.validate()?;
            if !self.logins.is_empty()
                || self.jump.is_some()
                || self.route != Route::Direct
                || !self.forwards.is_empty()
                || self.login_id.is_some()
            {
                return Err(bad(
                    "a Serial Profile has no login, Jump Host, route or forwards",
                ));
            }
        } else if self.serial.is_some() {
            return Err(bad("only Serial Profiles have serial settings"));
        }
        if self.protocol != Protocol::Serial && !host_ok(&self.host) {
            return Err(bad("the host is required and cannot contain spaces"));
        }
        if self.protocol != Protocol::Serial && self.port == 0 {
            return Err(bad("the port must be between 1 and 65535"));
        }
        if self.user.starts_with('-')
            || !text(&self.user, 64)
            || self.user.contains(char::is_whitespace)
        {
            return Err(bad("the user name cannot contain spaces"));
        }
        if !text(&self.folder, 100) {
            return Err(bad("the folder name is too long"));
        }
        if self.tags.len() > 32
            || self
                .tags
                .iter()
                .any(|t| t.trim().is_empty() || !text(t, 32))
        {
            return Err(bad("up to 32 tags of up to 32 characters each"));
        }
        if self
            .color
            .as_deref()
            .is_some_and(|c| crate::theme::parse_hex(c).is_none())
        {
            return Err(bad("the colour must be #rrggbb"));
        }
        let mut seen = self.logins.clone();
        seen.sort_by_key(|l| *l as u8);
        seen.dedup();
        if seen.len() != self.logins.len() {
            return Err(bad("choose each login method once"));
        }
        if self.x11.is_some() && self.protocol != Protocol::Ssh {
            return Err(bad("only SSH Profiles forward X11"));
        }
        if self.protocol.is_desktop() {
            if !self.logins.is_empty() {
                return Err(bad(
                    "RDP and VNC ask for the password when connecting: no login method",
                ));
            }
            if self.protocol == Protocol::Vnc && !self.user.is_empty() {
                return Err(bad("VNC has no user name"));
            }
        }
        match (&self.desktop, self.protocol) {
            (Some(_), p) if !p.is_desktop() => {
                return Err(bad("only RDP and VNC Profiles have desktop settings"));
            }
            (Some(d), Protocol::Vnc) if !d.domain.is_empty() || !d.nla => {
                return Err(bad("VNC has no domain or NLA"));
            }
            (Some(d), Protocol::Rdp) if d.view_only => {
                return Err(bad("view-only is for VNC"));
            }
            (Some(d), _) if !text(&d.domain, 255) || d.domain.contains(char::is_whitespace) => {
                return Err(bad("the domain cannot contain spaces"));
            }
            _ => {}
        }
        if self.login_id.is_some() && self.protocol != Protocol::Ssh {
            return Err(bad("only SSH Profiles can use a shared Login"));
        }
        match self.protocol {
            Protocol::Ssh => {
                if self.logins.is_empty() || self.logins.contains(&Login::Anonymous) {
                    return Err(bad("choose at least one SSH login method"));
                }
            }
            // The server asks in the terminal; nothing is typed for the user.
            Protocol::Telnet if !self.logins.is_empty() => {
                return Err(bad("Telnet logs in inside the terminal: no login method"));
            }
            Protocol::Telnet | Protocol::Serial | Protocol::Rdp | Protocol::Vnc => {}
            _ => {
                if !matches!(self.logins[..], [Login::Password] | [Login::Anonymous]) {
                    return Err(bad("FTP logs in with a password or anonymously"));
                }
                if self.logins[0] == Login::Password && self.user.is_empty() {
                    return Err(bad("FTP with a password needs a user name"));
                }
            }
        }
        if self.protocol != Protocol::Ssh {
            if self.key.is_some() {
                return Err(bad("only SSH Profiles use a key"));
            }
            if self.jump.is_some() && !self.protocol.is_desktop() {
                return Err(bad("only SSH, RDP and VNC Profiles go through a Jump Host"));
            }
            if self.follow.is_some() {
                return Err(bad("only SSH Profiles follow the shell's folder"));
            }
        }
        if let Some(k) = &self.key
            && (k.is_empty()
                || k.len() > 64
                || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return Err(bad("invalid key id"));
        }
        if self.jump.as_deref() == Some(self.id.as_str()) {
            return Err(bad("a Profile cannot be its own Jump Host"));
        }
        if !self.forwards.is_empty() && self.protocol != Protocol::Ssh {
            return Err(bad("only SSH Profiles forward ports"));
        }
        if self.forwards.len() > MAX_FORWARDS {
            return Err(bad("up to 32 port forwards"));
        }
        for f in &self.forwards {
            f.validate()?;
        }
        match &self.route {
            Route::Direct if crate::net::is_onion(&self.host) => {
                return Err(bad("an onion address can only be reached through Tor"));
            }
            Route::Socks5 {
                host, port, user, ..
            } => {
                if !host_ok(host) {
                    return Err(bad("the proxy host is required and cannot contain spaces"));
                }
                if *port == 0 {
                    return Err(bad("the proxy port must be between 1 and 65535"));
                }
                if !text(user, 64) || user.contains(char::is_whitespace) {
                    return Err(bad("the proxy user name cannot contain spaces"));
                }
            }
            // shortcut: FTP's library takes only a TCP socket, which arti cannot give; bridge
            // through a loopback socket if users ask for FTP over the built-in client.
            Route::Tor if self.protocol.is_ftp() => {
                return Err(bad(
                    "FTP cannot use the built-in Tor client; choose \"My own Tor service\"",
                ));
            }
            _ => {}
        }
        Ok(())
    }
}

/// Most Jump Hosts in front of one Profile; OpenSSH has no limit, but a longer chain is a mistake.
pub const MAX_JUMPS: usize = 8;

/// The Profile `id` and its Jump Hosts, destination first, then each Jump Host in turn. Fails
/// on a missing Profile, a loop, or more than [`MAX_JUMPS`] Jump Hosts.
pub fn chain<'a>(all: &'a [Profile], id: &str) -> Result<Vec<&'a Profile>> {
    let find = |id: &str| all.iter().find(|p| p.id == id);
    let mut out =
        vec![find(id).ok_or_else(|| Error::Profile("this Profile no longer exists".into()))?];
    while let Some(next) = out.last().and_then(|p| p.jump.as_deref()) {
        if let Some(at) = out.iter().position(|p| p.id == next) {
            let names: Vec<&str> = out[at..]
                .iter()
                .map(|p| p.name.as_str())
                .chain([out[at].name.as_str()])
                .collect();
            return Err(Error::Profile(format!(
                "these Jump Hosts form a loop: {}",
                names.join(" → ")
            )));
        }
        if out.len() > MAX_JUMPS {
            return Err(Error::Profile(format!(
                "more than {MAX_JUMPS} Jump Hosts in a row"
            )));
        }
        out.push(
            find(next)
                .ok_or_else(|| Error::Profile("the Jump Host Profile no longer exists".into()))?,
        );
    }
    if out[1..].iter().any(|p| p.protocol != Protocol::Ssh) {
        return Err(Error::Profile("a Jump Host must be an SSH Profile".into()));
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn sample(id: &str) -> Profile {
    Profile {
        id: id.into(),
        name: "prod".into(),
        protocol: Protocol::Ssh,
        host: "prod.example.com".into(),
        port: 22,
        user: "deploy".into(),
        logins: vec![Login::Password],
        key: None,
        jump: None,
        folder: "Work".into(),
        tags: vec!["web".into()],
        color: Some("#d9a441".into()),
        follow: None,
        plain_ok: false,
        stats: None,
        route: Route::Direct,
        forwards: Vec::new(),
        log: None,
        login_id: None,
        serial: None,
        x11: None,
        desktop: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_profile_passes() {
        sample("a1").validate().unwrap();
    }

    #[test]
    fn rejects_bad_fields() {
        let cases: Vec<fn(&mut Profile)> = vec![
            |p| p.host.clear(),
            |p| p.host = "a b".into(),
            |p| p.host = "-oProxyCommand=x".into(),
            |p| p.port = 0,
            |p| p.name = "  ".into(),
            |p| p.user = "a b".into(),
            |p| p.id = "../x".into(),
            |p| p.color = Some("red".into()),
            |p| p.tags = vec!["".into()],
            |p| p.jump = Some("a1".into()),
            |p| p.folder = "x\u{0}".into(),
            |p| p.logins.clear(),
            |p| p.logins = vec![Login::Key, Login::Key],
            |p| p.key = Some("../k".into()),
            |p| p.logins = vec![Login::Anonymous],
            |p| {
                p.protocol = Protocol::Ftp;
                p.user.clear();
            },
            |p| p.protocol = Protocol::Telnet,
            |p| {
                p.protocol = Protocol::Ftp;
                p.logins = vec![Login::Password, Login::Anonymous];
            },
            |p| {
                p.protocol = Protocol::FtpsImplicit;
                p.logins = vec![Login::Key];
            },
            |p| {
                p.protocol = Protocol::Telnet;
                p.logins.clear();
                p.jump = Some("b".into());
            },
            |p| {
                p.protocol = Protocol::Ftp;
                p.key = Some("k".into());
            },
            |p| {
                p.protocol = Protocol::Telnet;
                p.logins.clear();
                p.follow = Some(FollowShell::Bash);
            },
            |p| p.host = "secret.onion".into(),
            |p| p.route = socks5("-x", 1080),
            |p| p.route = socks5("proxy", 0),
            |p| {
                p.route = Route::Socks5 {
                    host: "proxy".into(),
                    port: 1080,
                    user: "a b".into(),
                    own_tor: false,
                }
            },
            |p| {
                p.protocol = Protocol::Ftp;
                p.route = Route::Tor;
            },
            |p| {
                p.forwards = vec![Forward {
                    listen_port: 0,
                    ..local()
                }]
            },
            |p| {
                p.forwards = vec![Forward {
                    target_host: "".into(),
                    ..local()
                }]
            },
            |p| {
                p.forwards = vec![Forward {
                    target_port: 0,
                    ..local()
                }]
            },
            |p| p.forwards = vec![local(); MAX_FORWARDS + 1],
            |p| {
                p.protocol = Protocol::Telnet;
                p.logins.clear();
                p.forwards = vec![local()];
            },
        ];
        for (i, f) in cases.into_iter().enumerate() {
            let mut p = sample("a1");
            f(&mut p);
            assert!(p.validate().is_err(), "case {i} should fail: {p:?}");
        }
    }

    #[test]
    fn each_protocol_has_its_logins_and_port() {
        let ok = |protocol, logins: Vec<Login>| {
            Profile {
                protocol,
                logins,
                port: protocol.default_port(),
                ..sample("a1")
            }
            .validate()
        };
        ok(Protocol::Telnet, vec![]).unwrap();
        ok(Protocol::Ftp, vec![Login::Anonymous]).unwrap();
        ok(Protocol::FtpsExplicit, vec![Login::Password]).unwrap();
        ok(Protocol::FtpsImplicit, vec![Login::Password]).unwrap();
        let ports: Vec<u16> = [
            Protocol::Ssh,
            Protocol::Telnet,
            Protocol::Ftp,
            Protocol::FtpsExplicit,
            Protocol::FtpsImplicit,
        ]
        .map(Protocol::default_port)
        .into();
        assert_eq!(ports, [22, 23, 21, 21, 990]);
        let v = serde_json::to_value(Protocol::FtpsImplicit).unwrap();
        assert_eq!(v, "ftps-implicit");
    }

    fn local() -> Forward {
        Forward {
            kind: ForwardKind::Local,
            listen_port: 8080,
            all_interfaces: false,
            target_host: "db".into(),
            target_port: 5432,
        }
    }

    #[test]
    fn a_dynamic_forward_needs_no_target() {
        let d = Forward {
            kind: ForwardKind::Dynamic,
            target_host: String::new(),
            target_port: 0,
            ..local()
        };
        Profile {
            forwards: vec![local(), d],
            ..sample("a1")
        }
        .validate()
        .unwrap();
    }

    fn socks5(host: &str, port: u16) -> Route {
        Route::Socks5 {
            host: host.into(),
            port,
            user: String::new(),
            own_tor: false,
        }
    }

    #[test]
    fn a_proxy_password_belongs_to_one_proxy_and_user() {
        let with = |host: &str, user: &str| Route::Socks5 {
            host: host.into(),
            port: 1080,
            user: user.into(),
            own_tor: false,
        };
        let a = with("p1", "u").password_key("x").unwrap();
        assert_ne!(Some(a.clone()), with("p2", "u").password_key("x"));
        assert_ne!(Some(a.clone()), with("p1", "v").password_key("x"));
        assert_ne!(Some(a), with("p1", "u").password_key("y"));
        assert_eq!(
            with("p1", "").password_key("x"),
            None,
            "no login, no secret"
        );
        assert_eq!(Route::Tor.password_key("x"), None);
    }

    #[test]
    fn routes_and_their_json() {
        let onion = |route| Profile {
            host: "abc.onion".into(),
            route,
            ..sample("a1")
        };
        onion(Route::Tor).validate().unwrap();
        onion(socks5("127.0.0.1", 9050)).validate().unwrap();
        assert_eq!(
            serde_json::to_value(socks5("p", 1080)).unwrap(),
            serde_json::json!({"kind": "socks5", "host": "p", "port": 1080, "user": "", "ownTor": false})
        );
        assert_eq!(
            serde_json::to_value(Route::Tor).unwrap(),
            serde_json::json!({"kind": "tor"})
        );
    }

    #[test]
    fn a_jump_host_must_speak_ssh() {
        let mut all = linked(&[("a", Some("b")), ("b", None)]);
        all[1].protocol = Protocol::Telnet;
        let e = chain(&all, "a").unwrap_err().to_string();
        assert!(e.contains("SSH"), "{e}");
    }

    #[test]
    fn json_shape_matches_the_ui() {
        let v = serde_json::to_value(sample("a1")).unwrap();
        assert_eq!(v["logins"], serde_json::json!(["password"]));
        let p: Profile = serde_json::from_value(serde_json::json!({
            "id": "b", "name": "n", "host": "h", "port": 2222, "login": "keyboard-interactive"
        }))
        .unwrap();
        assert_eq!(
            p.logins,
            vec![Login::KeyboardInteractive],
            "a single legacy `login` still reads"
        );
        assert!(p.folder.is_empty() && p.tags.is_empty() && p.jump.is_none());
        assert_eq!(
            p.route,
            Route::Direct,
            "Profiles saved before routes are direct"
        );
        assert_eq!(
            p.protocol,
            Protocol::Ssh,
            "Profiles saved before protocols are SSH"
        );
    }

    fn linked(links: &[(&str, Option<&str>)]) -> Vec<Profile> {
        links
            .iter()
            .map(|(id, jump)| Profile {
                name: id.to_uppercase(),
                jump: jump.map(Into::into),
                ..sample(id)
            })
            .collect()
    }

    #[test]
    fn chains_follow_jump_hosts_and_refuse_loops() {
        let ids =
            |r: Result<Vec<&Profile>>| r.unwrap().iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        let all = linked(&[("a", Some("b")), ("b", Some("c")), ("c", None)]);
        assert_eq!(ids(chain(&all, "a")), ["a", "b", "c"]);
        assert_eq!(ids(chain(&all, "c")), ["c"]);

        let looped = linked(&[("a", Some("b")), ("b", Some("c")), ("c", Some("b"))]);
        let e = chain(&looped, "a").unwrap_err().to_string();
        assert!(e.contains("B → C → B"), "{e}");

        assert!(chain(&linked(&[("a", Some("gone"))]), "a").is_err());
        let long: Vec<(String, Option<String>)> = (0..=MAX_JUMPS + 1)
            .map(|i| (format!("p{i}"), Some(format!("p{}", i + 1))))
            .collect();
        let long: Vec<Profile> = long
            .iter()
            .map(|(id, j)| Profile {
                jump: if id == &format!("p{}", MAX_JUMPS + 1) {
                    None
                } else {
                    j.clone()
                },
                ..sample(id)
            })
            .collect();
        assert!(
            chain(&long, "p0")
                .unwrap_err()
                .to_string()
                .contains("more than")
        );
        assert_eq!(
            chain(&long, "p1").unwrap().len(),
            MAX_JUMPS + 1,
            "exactly the limit is fine"
        );
    }

    fn desktop(protocol: Protocol) -> Profile {
        Profile {
            protocol,
            port: protocol.default_port(),
            user: if protocol == Protocol::Rdp {
                "alice".into()
            } else {
                String::new()
            },
            logins: Vec::new(),
            ..sample("desk")
        }
    }

    #[test]
    fn rdp_and_vnc_profiles_have_desktop_settings_and_may_jump() {
        let mut rdp = desktop(Protocol::Rdp);
        assert_eq!(rdp.port, 3389);
        rdp.validate().unwrap();
        rdp.desktop = Some(DesktopSpec {
            domain: "CORP".into(),
            clipboard: true,
            ..DesktopSpec::default()
        });
        rdp.jump = Some("bastion".into());
        rdp.validate().unwrap();
        let mut vnc = desktop(Protocol::Vnc);
        assert_eq!(vnc.port, 5900);
        vnc.desktop = Some(DesktopSpec {
            view_only: true,
            ..DesktopSpec::default()
        });
        vnc.validate().unwrap();
        let old: DesktopSpec = serde_json::from_str("{}").unwrap();
        assert!(old.nla, "NLA is on unless turned off");
    }

    #[test]
    fn desktop_settings_are_checked() {
        let bad = |p: Profile| p.validate().unwrap_err().to_string();
        let mut p = desktop(Protocol::Vnc);
        p.user = "bob".into();
        assert!(bad(p).contains("no user"));
        let mut p = desktop(Protocol::Rdp);
        p.logins = vec![Login::Password];
        assert!(bad(p).contains("no login method"));
        let mut p = desktop(Protocol::Vnc);
        p.desktop = Some(DesktopSpec {
            domain: "CORP".into(),
            ..DesktopSpec::default()
        });
        assert!(bad(p).contains("no domain"));
        let mut p = desktop(Protocol::Rdp);
        p.desktop = Some(DesktopSpec {
            view_only: true,
            ..DesktopSpec::default()
        });
        assert!(bad(p).contains("view-only"));
        let mut p = desktop(Protocol::Rdp);
        p.desktop = Some(DesktopSpec {
            domain: "my domain".into(),
            ..DesktopSpec::default()
        });
        assert!(bad(p).contains("domain"));
        let mut p = sample("s");
        p.desktop = Some(DesktopSpec::default());
        assert!(bad(p).contains("only RDP and VNC"));
        let mut p = desktop(Protocol::Rdp);
        p.forwards = vec![Forward {
            kind: ForwardKind::Local,
            listen_port: 8080,
            all_interfaces: false,
            target_host: "x".into(),
            target_port: 80,
        }];
        assert!(bad(p).contains("forward"));
    }
}
