//! RDP (M7-04) through IronRDP (ADR 0020). TLS is required and NLA (CredSSP) is on unless the
//! Profile turns it off; standard RDP security is never offered. The server's certificate is
//! trusted like an SSH host key: asked about on first contact, a changed one refused (ADR 0010).
//! The desktop goes to the UI as [`Update`]s, the same as VNC's: changes made while the UI draws
//! the last frame are merged into one rectangle, so a slow UI drops intermediate pixels instead
//! of queueing them.

#[cfg(test)]
mod tests;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_cliprdr::{Cliprdr, CliprdrClient};
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::{
    ClientConnector, ConnectionResult, ConnectorErrorKind, ConnectorResult, Credentials,
    DesktopSize,
};
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::gcc::KeyboardType;
use ironrdp_pdu::geometry::InclusiveRectangle;
use ironrdp_pdu::rdp::capability_sets::{MajorPlatformType, client_codecs_capabilities};
use ironrdp_pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tokio::{FramedWrite, MovableTokioFramed as TokioFramed};
use tokio::sync::{Semaphore, mpsc};
use zeroize::Zeroizing;

pub use crate::desktop::Input;
use crate::ftp::Pinned;
use crate::net::{self, Via};
use crate::ssh::{Answer, Failure, Field, Prompt, Prompter, runtime};
use crate::vnc::decode::MAX_PIXELS;
pub use crate::vnc::{MAX_CLIPBOARD, Update};

const HANDSHAKE: Duration = Duration::from_secs(30);
/// Desktop sizes outside this are clamped: RDP servers refuse smaller, and larger is not a screen.
const MIN_SIDE: u16 = 200;
const MAX_SIDE: u16 = 8192;
/// Clipboard text in UTF-16 at most, with room for the PDU around it; more is refused while
/// being reassembled instead of buffered.
const MAX_CLIP_BYTES: usize = MAX_CLIPBOARD * 4 + 64;
/// Dynamic channel messages (Display Control) are small; this only bounds reassembly.
const MAX_DVC: usize = 1 << 20;

pub struct Options {
    pub via: Via,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub domain: Option<String>,
    /// A password saved in the Vault, tried before asking.
    pub password: Option<Zeroizing<String>>,
    pub prompter: Prompter,
    /// Offer "Save in the Vault" when asking (never for a Burner Session).
    pub offer_save: bool,
    /// The trusted certificate, as a Known Host key ([`crate::ssh::TLS_PREFIX`] and SHA-256).
    pub known: Option<String>,
    /// NLA: the password is checked before the server draws a login screen.
    pub nla: bool,
    pub clipboard: bool,
    /// The desktop size to ask for: the Pane's.
    pub width: u16,
    pub height: u16,
}

pub struct Connected {
    pub session: RdpSession,
    pub width: u16,
    pub height: u16,
    /// A password the user typed and asked to save.
    pub save: Option<Zeroizing<String>>,
}

enum Msg {
    Input(Input),
    Close,
}

pub struct RdpSession {
    tx: mpsc::UnboundedSender<Msg>,
    acks: Arc<Semaphore>,
    task: tokio::task::AbortHandle,
}

impl RdpSession {
    pub fn send(&self, input: Input) {
        let _ = self.tx.send(Msg::Input(input));
    }

    /// The UI drew the last frame: the next may go.
    pub fn ack(&self) {
        if self.acks.available_permits() == 0 {
            self.acks.add_permits(1);
        }
    }

    /// Says goodbye to the server; the task ends once it has, or at once if it cannot.
    pub fn close(&self) {
        if self.tx.send(Msg::Close).is_err() {
            self.task.abort();
        }
        self.acks.close();
    }
}

