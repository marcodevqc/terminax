//! Thin Tauri layer: commands plus one raw byte channel per Session. Logic lives in terminax-core.

mod edit_cmd;
mod ftp_cmd;
mod import_cmd;
mod route;
mod sftp_cmd;
mod ssh_cmd;
mod stats_cmd;
mod transfer_cmd;
mod vault_cmd;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, Manager, State};
use terminax_core::config::{self, Config, Loaded};
use terminax_core::flow::Flow;
use terminax_core::local::{LocalShell, ShellSpec};
use terminax_core::session::{Event, Size, TerminalSession};
use terminax_core::theme::{self, Format, Theme};

type CmdResult<T> = Result<T, String>;

#[derive(Default)]
pub(crate) struct Sessions {
    pub(crate) next: AtomicU32,
    // shortcut: one lock for all Sessions; per-Session locks if write contention ever shows up.
    pub(crate) live: Mutex<HashMap<u32, Box<dyn TerminalSession>>>,
    /// SSH Sessions' connections, for SFTP, with the server each reaches (`user@host:port`).
    pub(crate) links: Mutex<HashMap<u32, (terminax_core::ssh::Link, String)>>,
    /// SSH Sessions' Port Forwards; dropping them closes their listeners.
    pub(crate) forwards: Mutex<HashMap<u32, Arc<terminax_core::ssh::forward::Forwards>>>,
    /// Burner Sessions (ADR 0015) and Burner FTP File Sessions: nothing about them is kept.
    pub(crate) burner: Mutex<std::collections::HashSet<u32>>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
fn session_open(
    sessions: State<'_, Sessions>,
    shell: ShellSpec,
    cols: u16,
    rows: u16,
    on_event: Channel<InvokeResponseBody>,
) -> CmdResult<u32> {
    let id = sessions.next.fetch_add(1, Ordering::Relaxed) + 1;
    let sh = LocalShell::spawn(
        &shell,
        Size { cols, rows },
        Arc::new(Flow::default()),
        move |e| {
            // Data goes out as raw bytes (an ArrayBuffer in JS); Exit as a small JSON object.
            let _ = match e {
                Event::Data(d) => on_event.send(InvokeResponseBody::Raw(d)),
                Event::Exit(code) => on_event.send(InvokeResponseBody::Json(
                    serde_json::json!({ "exit": code }).to_string(),
                )),
            };
        },
    )
    .map_err(err)?;
    sessions.live.lock().unwrap().insert(id, Box::new(sh));
    Ok(id)
}

fn with_session<T>(
    s: &Sessions,
    id: u32,
    f: impl FnOnce(&mut Box<dyn TerminalSession>) -> CmdResult<T>,
) -> CmdResult<T> {
    let mut live = s.live.lock().unwrap();
    let sess = live
        .get_mut(&id)
        .ok_or_else(|| format!("no session {id}"))?;
    f(sess)
}

/// Input arrives as a raw request body (Uint8Array in JS) with the Session id in a header,
/// so keystrokes and pastes are never re-encoded as JSON.
#[tauri::command]
fn session_write(sessions: State<'_, Sessions>, request: Request<'_>) -> CmdResult<()> {
    let id: u32 = request
        .headers()
        .get("x-session")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or("missing x-session header")?;
    let InvokeBody::Raw(data) = request.body() else {
        return Err("session_write expects a raw body".into());
    };
    with_session(&sessions, id, |s| s.write(data).map_err(err))
}

#[tauri::command]
fn session_resize(sessions: State<'_, Sessions>, id: u32, cols: u16, rows: u16) -> CmdResult<()> {
    with_session(&sessions, id, |s| {
        s.resize(Size { cols, rows }).map_err(err)
    })
}

#[tauri::command]
fn session_ack(sessions: State<'_, Sessions>, id: u32, bytes: usize) -> CmdResult<()> {
    with_session(&sessions, id, |s| {
        s.ack(bytes);
        Ok(())
    })
}

#[tauri::command]
fn session_close(
    sessions: State<'_, Sessions>,
    sftps: State<'_, sftp_cmd::Sftps>,
    stats: State<'_, stats_cmd::StatsRuns>,
    edits: State<'_, edit_cmd::Edits>,
    id: u32,
) {
    stats.stop(id);
    sessions.links.lock().unwrap().remove(&id);
    sessions.forwards.lock().unwrap().remove(&id);
    sessions.burner.lock().unwrap().remove(&id);
    for sftp in sftps.drop_session(id) {
        edits.close_sftp(sftp);
    }
    if let Some(mut s) = sessions.live.lock().unwrap().remove(&id) {
        s.close();
    }
}

fn config_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path().app_config_dir().map_err(err)
}

#[tauri::command]
fn config_load(app: AppHandle) -> CmdResult<Loaded> {
    Ok(config::load(&config_dir(&app)?.join("config.toml")))
}

#[tauri::command]
fn config_save(app: AppHandle, config: Config) -> CmdResult<()> {
    config::save(&config_dir(&app)?.join("config.toml"), &config).map_err(err)
}

fn themes_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(config_dir(app)?.join("themes"))
}

