//! Build script of the desktop shell: declares the seventeen commands (three data commands, spec
//! `docs/specs/02-ui.md` section 5.3, six account commands, spec `docs/specs/03-auth-imap.md` section
//! 10.1, two app-password commands, spec `docs/specs/09-app-password.md` section 11, three scan commands, spec `docs/specs/04-scan.md` section 10, and three Trash move commands, spec
//! `docs/specs/07-trash.md` section 11.1) in the app manifest so the Tauri ACL is enforced, then runs the Tauri build.

fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "backend_init",
            "backend_query_level",
            "backend_node_detail",
            "account_list",
            "account_login_start",
            "account_login_status",
            "account_login_cancel",
            "account_folders",
            "account_logout",
            "account_login_app_password",
            "account_open_app_password_page",
            "scan_start",
            "scan_status",
            "scan_cancel",
            "trash_plan",
            "trash_batches",
            "trash_apply",
        ]),
    ))
    .expect("failed to run the Tauri build script");
}