impl Drop for RdpSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// The PC/AT set 1 scancode for a DOM `KeyboardEvent.code`, with 0xE000 marking an extended key.
pub fn scancode(code: &str) -> Option<u16> {
    let c: u16 = match code {
        "Escape" => 0x01,
        "Digit1" => 0x02,
        "Digit2" => 0x03,
        "Digit3" => 0x04,
        "Digit4" => 0x05,
        "Digit5" => 0x06,
        "Digit6" => 0x07,
        "Digit7" => 0x08,
        "Digit8" => 0x09,
        "Digit9" => 0x0A,
        "Digit0" => 0x0B,
        "Minus" => 0x0C,
        "Equal" => 0x0D,
        "Backspace" => 0x0E,
        "Tab" => 0x0F,
        "KeyQ" => 0x10,
        "KeyW" => 0x11,
        "KeyE" => 0x12,
        "KeyR" => 0x13,
        "KeyT" => 0x14,
        "KeyY" => 0x15,
        "KeyU" => 0x16,
        "KeyI" => 0x17,
        "KeyO" => 0x18,
        "KeyP" => 0x19,
        "BracketLeft" => 0x1A,
        "BracketRight" => 0x1B,
        "Enter" => 0x1C,
        "ControlLeft" => 0x1D,
        "KeyA" => 0x1E,
        "KeyS" => 0x1F,
        "KeyD" => 0x20,
        "KeyF" => 0x21,
        "KeyG" => 0x22,
        "KeyH" => 0x23,
        "KeyJ" => 0x24,
        "KeyK" => 0x25,
        "KeyL" => 0x26,
        "Semicolon" => 0x27,
        "Quote" => 0x28,
        "Backquote" => 0x29,
        "ShiftLeft" => 0x2A,
        "Backslash" => 0x2B,
        "KeyZ" => 0x2C,
        "KeyX" => 0x2D,
        "KeyC" => 0x2E,
        "KeyV" => 0x2F,
        "KeyB" => 0x30,
        "KeyN" => 0x31,
        "KeyM" => 0x32,
        "Comma" => 0x33,
        "Period" => 0x34,
        "Slash" => 0x35,
        "ShiftRight" => 0x36,
        "NumpadMultiply" => 0x37,
        "AltLeft" => 0x38,
        "Space" => 0x39,
        "CapsLock" => 0x3A,
        "F1" => 0x3B,
        "F2" => 0x3C,
        "F3" => 0x3D,
        "F4" => 0x3E,
        "F5" => 0x3F,
        "F6" => 0x40,
        "F7" => 0x41,
        "F8" => 0x42,
        "F9" => 0x43,
        "F10" => 0x44,
        "NumLock" => 0x45,
        "ScrollLock" => 0x46,
        "Numpad7" => 0x47,
        "Numpad8" => 0x48,
        "Numpad9" => 0x49,
        "NumpadSubtract" => 0x4A,
        "Numpad4" => 0x4B,
        "Numpad5" => 0x4C,
        "Numpad6" => 0x4D,
        "NumpadAdd" => 0x4E,
        "Numpad1" => 0x4F,
        "Numpad2" => 0x50,
        "Numpad3" => 0x51,
        "Numpad0" => 0x52,
        "NumpadDecimal" => 0x53,
        "IntlBackslash" => 0x56,
        "F11" => 0x57,
        "F12" => 0x58,
        "IntlRo" => 0x73,
        "IntlYen" => 0x7D,
        "NumpadEnter" => 0xE01C,
        "ControlRight" => 0xE01D,
        "NumpadDivide" => 0xE035,
        "PrintScreen" => 0xE037,
        "AltRight" => 0xE038,
        "Home" => 0xE047,
        "ArrowUp" => 0xE048,
        "PageUp" => 0xE049,
        "ArrowLeft" => 0xE04B,
        "ArrowRight" => 0xE04D,
        "End" => 0xE04F,
        "ArrowDown" => 0xE050,
        "PageDown" => 0xE051,
        "Insert" => 0xE052,
        "Delete" => 0xE053,
        "MetaLeft" => 0xE05B,
        "MetaRight" => 0xE05C,
        "ContextMenu" => 0xE05D,
        _ => return None,
    };
    Some(c)
}

fn key(c: u16) -> Scancode {
    Scancode::from_u8(c & 0xE000 != 0, (c & 0xFF) as u8)
}

