//! Logging in: the Profile's methods in order. Anything the user must type (password, key
//! passphrase, keyboard-interactive answers) goes through one [`Prompter`], answered while
//! the connection waits, so multi-step logins (password then a one-time code) work.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use russh::AgentAuthError;
use russh::client::{self, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey};
use zeroize::Zeroizing;

use super::{Checker, Failure};
use crate::keys::{self, Unlock};
use crate::profile::Login;

/// A question for the user. `echo: false` fields are masked.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    /// The server this is for, `user@host`: a Jump Host or the destination.
    pub hop: String,
    pub title: String,
    pub instructions: String,
    pub fields: Vec<Field>,
    /// Offer "Save in the Vault".
    pub offer_save: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Field {
    pub label: String,
    pub echo: bool,
}

pub struct Answer {
    pub values: Vec<Zeroizing<String>>,
    pub save: bool,
}

/// Asks the user; `None` means they cancelled.
pub type Prompter =
    Arc<dyn Fn(Prompt) -> Pin<Box<dyn Future<Output = Option<Answer>> + Send>> + Send + Sync>;

/// A private key for `Login::Key`: its OpenSSH text, from the Vault or read from disk.
pub struct KeyMaterial {
    pub id: String,
    pub name: String,
    pub text: Zeroizing<String>,
    /// A passphrase saved in the Vault, tried before asking.
    pub passphrase: Option<Zeroizing<String>>,
}

/// Secrets the user asked to save, for the caller to put in the Vault.
pub enum Save {
    Password(Zeroizing<String>),
    Passphrase {
        key_id: String,
        value: Zeroizing<String>,
    },
}

pub struct Creds {
    pub user: String,
    pub methods: Vec<Login>,
    pub password: Option<Zeroizing<String>>,
    pub key: Option<KeyMaterial>,
    /// Unix socket of the agent; `None` uses `SSH_AUTH_SOCK` (the pipe or Pageant on Windows).
    pub agent_socket: Option<std::path::PathBuf>,
    pub prompter: Prompter,
    /// `user@host`, for prompt titles.
    pub label: String,
}

enum Outcome {
    Done,
    /// Refused, partly accepted, or not possible; the reason is shown if nothing works.
    Next(String),
}

pub fn method_name(m: Login) -> &'static str {
    match m {
        Login::Password => "password",
        Login::Key => "private key",
        Login::Agent => "SSH agent",
        Login::KeyboardInteractive => "keyboard-interactive",
        Login::Anonymous => "anonymous",
    }
}

fn net(e: impl std::fmt::Display) -> Failure {
    Failure::Unreachable {
        reason: e.to_string(),
    }
}

type Session = client::Handle<Checker>;

pub(super) async fn login(s: &mut Session, mut c: Creds) -> Result<(Login, Vec<Save>), Failure> {
    let mut saves = Vec::new();
    let mut notes = Vec::new();
    for m in c.methods.clone() {
        let outcome = match m {
            Login::Password => password(s, &mut c, &mut saves).await?,
            Login::Key => key(s, &mut c, &mut saves).await?,
            Login::Agent => agent(s, &c).await?,
            Login::KeyboardInteractive => interactive(s, &c).await?,
            // Refused by `Profile::validate` for SSH; never tried.
            Login::Anonymous => Outcome::Next("not an SSH login".into()),
        };
        match outcome {
            Outcome::Done => return Ok((m, saves)),
            Outcome::Next(why) => notes.push(format!("{}: {why}", method_name(m))),
        }
    }
    Err(Failure::AuthFailed {
        detail: notes.join("; "),
    })
}

async fn ask(c: &Creds, p: Prompt) -> Result<Answer, Failure> {
    (c.prompter)(p).await.ok_or(Failure::Cancelled)
}

const TRIES: usize = 3;

async fn password(
    s: &mut Session,
    c: &mut Creds,
    saves: &mut Vec<Save>,
) -> Result<Outcome, Failure> {
    let mut error = None;
    for _ in 0..TRIES {
        let (pw, save) = match c.password.take() {
            Some(p) => (p, None),
            None => {
                let mut a = ask(
                    c,
                    Prompt {
                        hop: c.label.clone(),
                        title: format!("Password for {}", c.label),
                        instructions: String::new(),
                        fields: vec![Field {
                            label: "Password".into(),
                            echo: false,
                        }],
                        offer_save: true,
                        error: error.take(),
                    },
                )
                .await?;
                (a.values.pop().unwrap_or_default(), Some(a.save))
            }
        };
        match s
            .authenticate_password(c.user.clone(), pw.as_str())
            .await
            .map_err(net)?
        {
            client::AuthResult::Success => {
                if save == Some(true) {
                    saves.push(Save::Password(pw));
                }
                return Ok(Outcome::Done);
            }
            client::AuthResult::Failure {
                partial_success: true,
                ..
            } => return Ok(Outcome::Next("accepted, but the server wants more".into())),
            client::AuthResult::Failure { .. } => {
                error = Some(match save {
                    None => "The saved password was refused.".to_owned(),
                    Some(_) => "The server refused this password.".to_owned(),
                });
            }
        }
    }
    Ok(Outcome::Next("refused".into()))
}

/// RSA keys sign with the best hash the server allows; others have one signature scheme.
async fn hash_for(s: &Session, key: &PublicKey) -> Result<Option<HashAlg>, Failure> {
    if !key.algorithm().is_rsa() {
        return Ok(None);
    }
    Ok(s.best_supported_rsa_hash().await.map_err(net)?.flatten())
}

