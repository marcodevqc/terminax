//! A Profile's Proxy Route as a dial plan (ADR 0013): the SOCKS5 password comes from the Vault
//! or is asked for, the Tor client is the app's one (ADR 0014), started on its first use.

use std::sync::Arc;

use tauri::ipc::{Channel, InvokeResponseBody};
use terminax_core::net::Via;
use terminax_core::profile::{Profile, Route};
use terminax_core::ssh::{Failure, Field, Prompt, Prompter};
use terminax_core::vault::Store;
use zeroize::Zeroizing;

use crate::vault_cmd::{VaultState, save_secret};

/// How the UI asks a Session to open, beyond the Profile.
#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct OpenOpts {
    /// Through Tor this once, whatever the Profile's own route says.
    pub tor_once: bool,
    /// A Burner Session (ADR 0015): it saves nothing and leaves no history.
    pub burner: bool,
    /// A Burner quick connect's host, never saved; used instead of a Vault Profile.
    pub adhoc: Option<Profile>,
}

impl OpenOpts {
    /// The quick-connect Profile, checked as a saved one would be. Only a Burner Session may
    /// have one, and it goes to its host alone: no Jump Host, no key from the Vault.
    pub(crate) fn adhoc(
        &self,
        protocol: terminax_core::profile::Protocol,
    ) -> Result<Option<Profile>, Failure> {
        let Some(p) = &self.adhoc else {
            return Ok(None);
        };
        let no = |m: &str| Failure::Other { reason: m.into() };
        if !self.burner {
            return Err(no("Only a Burner Session connects without a Profile"));
        }
        if p.protocol != protocol || p.jump.is_some() || p.key.is_some() || !p.forwards.is_empty() {
            return Err(no("A quick connect goes straight to its host"));
        }
        p.validate().map_err(|e| no(&crate::ssh_cmd::reason(e)))?;
        // Its own id, never one a saved Profile has: nothing in the Vault is filed under it.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(Some(Profile {
            id: format!("quick-connect:{n}"),
            ..p.clone()
        }))
    }
}

/// The app's Tor client, which touches no file until a Tor route is dialled.
pub struct TorState(pub terminax_tor::Tor);

/// What opening a Session needs to know about its route, read under the Vault's lock.
pub(crate) struct Plan {
    profile: String,
    /// The Tor isolation token: the destination Profile's id, even when the route is a Jump
    /// Host's, so destinations behind one Jump Host never share a circuit (ADR 0014).
    pub(crate) isolation: String,
    pub(crate) route: Route,
    saved: Option<Zeroizing<String>>,
}

/// `tor_once` sends this one Session through Tor, whatever the Profile's own route says.
pub(crate) fn plan(store: &Store, p: &Profile, tor_once: bool) -> Plan {
    let route = if tor_once {
        Route::Tor
    } else {
        p.route.clone()
    };
    Plan {
        profile: p.id.clone(),
        isolation: p.id.clone(),
        saved: route
            .password_key(&p.id)
            .and_then(|k| store.secrets.get(&k))
            .map(|s| Zeroizing::new(s.clone())),
        route,
    }
}

/// A password the user typed and asked to keep.
pub(crate) struct Keep(Zeroizing<String>);

/// How to reach the host. A SOCKS5 login with no saved password asks for one; Tor's bootstrap
/// progress goes to the Session's channel. `offer_save` is off for Burner Sessions.
pub(crate) async fn via(
    plan: &Plan,
    tor: &TorState,
    ask: &Prompter,
    offer_save: bool,
    events: &Channel<InvokeResponseBody>,
) -> Result<(Via, Option<Keep>), Failure> {
    Ok(match &plan.route {
        Route::Direct => (Via::Direct, None),
        Route::Socks5 {
            host, port, user, ..
        } if user.is_empty() => (
            Via::Socks5 {
                host: host.clone(),
                port: *port,
                login: None,
            },
            None,
        ),
        Route::Socks5 {
            host, port, user, ..
        } => {
            let (pw, keep) = match &plan.saved {
                Some(pw) => (pw.clone(), false),
                None => {
                    let a = ask(Prompt {
                        hop: format!("{user}@{host}"),
                        title: format!("Password for the SOCKS5 proxy {host}:{port}"),
                        instructions: String::new(),
                        fields: vec![Field {
                            label: "Password".into(),
                            echo: false,
                        }],
                        offer_save,
                        error: None,
                    })
                    .await
                    .ok_or(Failure::Cancelled)?;
                    let keep = a.save && offer_save;
                    (a.values.into_iter().next().unwrap_or_default(), keep)
                }
            };
            (
                Via::Socks5 {
                    host: host.clone(),
                    port: *port,
                    login: Some((user.clone(), pw.clone())),
                },
                keep.then_some(Keep(pw)),
            )
        }
        Route::Tor => {
            let ch = events.clone();
            (
                Via::Tor {
                    client: Arc::new(tor.0.clone()),
                    isolation: plan.isolation.clone(),
                    progress: Arc::new(move |percent, phase| {
                        let _ = ch.send(InvokeResponseBody::Json(
                            serde_json::json!({ "tor": { "percent": percent, "phase": phase } })
                                .to_string(),
                        ));
                    }),
                },
                None,
            )
        }
    })
}

/// Once the proxy accepted it: only if the Profile still uses that proxy and user.
pub(crate) fn keep(vault: &VaultState, plan: &Plan, k: Option<Keep>) {
    if let (Some(Keep(pw)), Some(key)) = (k, plan.route.password_key(&plan.profile)) {
        let _ = save_secret(vault, key, &pw, |e| {
            e.profiles
                .iter()
                .any(|q| q.id == plan.profile && q.route == plan.route)
        });
    }
}