/// The input operations for one [`Input`], or `None` when it is not input.
fn operations(i: &Input) -> Vec<Operation> {
    match i {
        Input::Key { code, down, .. } => scancode(code)
            .map(|c| {
                vec![if *down {
                    Operation::KeyPressed(key(c))
                } else {
                    Operation::KeyReleased(key(c))
                }]
            })
            .unwrap_or_default(),
        Input::Text { text } => text
            .chars()
            .take(256)
            .flat_map(|c| {
                [
                    Operation::UnicodeKeyPressed(c),
                    Operation::UnicodeKeyReleased(c),
                ]
            })
            .collect(),
        Input::Move { x, y } => vec![Operation::MouseMove(MousePosition { x: *x, y: *y })],
        Input::Button { button, down } => {
            let b = match button {
                0 => MouseButton::Left,
                1 => MouseButton::Middle,
                2 => MouseButton::Right,
                3 => MouseButton::X1,
                4 => MouseButton::X2,
                _ => return Vec::new(),
            };
            vec![if *down {
                Operation::MouseButtonPressed(b)
            } else {
                Operation::MouseButtonReleased(b)
            }]
        }
        Input::Wheel { vertical, units } => vec![Operation::WheelRotations(WheelRotations {
            is_vertical: *vertical,
            rotation_units: *units,
        })],
        Input::CtrlAltDel => {
            let keys = [0x1D, 0x38, 0xE053];
            let mut ops: Vec<_> = keys
                .iter()
                .map(|&c| Operation::KeyPressed(key(c)))
                .collect();
            ops.extend(keys.iter().rev().map(|&c| Operation::KeyReleased(key(c))));
            ops
        }
        Input::Resize { .. } | Input::Clipboard { .. } | Input::ReleaseAll => Vec::new(),
    }
}

fn side(v: u16) -> u16 {
    v.clamp(MIN_SIDE, MAX_SIDE)
}

/// Kerberos needs a KDC; Terminax logs in with NTLM, so there is nothing to send.
struct NoKdc;

impl ironrdp_tokio::NetworkClient for NoKdc {
    async fn send(&mut self, _: &NetworkRequest) -> ConnectorResult<Vec<u8>> {
        Err(ironrdp_connector::general_err!("Kerberos is not supported"))
    }
}

#[expect(
    deprecated,
    reason = "a `Config` literal must name every field, including the deprecated one"
)]
fn config(opts: &Options, user: String, password: String) -> ironrdp_connector::Config {
    ironrdp_connector::Config {
        credentials: Credentials::UsernamePassword {
            username: user,
            password,
        },
        domain: opts.domain.clone().filter(|d| !d.is_empty()),
        // NLA offers CredSSP alone, so a server cannot pick plain TLS and skip it.
        enable_tls: !opts.nla,
        enable_credssp: opts.nla,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ironrdp_pdu::gcc::ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: DesktopSize {
            width: side(opts.width),
            height: side(opts.height),
        },
        monitor_layout: None,
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        bitmap: Some(ironrdp_connector::BitmapConfig {
            lossy_compression: true,
            color_depth: 32,
            codecs: client_codecs_capabilities(&[]).expect("the default codecs"),
            drawing_orders: false,
        }),
        client_build: 0,
        client_name: "terminax".into(),
        client_dir: String::new(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp_pdu::rdp::capability_sets::RailSupportLevel::empty(),
        platform: if cfg!(windows) {
            MajorPlatformType::WINDOWS
        } else if cfg!(target_os = "macos") {
            MajorPlatformType::MACINTOSH
        } else {
            MajorPlatformType::UNIX
        },
        hardware_id: None,
        request_data: None,
        // The password was asked for already: without this, a server with NLA off shows its own
        // login screen and asks again.
        autologon: true,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: None,
        performance_flags: PerformanceFlags::default(),
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        compression_type: None,
        // shortcut: the Pane shows the local pointer, not the server's shape; draw server pointers when asked for.
        enable_server_pointer: false,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: ironrdp_pdu::gcc::RdpVersion::V5_PLUS,
    }
}

/// Clipboard events, from IronRDP's callbacks to the session loop.
#[derive(Debug)]
enum Clip {
    /// The server is ready for our format list.
    Formats,
    /// The server copied: these formats can be asked for.
    Copied(Vec<ClipboardFormatId>),
    /// The server pastes: it wants our text.
    Wanted(ClipboardFormatId),
    /// The server's text arrived.
    Data(Vec<u8>),
}

#[derive(Debug)]
struct ClipBackend(mpsc::UnboundedSender<Clip>);

ironrdp_core::impl_as_any!(ClipBackend);

impl CliprdrBackend for ClipBackend {
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_CLIP_BYTES)
    }
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {}
    fn on_request_format_list(&mut self) {
        let _ = self.0.send(Clip::Formats);
    }
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        let _ = self
            .0
            .send(Clip::Copied(formats.iter().map(|f| f.id()).collect()));
    }
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let _ = self.0.send(Clip::Wanted(request.format));
    }
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if !response.is_error() {
            let d = response.data();
            let _ = self
                .0
                .send(Clip::Data(d[..d.len().min(MAX_CLIP_BYTES)].to_vec()));
        }
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