async fn key(s: &mut Session, c: &mut Creds, saves: &mut Vec<Save>) -> Result<Outcome, Failure> {
    let Some(mut km) = c.key.take() else {
        return Ok(Outcome::Next("no key chosen in the Profile".into()));
    };
    let mut pass = km.passphrase.take();
    let mut typed_save = None;
    let mut tries = 0;
    let key = loop {
        let why =
            match keys::unlock(&km.text, pass.as_deref().map(String::as_str)).map_err(|e| {
                Failure::Other {
                    reason: e.to_string(),
                }
            })? {
                Ok(k) => break k,
                Err(Unlock::NeedPassphrase) => None,
                Err(Unlock::WrongPassphrase) => Some(match typed_save {
                    None => "The saved passphrase did not unlock this key.",
                    Some(_) => "Wrong passphrase.",
                }),
            };
        if tries == TRIES {
            return Ok(Outcome::Next("wrong passphrase".into()));
        }
        tries += 1;
        let mut a = ask(
            c,
            Prompt {
                hop: c.label.clone(),
                title: format!("Passphrase for the key {}", km.name),
                instructions: String::new(),
                fields: vec![Field {
                    label: "Passphrase".into(),
                    echo: false,
                }],
                offer_save: true,
                error: why.map(str::to_owned),
            },
        )
        .await?;
        pass = a.values.pop();
        typed_save = Some(a.save);
    };
    let hash = hash_for(s, key.public_key()).await?;
    let r = s
        .authenticate_publickey(
            c.user.clone(),
            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
        )
        .await
        .map_err(net)?;
    if !r.success() {
        return Ok(Outcome::Next("the server did not accept this key".into()));
    }
    if let (Some(true), Some(value)) = (typed_save, pass) {
        saves.push(Save::Passphrase {
            key_id: std::mem::take(&mut km.id),
            value,
        });
    }
    Ok(Outcome::Done)
}

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// An agent that answers, with the keys it holds. A socket or pipe that is there but does not
/// answer (a stopped agent service) counts as no agent, so the next method is tried.
async fn connect_agent(socket: Option<&std::path::Path>) -> Option<(Agent, Vec<AgentIdentity>)> {
    async fn ask(a: Option<Agent>) -> Option<(Agent, Vec<AgentIdentity>)> {
        let mut a = a?;
        let ids = a.request_identities().await.ok()?;
        Some((a, ids))
    }
    #[cfg(unix)]
    {
        let a = match socket {
            Some(p) => AgentClient::connect_uds(p).await.ok(),
            None => AgentClient::connect_env().await.ok(),
        };
        ask(a.map(AgentClient::dynamic)).await
    }
    #[cfg(windows)]
    {
        let pipe = socket.map_or(std::ffi::OsStr::new(r"\\.\pipe\openssh-ssh-agent"), |p| {
            p.as_os_str()
        });
        if let Some(found) = ask(AgentClient::connect_named_pipe(pipe)
            .await
            .ok()
            .map(AgentClient::dynamic))
        .await
        {
            return Some(found);
        }
        if socket.is_some() {
            return None;
        }
        ask(AgentClient::connect_pageant()
            .await
            .ok()
            .map(AgentClient::dynamic))
        .await
    }
}

async fn agent(s: &mut Session, c: &Creds) -> Result<Outcome, Failure> {
    let Some((mut agent, ids)) = connect_agent(c.agent_socket.as_deref()).await else {
        return Ok(Outcome::Next("no agent is running".into()));
    };
    if ids.is_empty() {
        return Ok(Outcome::Next("the agent holds no keys".into()));
    }
    // Servers allow a few attempts in total (OpenSSH: 6); keep some for later methods.
    for id in ids.iter().take(4) {
        let key = id.public_key().into_owned();
        let hash = hash_for(s, &key).await?;
        match s
            .authenticate_publickey_with(c.user.clone(), key, hash, &mut agent)
            .await
        {
            Ok(r) if r.success() => return Ok(Outcome::Done),
            Ok(_) => {}
            // The agent would not sign with this key (refused, or a confirm prompt said no).
            Err(AgentAuthError::Key(_)) => {}
            Err(e @ AgentAuthError::Send(_)) => return Err(net(e)),
        }
    }
    Ok(Outcome::Next(
        "the server accepted none of the agent's keys".into(),
    ))
}

async fn interactive(s: &mut Session, c: &Creds) -> Result<Outcome, Failure> {
    let mut r = s
        .authenticate_keyboard_interactive_start(c.user.clone(), None)
        .await
        .map_err(net)?;
    // Each round is one screen of prompts; a server asking forever is cut off.
    for _ in 0..10 {
        r = match r {
            KeyboardInteractiveAuthResponse::Success => return Ok(Outcome::Done),
            KeyboardInteractiveAuthResponse::Failure { .. } => {
                return Ok(Outcome::Next("refused".into()));
            }
            KeyboardInteractiveAuthResponse::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                let answers = if prompts.is_empty() {
                    Vec::new()
                } else {
                    let a = ask(
                        c,
                        Prompt {
                            hop: c.label.clone(),
                            title: if name.trim().is_empty() {
                                format!("{} asks", c.label)
                            } else {
                                name
                            },
                            instructions,
                            fields: prompts
                                .into_iter()
                                .map(|p| Field {
                                    label: p.prompt,
                                    echo: p.echo,
                                })
                                .collect(),
                            offer_save: false,
                            error: None,
                        },
                    )
                    .await?;
                    a.values.iter().map(|v| v.to_string()).collect()
                };
                s.authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(net)?
            }
        };
    }
    Ok(Outcome::Next("too many rounds of questions".into()))
}
