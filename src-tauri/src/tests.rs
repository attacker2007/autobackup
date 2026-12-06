#[cfg(test)]
mod tests {
    use crate::db::Database;
    use crate::engine::nearby::{decrypt_full_bundle, encrypt_full_bundle, FullConfigPayload};
    use crate::engine::pairing::{export_pairing_bundle, import_pairing_bundle};
    use crate::engine::rcd::{
        is_already_compressed, normalize_local_path, rename_remote_in_ini, zip_directory,
    };
    use crate::models::{CreateJobInput, TransferMode, TransferRun};
    use crate::plugins::PluginHost;
    use crate::scheduler::{compute_next_run, validate_cron};
    use crate::updater::is_newer_semver;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("autobackup_test_{prefix}_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn db_crud_backup_and_analytics() {
        let dir = temp_dir("db");
        let db_path = dir.join("autobackup_v3.db");
        let db = Database::open(&db_path).expect("DB should open");

        let job = db
            .create_job(
                CreateJobInput {
                    name: "Photos Sync".into(),
                    source_remote: "local".into(),
                    source_path: "/tmp/photos".into(),
                    dest_remote: "pcloud".into(),
                    dest_path: "Photos".into(),
                    mode: TransferMode::Sync,
                    schedule_cron: "0 2 * * *".into(),
                    enabled: true,
                    transfers: Some(8),
                    checkers: Some(16),
                    bw_limit: Some("25M".into()),
                    backup_dir: Some("_versions".into()),
                    zip_before_upload: Some(true),
                },
                compute_next_run("0 2 * * *"),
            )
            .expect("Job should be created");

        assert_eq!(job.backup_dir, "_versions");
        assert!(job.zip_before_upload);
        assert!(job.next_run_at.is_some());
        assert_eq!(db.list_jobs().unwrap().len(), 1);

        let run = TransferRun {
            id: Uuid::new_v4().to_string(),
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: "sync".into(),
            source_label: "/tmp/photos".into(),
            dest_label: "pcloud:Photos".into(),
            status: "success".into(),
            bytes_transferred: 1024 * 1024 * 50,
            files_transferred: 42,
            avg_speed_bps: 10_000_000.0,
            peak_speed_bps: 18_000_000.0,
            duration_ms: 5200,
            error_message: None,
            started_at: chrono::Utc::now().to_rfc3339(),
            finished_at: Some(chrono::Utc::now().to_rfc3339()),
        };
        db.insert_run(&run).unwrap();

        let stats = db.get_analytics(14).unwrap();
        assert_eq!(stats.total_runs, 1);
        assert_eq!(stats.total_files_all_time, 42);
        assert!((stats.success_rate - 100.0).abs() < 0.01);

        // Re-opening should create a .db.bak safety snapshot
        drop(db);
        let _db2 = Database::open(&db_path).expect("DB should re-open cleanly");
        assert!(db_path.with_extension("db.bak").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_cron_schedule_computes_future_time() {
        for expr in [
            "*/15 * * * *",
            "0 * * * *",
            "0 2 * * *",
            "0 3 * * 0",
            "0 3 * * 7",
            "0 9 * * 1-5",
            "0 9 * * 0,6",
        ] {
            let next = compute_next_run(expr);
            assert!(next.is_some(), "Expected valid next run for '{expr}'");
            let dt = chrono::DateTime::parse_from_rfc3339(&next.unwrap()).unwrap();
            assert!(dt.with_timezone(&chrono::Utc) > chrono::Utc::now());
        }
        assert!(compute_next_run("").is_none());
        assert!(validate_cron("not a cron").is_err());
        assert!(validate_cron("").unwrap().is_none());
    }

    #[test]
    fn interrupted_run_recovery_and_failure_tracking() {
        let dir = temp_dir("recovery");
        let db_path = dir.join("autobackup_v3.db");
        let db = Database::open(&db_path).expect("DB should open");

        let job = db
            .create_job(
                CreateJobInput {
                    name: "Nightly Docs".into(),
                    source_remote: "local".into(),
                    source_path: "/tmp/docs".into(),
                    dest_remote: "gdrive".into(),
                    dest_path: "Docs".into(),
                    mode: TransferMode::Copy,
                    schedule_cron: "0 3 * * 0".into(),
                    enabled: true,
                    transfers: Some(4),
                    checkers: Some(8),
                    bw_limit: None,
                    backup_dir: None,
                    zip_before_upload: None,
                },
                compute_next_run("0 3 * * 0"),
            )
            .unwrap();

        let running = TransferRun {
            id: Uuid::new_v4().to_string(),
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: "copy".into(),
            source_label: "/tmp/docs".into(),
            dest_label: "gdrive:Docs".into(),
            status: "running".into(),
            bytes_transferred: 0,
            files_transferred: 0,
            avg_speed_bps: 0.0,
            peak_speed_bps: 0.0,
            duration_ms: 0,
            error_message: None,
            started_at: chrono::Utc::now().to_rfc3339(),
            finished_at: None,
        };
        db.insert_run(&running).unwrap();
        db.update_job_status(&job.id, "running", None, None).unwrap();

        let recovered = db.recover_interrupted_runs().unwrap();
        assert_eq!(recovered, 1);
        let runs = db.list_runs(10).unwrap();
        assert_eq!(runs[0].status, "failed");
        assert!(runs[0].error_message.as_deref().unwrap().contains("Interrupted"));

        // Consecutive failure increment & reset
        let c1 = db
            .record_job_outcome(&job.id, "failed", None, None, Some("Network timeout"), false, true)
            .unwrap();
        let c2 = db
            .record_job_outcome(&job.id, "failed", None, None, Some("Network timeout"), false, true)
            .unwrap();
        assert_eq!(c1, 1);
        assert_eq!(c2, 2);
        let c3 = db
            .record_job_outcome(&job.id, "success", None, None, None, true, false)
            .unwrap();
        assert_eq!(c3, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn semver_update_comparison() {
        assert!(is_newer_semver("3.0.4", "3.0.3"));
        assert!(is_newer_semver("3.0.4.5", "3.0.4"));
        assert!(!is_newer_semver("3.0.4.5", "3.0.4-5"));
        assert!(is_newer_semver("3.1.0", "3.0.9"));
        assert!(is_newer_semver("4.0.0", "3.9.9"));
        assert!(!is_newer_semver("3.0.3", "3.0.3"));
        assert!(!is_newer_semver("3.0.2", "3.0.3"));
    }

    #[test]
    fn rename_service_updates_conf_crypt_and_jobs() {
        let dir = temp_dir("rename");
        let conf = dir.join("rclone.conf");
        std::fs::write(
            &conf,
            "[gdrive]\ntype = drive\ntoken = {}\n\n[vault]\ntype = crypt\nremote = gdrive:Vault\n",
        )
        .unwrap();

        rename_remote_in_ini(&conf, "gdrive", "gdrive-personal").unwrap();
        let updated = std::fs::read_to_string(&conf).unwrap();
        assert!(updated.contains("[gdrive-personal]"));
        assert!(!updated.contains("[gdrive]"));
        assert!(updated.contains("remote = gdrive-personal:Vault"));

        let db = Database::open(&dir.join("autobackup_v3.db")).unwrap();
        let job = db
            .create_job(
                CreateJobInput {
                    name: "Docs".into(),
                    source_remote: "local".into(),
                    source_path: "/tmp".into(),
                    dest_remote: "gdrive".into(),
                    dest_path: "Docs".into(),
                    mode: TransferMode::Copy,
                    schedule_cron: "".into(),
                    enabled: true,
                    transfers: None,
                    checkers: None,
                    bw_limit: None,
                    backup_dir: None,
                    zip_before_upload: None,
                },
                None,
            )
            .unwrap();
        let touched = db.rename_remote_in_jobs("gdrive", "gdrive-personal").unwrap();
        assert_eq!(touched, 1);
        assert_eq!(db.get_job(&job.id).unwrap().unwrap().dest_remote, "gdrive-personal");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_content_uri_normalization() {
        assert_eq!(
            normalize_local_path(
                "content://com.android.externalstorage.documents/document/primary%3ADownload%2FMy%20File.pdf"
            ),
            "/storage/emulated/0/Download/My File.pdf"
        );
        assert_eq!(
            normalize_local_path(
                "content://com.android.externalstorage.documents/tree/primary%3ADCIM%2FCamera"
            ),
            "/storage/emulated/0/DCIM/Camera"
        );
        assert_eq!(
            normalize_local_path("file:///storage/emulated/0/Documents/notes.txt"),
            "/storage/emulated/0/Documents/notes.txt"
        );
    }

    #[test]
    fn encrypted_pairing_roundtrip_and_wrong_pin_rejected() {
        let dir = temp_dir("pair");
        let src_conf = dir.join("src_rclone.conf");
        let dst_conf = dir.join("dst_rclone.conf");

        std::fs::write(
            &src_conf,
            "[pcloud_eu]\ntype = pcloud\nhostname = eapi.pcloud.com\ntoken = {\"access_token\":\"abc\"}\n",
        )
        .unwrap();

        let bundle = export_pairing_bundle(&src_conf, "9876", None).expect("Export should succeed");
        assert!(bundle.payload.starts_with("AB3:"));
        assert_eq!(bundle.remote_count, 1);
        assert!(bundle.qr_svg.contains("<svg"));

        // Wrong PIN must fail
        assert!(import_pairing_bundle(&dst_conf, &bundle.payload, "0000").is_err());

        // Correct PIN must import cleanly
        let count = import_pairing_bundle(&dst_conf, &bundle.payload, "9876")
            .expect("Import with correct PIN should succeed");
        assert_eq!(count, 1);
        let imported = std::fs::read_to_string(&dst_conf).unwrap();
        assert!(imported.contains("[pcloud_eu]"));
        assert!(imported.contains("eapi.pcloud.com"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn standalone_plugin_store_install_toggle_delete() {
        let dir = temp_dir("plugins");
        let host = PluginHost::new(&dir);

        let catalog = host.catalog().await;
        assert_eq!(catalog.len(), 7);
        assert!(catalog.iter().any(|p| p.id == "transfer-safety-suite" && p.version == "2.0.0"));
        assert!(catalog.iter().any(|p| p.id == "device-sync-hub" && p.version == "2.2.0"));
        assert!(catalog.iter().any(|p| p.id == "cloud-explorer" && p.version == "1.1.0"));
        assert!(catalog.iter().any(|p| p.id == "storage-saver" && p.version == "2.1.0"));
        assert!(catalog.iter().any(|p| p.id == "smart-optimizer" && p.version == "2.1.0"));
        assert!(catalog.iter().any(|p| p.id == "alerts-watchdog" && p.version == "2.0.0"));
        assert!(catalog.iter().any(|p| p.id == "crypt-vault" && p.version == "1.0.0"));
        assert!(catalog.iter().all(|p| !p.installed));

        let installed = host.install_catalog_plugin("device-sync-hub").await.unwrap();
        assert!(installed.enabled);
        assert_eq!(installed.version, "2.2.0");
        assert!(host.is_enabled("qr-device-pairing").await);
        assert!(host.is_enabled("cloud-config-sync").await);
        assert_eq!(host.list().await.len(), 1);

        // Plugin settings persistence
        let mut settings = std::collections::HashMap::new();
        settings.insert("compression_level".into(), "maximum".into());
        host.install_catalog_plugin("storage-saver").await.unwrap();
        host.update_settings("storage-saver", settings).await.unwrap();
        assert_eq!(
            host.get_setting("storage-saver", "compression_level").await.as_deref(),
            Some("maximum")
        );
        host.delete_plugin("storage-saver").await.unwrap();

        let disabled = host.set_enabled("device-sync-hub", false).await.unwrap();
        assert!(!disabled.enabled);

        host.delete_plugin("device-sync-hub").await.unwrap();
        assert_eq!(host.list().await.len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_directory_archives_files_and_respects_smart_filters() {
        let dir = temp_dir("zip");
        let src = dir.join("project");
        std::fs::create_dir_all(src.join("src")).unwrap();
        std::fs::create_dir_all(src.join("node_modules/pkg")).unwrap();
        std::fs::write(src.join("README.md"), "hello world").unwrap();
        std::fs::write(src.join("src/main.ts"), "console.log('ok');").unwrap();
        std::fs::write(src.join("temp.tmp"), "ignore me").unwrap();
        std::fs::write(src.join("node_modules/pkg/index.js"), "ignore me").unwrap();

        assert!(is_already_compressed("photos/vacation.JPG"));
        assert!(is_already_compressed("archive.zip"));
        assert!(!is_already_compressed("src/main.ts"));
        assert!(!is_already_compressed("notes.txt"));

        std::fs::write(src.join("photo.jpg"), vec![0xFFu8, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4]).unwrap();

        let out_fast = dir.join("project_fast.zip");
        let (count_fast, bytes_fast) =
            zip_directory(&src, &out_fast, true, false).expect("Fast zip should succeed");
        let out_best = dir.join("project_best.zip");
        let (count_best, bytes_best) =
            zip_directory(&src, &out_best, true, true).expect("Max zip should succeed");
        assert_eq!(count_fast, 3);
        assert_eq!(count_best, 3);
        assert!(bytes_fast > 0);
        assert!(bytes_best > 0 && bytes_best <= bytes_fast);
        assert!(out_best.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn legacy_plugins_auto_migrate_to_v2_suites() {
        let dir = temp_dir("legacy_mig");
        let legacy_dir = dir.join("plugins").join("qr-device-pairing");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(
            legacy_dir.join("plugin.json"),
            r#"{"id":"qr-device-pairing","name":"Old QR","version":"1.0.0","description":"Old","author":"AutoBackup","hooks":[],"enabled":true,"entry":null,"webhookUrl":null}"#,
        )
        .unwrap();

        let host = PluginHost::new(&dir);
        let list = host.reload().await.unwrap();
        assert!(!legacy_dir.exists(), "Legacy plugin folder should be cleaned up");
        assert!(list.iter().any(|p| p.id == "device-sync-hub" && p.enabled && p.version == "2.2.0"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_device_sync_bundle_roundtrip() {
        let payload = FullConfigPayload {
            rclone_conf: "[gdrive]\ntype = drive\n".into(),
            settings: crate::models::AppSettings::default(),
            plugins: vec![],
        };
        let enc = encrypt_full_bundle(&payload, "2468").unwrap();
        assert!(enc.starts_with("AB4:"));
        assert!(decrypt_full_bundle(&enc, "0000").is_err());
        let dec = decrypt_full_bundle(&enc, "2468").unwrap();
        assert!(dec.rclone_conf.contains("[gdrive]"));
    }
}