/// Windows' clipboard text: UTF-16LE up to the first NUL, at most [`MAX_CLIPBOARD`] characters.
fn utf16_text(data: &[u8]) -> String {
    let units = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .take_while(|&u| u != 0);
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .take(MAX_CLIPBOARD)
        .collect()
}

fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn other(e: impl std::fmt::Display) -> Failure {
    Failure::Other {
        reason: format!("RDP: {e}"),
    }
}

/// Why the login was refused, from CredSSP's NTSTATUS or the server's access check. A wrong
/// password asks again; an expired, locked or disabled account says so and does not retry.
fn refused(e: &ironrdp_connector::ConnectorError) -> Option<Failure> {
    use ironrdp_connector::sspi::ErrorKind;
    use ironrdp_connector::sspi::credssp::NStatusCode as S;
    let wrong = || Failure::AuthFailed {
        detail: "the user name or password was not accepted".into(),
    };
    match e.kind() {
        ConnectorErrorKind::AccessDenied => Some(wrong()),
        ConnectorErrorKind::Credssp(e) => match e.nstatus {
            Some(S::WRONG_PASSWORD | S::LOGON_FAILURE | S::NO_SUCH_USER) => Some(wrong()),
            Some(code) => Some(Failure::Other {
                reason: format!("the RDP server refused the login: {code}"),
            }),
            None if matches!(
                e.error_type,
                ErrorKind::LogonDenied | ErrorKind::NoCredentials
            ) =>
            {
                Some(wrong())
            }
            None => None,
        },
        _ => None,
    }
}

type Tls = tokio_rustls::client::TlsStream<net::Stream>;

type LoggedIn = (
    ConnectionResult,
    TokioFramed<Tls>,
    mpsc::UnboundedReceiver<Clip>,
);

/// What the handshake needs, owned, so it can move to the login thread.
struct Job {
    stream: net::Stream,
    config: ironrdp_connector::Config,
    host: String,
    port: u16,
    known: Option<String>,
    nla: bool,
    clipboard: bool,
}

/// Dials, then runs the handshake on a thread of its own. IronRDP's `connect_finalize` is not
/// Send (its `NetworkClient` future has no Send bound), so like IronRDP's own client it runs
/// on a current-thread runtime; the socket is dialled here first so it stays registered with
/// the shared runtime after the thread ends. Dropping the future stops the handshake.
fn login<'a>(
    opts: &'a Options,
    user: &'a str,
    password: &'a str,
) -> Boxed<'a, Result<LoggedIn, Failure>> {
    Box::pin(async move {
        let job = Job {
            stream: net::dial(&opts.via, &opts.host, opts.port).await?,
            config: config(opts, user.into(), password.into()),
            host: opts.host.clone(),
            port: opts.port,
            known: opts.known.clone(),
            nla: opts.nla,
            clipboard: opts.clipboard,
        };
        let (mut tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("terminax-rdp-login".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => return drop(tx.send(Err(other(e)))),
                };
                let r = rt.block_on(async {
                    tokio::select! {
                        r = handshake(job) => Some(r),
                        _ = tx.closed() => None,
                    }
                });
                if let Some(r) = r {
                    let _ = tx.send(r);
                }
            })
            .map_err(other)?;
        rx.await.unwrap_or_else(|_| Err(other("the login ended")))
    })
}

/// xrdp 0.9 signs licensing with a fixed key under 512 bits, which IronRDP refuses as unsafe.
const OLD_XRDP: &str = "the server's licensing key is under 512 bits, as xrdp before 0.10 sends; update xrdp to 0.10 or later";