#[tauri::command]
fn themes_list(app: AppHandle) -> CmdResult<Vec<Theme>> {
    let mut all = theme::builtins();
    if let Ok(entries) = std::fs::read_dir(themes_dir(&app)?) {
        let mut user: Vec<Theme> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| std::fs::read(e.path()).ok())
            // A hand-edited, broken user theme is skipped rather than breaking the list.
            .filter_map(|b| serde_json::from_slice::<Theme>(&b).ok()?.normalized().ok())
            .collect();
        user.sort_by(|a, b| a.name.cmp(&b.name));
        all.extend(user);
    }
    Ok(all)
}

#[tauri::command]
fn theme_import(app: AppHandle, file_name: String, data: Vec<u8>) -> CmdResult<Theme> {
    let format = Format::from_filename(&file_name)
        .ok_or("Unsupported file. Use .itermcolors, Windows Terminal .json, or base16 .yaml")?;
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name.as_str(), |(s, _)| s);
    let mut t = theme::import(format, &data, stem).map_err(err)?;
    if theme::builtins().iter().any(|b| b.id == t.id) {
        t.id = format!("{}-imported", t.id);
    }
    let json = serde_json::to_vec_pretty(&t).map_err(err)?;
    // `t.id` is a slug (ASCII alphanumerics and '-'), so it is safe as a file name.
    terminax_core::fsutil::write_atomic(&themes_dir(&app)?.join(format!("{}.json", t.id)), &json)
        .map_err(err)?;
    Ok(t)
}

#[tauri::command]
fn theme_delete(app: AppHandle, id: String) -> CmdResult<()> {
    if theme::slug(&id) != id {
        return Err("invalid theme id".into());
    }
    std::fs::remove_file(themes_dir(&app)?.join(format!("{id}.json"))).map_err(err)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(Sessions::default())
        .manage(edit_cmd::Edits::default())
        .manage(vault_cmd::VaultState::default())
        .manage(ssh_cmd::PendingKeys::default())
        .manage(ssh_cmd::BurnerKeys::default())
        .manage(ssh_cmd::Prompts::default())
        .manage(sftp_cmd::Sftps::default())
        .manage(transfer_cmd::Transfers::default())
        .manage(import_cmd::Imports::default())
        .manage(stats_cmd::StatsRuns::default())
        .setup(|app| {
            // Tor starts on its first use (ADR 0014); this only names its folder.
            let dir = app.path().app_data_dir()?.join("tor");
            app.manage(route::TorState(terminax_tor::Tor::new(dir)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            session_open,
            session_write,
            session_resize,
            session_ack,
            session_close,
            config_load,
            config_save,
            themes_list,
            theme_import,
            theme_delete,
            vault_cmd::vault_status,
            vault_cmd::vault_create,
            vault_cmd::vault_unlock,
            vault_cmd::vault_unlock_keychain,
            vault_cmd::vault_lock,
            vault_cmd::vault_change_password,
            vault_cmd::vault_set_keychain,
            vault_cmd::profiles_list,
            vault_cmd::workspace_load,
            vault_cmd::workspace_save,
            vault_cmd::snippets_list,
            vault_cmd::snippets_save,
            vault_cmd::rules_list,
            vault_cmd::rules_save,
            ssh_cmd::telnet_open,
            vault_cmd::profile_save,
            vault_cmd::profile_set_plain_ok,
            vault_cmd::profile_delete,
            ssh_cmd::ssh_open,
            ssh_cmd::known_host_trust,
            ssh_cmd::forward_add,
            ssh_cmd::forward_remove,
            ssh_cmd::forward_set,
            ssh_cmd::forward_list,
            ssh_cmd::ssh_prompt_answer,
            sftp_cmd::sftp_open,
            ftp_cmd::ftp_open,
            import_cmd::import_preview,
            import_cmd::import_apply,
            stats_cmd::stats_start,
            stats_cmd::stats_pause,
            stats_cmd::stats_resume,
            stats_cmd::stats_stop,
            sftp_cmd::sftp_close,
            sftp_cmd::sftp_list,
            sftp_cmd::sftp_stat,
            sftp_cmd::sftp_realpath,
            sftp_cmd::sftp_rename,
            sftp_cmd::sftp_mkdir,
            sftp_cmd::sftp_chmod,
            sftp_cmd::sftp_remove,
            sftp_cmd::sftp_count,
            sftp_cmd::sftp_remove_tree,
            transfer_cmd::transfer_subscribe,
            transfer_cmd::transfer_attach,
            transfer_cmd::transfer_set_limit,
            transfer_cmd::transfer_add,
            transfer_cmd::transfer_pause,
            transfer_cmd::transfer_resume,
            transfer_cmd::transfer_retry,
            transfer_cmd::transfer_cancel,
            transfer_cmd::transfer_answer,
            transfer_cmd::transfer_clear,
            transfer_cmd::transfer_items,
            transfer_cmd::transfers_keep,
            transfer_cmd::transfers_kept,
            transfer_cmd::transfers_restore,
            transfer_cmd::transfers_forget,
            vault_cmd::keys_list,
            vault_cmd::recent_profiles,
            vault_cmd::key_import,
            vault_cmd::key_add_file,
            vault_cmd::key_generate,
            vault_cmd::key_delete,
            edit_cmd::edit_subscribe,
            edit_cmd::edit_open,
            edit_cmd::edit_answer,
            edit_cmd::edit_stop,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Terminax")
        .run(|app, event| {
            // Edited copies never outlive the app.
            if let tauri::RunEvent::Exit = event {
                app.state::<edit_cmd::Edits>().wipe();
            }
        });
}
