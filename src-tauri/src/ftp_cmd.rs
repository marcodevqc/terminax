//! Opening an FTP or FTPS Profile (ADR 0010): a File Session of its own, with no terminal.
//! Once open it is used through the same commands as an SFTP Session (`sftp_cmd`), and its
//! Transfers go through the same queue.

use std::sync::Arc;

use tauri::State;
use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::ftp::{self, Security, Target};
use terminax_core::profile::{Login, Protocol};
use terminax_core::remote::Remote;
use terminax_core::sftp::{FileSession, path_to_ui};
use terminax_core::ssh::{self, Failure, Field, Prompt};
use zeroize::Zeroizing;

use crate::Sessions;
use crate::route::{self, OpenOpts, TorState};
use crate::sftp_cmd::{Opened, Sftps};
use crate::ssh_cmd::{BurnerKeys, PendingKeys, Prompts, other, pending_key};
use crate::vault_cmd::{VaultState, password_key, remember_connection, save_secret};

/// Wrong passwords before the login gives up.
const TRIES: usize = 3;

/// `protocol`, `host` and `port` are what the Pane showed the user: a Profile changed since
/// is refused rather than reached. `accept_plain`: the user just accepted the plain-FTP warning.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn ftp_open(
    sessions: State<'_, Sessions>,
    sftps: State<'_, Sftps>,
    vault: State<'_, VaultState>,
    pending: State<'_, PendingKeys>,
    prompts: State<'_, Prompts>,
    tor: State<'_, TorState>,
    profile_id: String,
    protocol: Protocol,
    host: String,
    port: u16,
    accept_plain: bool,
    burner_keys: State<'_, BurnerKeys>,
    opts: Option<OpenOpts>,
    on_event: Channel<InvokeResponseBody>,
) -> Result<Opened, Failure> {
    let opts = opts.unwrap_or_default();
    let burner = opts.burner;
    // Everything from one look at the Vault, under its lock (see `Prompts::watch`).
    let (p, saved, known, plan, (epoch, mut locked)) = {
        let open = vault.open.lock().unwrap();
        let v = open
            .as_ref()
            .ok_or_else(|| other("Unlock the Vault to connect"))?;
        let p = v
            .store
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| other("This Profile no longer exists"))?;
        if !p.protocol.is_ftp() {
            return Err(other("This Profile does not use FTP"));
        }
        if (p.protocol, p.host.as_str(), p.port) != (protocol, host.as_str(), port) {
            return Err(other(
                "This Profile changed: close the Tab and open it again",
            ));
        }
        // The warning is enforced here, not only shown: nothing goes out in the clear unasked.
        if p.protocol == Protocol::Ftp && !p.plain_ok && !accept_plain {
            return Err(other(
                "Plain FTP is not encrypted: accept the warning to connect",
            ));
        }
        let saved = v
            .store
            .secrets
            .get(&password_key(&p.id))
            .map(|s| Zeroizing::new(s.clone()));
        let known = v
            .store
            .known_hosts
            .iter()
            .find(|k| k.host == p.host && k.port == p.port && k.is_tls())
            .cloned()
            .or_else(|| {
                burner
                    .then(|| burner_keys.find(&p.host, p.port, true))
                    .flatten()
            })
            .map(|k| k.key);
        let plan = route::plan(&v.store, &p, opts.tor_once);
        (p, saved, known, plan, prompts.watch())
    };
    let mut forget = crate::ssh_cmd::Forget {
        keys: &burner_keys,
        hosts: if burner {
            vec![(p.host.clone(), p.port)]
        } else {
            vec![]
        },
        keep: false,
    };
    let security = match p.protocol {
        Protocol::FtpsExplicit => Security::Explicit,
        Protocol::FtpsImplicit => Security::Implicit,
        _ => Security::None,
    };
    let anonymous = p.logins.contains(&Login::Anonymous);
    let ask = prompts.prompter(on_event.clone(), epoch, !burner);
    let (via, keep) = route::via(&plan, &tor, &ask, !burner, &on_event).await?;
    let hop = format!("{}@{}", p.user, p.host);

    let mut password = saved;
    let mut error = None;
    let mut save = false;
    let mut session = None;
    for _ in 0..TRIES {
        let pw = match (&password, anonymous) {
            (_, true) => Zeroizing::new(String::new()),
            (Some(pw), _) => pw.clone(),
            (None, _) => {
                let a = ask(Prompt {
                    hop: hop.clone(),
                    title: format!("Password for {hop}"),
                    instructions: String::new(),
                    fields: vec![Field {
                        label: "Password".into(),
                        echo: false,
                    }],
                    offer_save: true,
                    error: error.take(),
                })
                .await
                .ok_or(Failure::Cancelled)?;
                save = a.save;
                a.values.into_iter().next().unwrap_or_default()
            }
        };
        let target = Target {
            host: p.host.clone(),
            port: p.port,
            security,
            user: (!anonymous).then(|| p.user.clone()),
            password: pw.clone(),
            known: known.clone(),
            via: via.clone(),
        };
        let mut task = ssh::runtime().spawn(ftp::connect(target));
        // Locking the Vault drops the login and the password it holds, whatever step it is at.
        let r = tokio::select! {
            r = &mut task => r.map_err(|e| other(e.to_string()))?,
            _ = locked.changed() => {
                task.abort();
                return Err(Failure::Cancelled);
            }
        };
        match r {
            Ok(s) => {
                session = Some((s, pw));
                break;
            }
            Err(Failure::AuthFailed { detail }) if !anonymous => {
                error = Some(if password.is_some() {
                    "The saved password was not accepted".to_string()
                } else {
                    format!("Not accepted: {detail}")
                });
                password = None;
            }
            Err(f) => {
                if let Failure::UnknownHost {
                    host,
                    port,
                    key,
                    fingerprint,
                    ..
                } = &f
                {
                    pending
                        .0
                        .lock()
                        .unwrap()
                        .insert(pending_key(host, *port, fingerprint), key.clone());
                    forget.keep = true;
                }
                return Err(f);
            }
        }
    }
    let (s, pw) = session.ok_or_else(|| Failure::AuthFailed {
        detail: error.unwrap_or_else(|| "the password was not accepted".into()),
    })?;
    if save && !burner {
        // Only if the Profile still points where this password was just accepted.
        let _ = save_secret(&vault, password_key(&p.id), &pw, |e| {
            e.profiles.iter().any(|q| {
                q.id == p.id
                    && q.protocol == p.protocol
                    && q.host == p.host
                    && q.port == p.port
                    && q.user == p.user
            })
        });
    }
    // A Burner's trusted key goes when `forget` drops.
    if !burner {
        route::keep(&vault, &plan, keep);
    }
    let home = ssh::runtime()
        .spawn(async move {
            let home = s.realpath(b".").await;
            (s, home)
        })
        .await
        .map_err(|e| other(e.to_string()))?;
    let (s, home) = (home.0, home.1.map_err(|e| other(e.to_string()))?);
    // The Session is up even if this fails; it only orders the command palette.
    if !burner {
        let _ = remember_connection(&vault, &profile_id);
    }
    let scheme = match security {
        Security::None => "ftp",
        _ => "ftps",
    };
    let user = if anonymous { "anonymous" } else { &p.user };
    let dest = format!("{scheme}://{user}@{}:{}", p.host, p.port);
    // Under the Vault's lock: a lock that came after the login finished still wins.
    let _open = vault.open.lock().unwrap();
    if *locked.borrow() != epoch {
        return Err(Failure::Cancelled);
    }
    let no_chmod = (s.can_chmod() == Some(false)).then_some(ftp::NO_CHMOD);
    let id = sftps.add(&sessions, (0, Arc::new(Remote::Ftp(s)), dest));
    if burner {
        sessions.burner.lock().unwrap().insert(id);
    }
    Ok(Opened {
        id,
        home: path_to_ui(&home),
        no_chmod,
    })
}