async fn handshake(job: Job) -> Result<LoggedIn, Failure> {
    let Job {
        stream,
        config,
        host,
        port,
        known,
        nla,
        clipboard,
    } = job;
    let mut framed = TokioFramed::new(stream);
    let mut connector = ClientConnector::new(config, SocketAddr::from(([0, 0, 0, 0], 0)))
        .with_static_channel(
            ironrdp_dvc::DrdynvcClient::new()
                .with_max_transport_message_size(MAX_DVC)
                .with_max_message_size(MAX_DVC)
                .with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new()))),
        );
    let (clip_tx, clip_rx) = mpsc::unbounded_channel();
    if clipboard {
        connector = connector.with_static_channel(Cliprdr::new(Box::new(ClipBackend(clip_tx))));
    }
    const NO_NLA: &str =
        "the server would not use NLA; turn NLA off in the Profile to log in on its screen";
    let upgrade = ironrdp_tokio::connect_begin(&mut framed, &mut connector)
        .await
        .map_err(|e| match e.kind() {
            ConnectorErrorKind::Negotiation(_) if nla => other(NO_NLA),
            _ => other(e.report()),
        })?;
    if let ironrdp_connector::ClientConnectorState::EnhancedSecurityUpgrade { selected_protocol } =
        &connector.state
    {
        use ironrdp_pdu::nego::SecurityProtocol as P;
        if nla && !selected_protocol.intersects(P::HYBRID | P::HYBRID_EX) {
            return Err(other(NO_NLA));
        }
    }
    let stream = framed.into_inner_no_leftover();

    let pin = Pinned::new(known);
    let name = rustls::pki_types::ServerName::try_from(host.clone())
        .unwrap_or_else(|_| rustls::pki_types::ServerName::try_from("rdp.invalid").unwrap())
        .to_owned();
    let tls = tokio_rustls::TlsConnector::from(Arc::new(pin.config()))
        .connect(name, stream)
        .await
        .map_err(|e| {
            pin.failure(&host, port)
                .unwrap_or_else(|| Failure::Unreachable {
                    reason: format!("the secure connection failed: {e}"),
                })
        })?;
    let key = {
        use x509_cert::der::Decode as _;
        let der = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|c| c.first())
            .ok_or_else(|| other("the server sent no certificate"))?;
        let cert = x509_cert::Certificate::from_der(der).map_err(other)?;
        cert.tbs_certificate()
            .subject_public_key_info()
            .subject_public_key
            .as_bytes()
            .ok_or_else(|| other("the certificate's key is not whole bytes"))?
            .to_vec()
    };
    let upgraded = ironrdp_tokio::mark_as_upgraded(upgrade, &mut connector);
    let mut framed = TokioFramed::new(tls);
    let result = ironrdp_tokio::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut NoKdc,
        ironrdp_connector::ServerName::new(host),
        key,
        None,
    )
    .await
    .and_then(ironrdp_connector::ConnectionOutcome::into_connected)
    .map_err(|e| {
        refused(&e).unwrap_or_else(|| {
            let why = e.report().to_string();
            if why.contains("modulus is shorter") {
                other(OLD_XRDP)
            } else {
                other(why)
            }
        })
    })?;
    Ok((result, framed, clip_rx))
}

/// Log in, asking for the password when none is saved or it was refused (three tries).
/// Boxed as Send here, where rustc can prove it; callers spawn it.
pub fn connect(
    opts: Options,
    on_update: impl Fn(Update) + Send + Sync + 'static,
) -> net::BoxFuture<Result<Connected, Failure>> {
    Box::pin(connect_inner(opts, on_update))
}

async fn connect_inner(
    opts: Options,
    on_update: impl Fn(Update) + Send + Sync + 'static,
) -> Result<Connected, Failure> {
    let mut user = opts.user.clone();
    let mut password = opts.password.clone();
    let mut error: Option<String> = None;
    let mut save = false;
    for _ in 0..3 {
        if password.is_none() || error.is_some() || user.is_empty() {
            let mut fields = Vec::new();
            if opts.user.is_empty() {
                fields.push(Field {
                    label: "User".into(),
                    echo: true,
                });
            }
            fields.push(Field {
                label: "Password".into(),
                echo: false,
            });
            let hop = if user.is_empty() {
                format!("{}:{}", opts.host, opts.port)
            } else {
                format!("{user}@{}:{}", opts.host, opts.port)
            };
            let Some(Answer {
                mut values,
                save: s,
            }) = (opts.prompter)(Prompt {
                hop,
                title: "RDP login".into(),
                instructions: String::new(),
                fields,
                offer_save: opts.offer_save,
                error: error.take(),
            })
            .await
            else {
                return Err(Failure::Cancelled);
            };
            password = Some(values.pop().ok_or(Failure::Cancelled)?);
            if opts.user.is_empty() {
                user = values.pop().map(|u| u.to_string()).unwrap_or_default();
            }
            save = s;
        }
        let pw = password.as_deref().map(String::as_str).unwrap_or("");
        let r = tokio::time::timeout(HANDSHAKE, login(&opts, &user, pw))
            .await
            .map_err(|_| Failure::Unreachable {
                reason: "the RDP server stopped answering during login".into(),
            })?;
        match r {
            Ok((result, framed, clip)) => {
                let save = (save && opts.offer_save).then_some(password).flatten();
                return start(result, framed, clip, opts.clipboard, save, on_update);
            }
            Err(Failure::AuthFailed { detail }) => error = Some(detail),
            Err(f) => return Err(f),
        }
    }
    Err(Failure::AuthFailed {
        detail: error.unwrap_or_else(|| "the user name or password was not accepted".into()),
    })
}

fn start(
    result: ConnectionResult,
    framed: TokioFramed<Tls>,
    clip: mpsc::UnboundedReceiver<Clip>,
    clipboard: bool,
    save: Option<Zeroizing<String>>,
    on_update: impl Fn(Update) + Send + Sync + 'static,
) -> Result<Connected, Failure> {
    // Checked before the Pane hears of it: it sizes its canvas to what the server claims.
    let (width, height) =
        screen(result.desktop_size).map_err(|reason| Failure::Other { reason })?;
    let (tx, rx) = mpsc::unbounded_channel();
    let acks = Arc::new(Semaphore::new(1));
    let a = acks.clone();
    // The size first: the first frame must find the Pane's canvas already that big.
    on_update(Update::Resize {
        w: width,
        h: height,
    });
    let task = runtime().spawn(async move {
        let up = Arc::new(on_update);
        let r = run(result, framed, rx, clip, clipboard, a, up.clone()).await;
        up(Update::End(r.err()));
    });
    Ok(Connected {
        session: RdpSession {
            tx,
            acks,
            task: task.abort_handle(),
        },
        width,
        height,
        save,
    })
}

fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// A desktop the size the server says, refused past [`MAX_PIXELS`] so a hostile server cannot
/// make us allocate gigabytes.
/// The server's desktop size, refused when it is empty or over `MAX_PIXELS`.
fn screen(size: DesktopSize) -> Result<(u16, u16), String> {
    let (w, h) = (size.width, size.height);
    if w == 0 || h == 0 || usize::from(w) * usize::from(h) > MAX_PIXELS {
        return Err(format!(
            "the server's desktop is {w}x{h}, which is not a screen"
        ));
    }
    Ok((w, h))
}

fn image(size: DesktopSize, up: &impl Fn(Update)) -> Result<DecodedImage, String> {
    let (w, h) = screen(size)?;
    up(Update::Resize { w, h });
    Ok(DecodedImage::new(PixelFormat::RgbA32, w, h))
}

fn whole(img: &DecodedImage) -> InclusiveRectangle {
    InclusiveRectangle {
        left: 0,
        top: 0,
        right: img.width() - 1,
        bottom: img.height() - 1,
    }
}

fn union(a: Option<InclusiveRectangle>, b: InclusiveRectangle) -> InclusiveRectangle {
    match a {
        None => b,
        Some(a) => InclusiveRectangle {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        },
    }
}

/// Sends the pixels of `r` (clipped to the desktop), then [`Update::Done`].
fn flush(img: &DecodedImage, r: &InclusiveRectangle, up: &impl Fn(Update)) {
    let (iw, ih) = (img.width(), img.height());
    if r.left >= iw || r.top >= ih || r.left > r.right || r.top > r.bottom {
        return;
    }
    let (x, y) = (r.left, r.top);
    let w = r.right.min(iw - 1) - x + 1;
    let h = r.bottom.min(ih - 1) - y + 1;
    let (stride, data) = (img.stride(), img.data());
    let mut rgba = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
    for row in usize::from(y)..usize::from(y + h) {
        let at = row * stride + usize::from(x) * 4;
        rgba.extend_from_slice(&data[at..at + usize::from(w) * 4]);
    }
    for px in rgba.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    up(Update::Frame { x, y, w, h, rgba });
    up(Update::Done);
}

type Out = Vec<ActiveStageOutput>;

/// Offers our clipboard to the server: text when there is some, else nothing.
fn offer(stage: &mut ActiveStage, text: bool) -> Result<Out, String> {
    let Some(c) = stage.get_svc_processor_mut::<CliprdrClient>() else {
        return Ok(Vec::new());
    };
    let formats: &[ClipboardFormat] = if text {
        &[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]
    } else {
        &[]
    };
    let m = c.initiate_copy(formats).map_err(s)?;
    let frame = stage.process_svc_processor_messages(m).map_err(s)?;
    Ok(vec![ActiveStageOutput::ResponseFrame(frame)])
}

fn on_clip(
    stage: &mut ActiveStage,
    c: Clip,
    local: Option<&str>,
    up: &impl Fn(Update),
) -> Result<Out, String> {
    let text = ClipboardFormatId::CF_UNICODETEXT;
    let Some(cliprdr) = stage.get_svc_processor_mut::<CliprdrClient>() else {
        return Ok(Vec::new());
    };
    let m = match c {
        Clip::Formats => return offer(stage, local.is_some()),
        Clip::Copied(ids) if ids.contains(&text) => cliprdr.initiate_paste(text).map_err(s)?,
        Clip::Copied(_) => return Ok(Vec::new()),
        Clip::Wanted(id) => {
            let r = match local {
                Some(t) if id == text => OwnedFormatDataResponse::new_data(utf16_bytes(t)),
                _ => OwnedFormatDataResponse::new_error(),
            };
            cliprdr.submit_format_data(r).map_err(s)?
        }
        Clip::Data(d) => {
            up(Update::Clipboard(utf16_text(&d)));
            return Ok(Vec::new());
        }
    };
    let frame = stage.process_svc_processor_messages(m).map_err(s)?;
    Ok(vec![ActiveStageOutput::ResponseFrame(frame)])
}

async fn run(
    result: ConnectionResult,
    framed: TokioFramed<Tls>,
    mut rx: mpsc::UnboundedReceiver<Msg>,
    mut clip: mpsc::UnboundedReceiver<Clip>,
    clipboard: bool,
    acks: Arc<Semaphore>,
    up: Arc<impl Fn(Update) + Send + Sync>,
) -> Result<(), String> {
    let up = &*up;
    let activation = result.activation_factory;
    // start() checked the size and told the Pane.
    let (w, h) = (result.desktop_size.width, result.desktop_size.height);
    let mut img = DecodedImage::new(PixelFormat::RgbA32, w, h);
    let mut stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    let (stream, leftover) = framed.into_inner();
    let (r, w) = tokio::io::split(stream);
    let mut reader = TokioFramed::new_with_leftover(r, leftover);
    let mut writer = TokioFramed::new(w);
    let mut db = Database::new();
    let mut dirty: Option<InclusiveRectangle> = None;
    let mut local: Option<String> = None;
    loop {
        let out = tokio::select! {
            r = read(&mut reader) => {
                let (action, payload) = r.map_err(s)?;
                stage.process(&mut img, action, &payload, reader.last_read_at()).map_err(s)?
            }
            m = rx.recv() => match m {
                None | Some(Msg::Close) => {
                    let bye = stage.graceful_shutdown().map_err(s)?;
                    for o in bye {
                        if let ActiveStageOutput::ResponseFrame(f) = o {
                            let _ = tokio::time::timeout(Duration::from_secs(2), write(&mut writer, &f)).await;
                        }
                    }
                    return Ok(());
                }
                Some(Msg::Input(Input::Resize { w, h })) => {
                    // Display Control wants an even width; without it the Pane scales instead.
                    match stage.encode_resize(u32::from(side(w) & !1), u32::from(side(h)), None, None) {
                        Some(f) => vec![ActiveStageOutput::ResponseFrame(f.map_err(s)?)],
                        None => Vec::new(),
                    }
                }
                Some(Msg::Input(Input::Clipboard { text })) if clipboard => {
                    local = Some(text.chars().take(MAX_CLIPBOARD).collect());
                    offer(&mut stage, true)?
                }
                Some(Msg::Input(Input::ReleaseAll)) => {
                    let ev = db.release_all();
                    stage.process_fastpath_input(&mut img, &ev).map_err(s)?
                }
                Some(Msg::Input(i)) => {
                    let ev = db.apply(operations(&i));
                    stage.process_fastpath_input(&mut img, &ev).map_err(s)?
                }
            },
            Some(c) = clip.recv() => on_clip(&mut stage, c, local.as_deref(), up)?,
            p = acks.acquire(), if dirty.is_some() => {
                // Closed: the Session is closing, and its Close comes next.
                if let Ok(p) = p {
                    p.forget();
                    flush(&img, &dirty.take().expect("dirty"), up);
                } else {
                    dirty = None;
                }
                continue;
            }
        };
        for o in out {
            match o {
                ActiveStageOutput::ResponseFrame(f) => write(&mut writer, &f).await.map_err(s)?,
                ActiveStageOutput::GraphicsUpdate(r) => dirty = Some(union(dirty, r)),
                ActiveStageOutput::Terminate(reason) => {
                    return Err(format!(
                        "the server ended the session: {}",
                        reason.description()
                    ));
                }
                ActiveStageOutput::DeactivateAll => {
                    let size =
                        reactivate(&mut stage, &mut reader, &mut writer, &activation).await?;
                    img = image(size, up)?;
                    dirty = Some(whole(&img));
                }
                _ => {}
            }
        }
    }
}

/// The Deactivation-Reactivation Sequence a resize (or the server) starts: the desktop comes
/// back, perhaps at a new size.
type Reader = TokioFramed<tokio::io::ReadHalf<Tls>>;
type Writer = TokioFramed<tokio::io::WriteHalf<Tls>>;
type Boxed<'a, T> = std::pin::Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// The helpers box IronRDP's futures as Send with a named lifetime: rustc cannot prove them Send
// through their generic associated types inside the spawned task otherwise.
fn read(
    r: &mut Reader,
) -> Boxed<'_, std::io::Result<(ironrdp_pdu::Action, ironrdp_tokio::bytes::BytesMut)>> {
    Box::pin(r.read_pdu())
}

fn write<'a>(w: &'a mut Writer, f: &'a [u8]) -> Boxed<'a, std::io::Result<()>> {
    Box::pin(w.write_all(f))
}

async fn reactivate(
    stage: &mut ActiveStage,
    reader: &mut Reader,
    writer: &mut Writer,
    activation: &ironrdp_connector::connection_activation::ConnectionActivationFactory,
) -> Result<DesktopSize, String> {
    use ironrdp_connector::connection_activation::ConnectionActivationState;
    let mut seq = activation.create();
    let mut buf = ironrdp_core::WriteBuf::new();
    loop {
        let step: Boxed<'_, ConnectorResult<_>> = Box::pin(
            ironrdp_tokio::single_sequence_step_read(reader, &mut seq, &mut buf),
        );
        let written = step.await.map_err(s)?;
        if written.size().is_some() {
            write(writer, buf.filled()).await.map_err(s)?;
        }
        match seq.connection_activation_state() {
            ConnectionActivationState::Finalized {
                desktop_size,
                share_id,
                enable_server_pointer,
                pointer_software_rendering,
                static_channel_chunk_size,
                ..
            } => {
                if !stage.reactivate(
                    seq.io_channel_id(),
                    seq.user_channel_id(),
                    share_id,
                    enable_server_pointer,
                    pointer_software_rendering,
                    static_channel_chunk_size,
                ) {
                    return Err("the server reactivated with settings Terminax cannot use".into());
                }
                return Ok(desktop_size);
            }
            ConnectionActivationState::Redirected { .. } => {
                return Err(
                    "the server redirected the session, which Terminax does not follow".into(),
                );
            }
            _ => {}
        }
    }
}
