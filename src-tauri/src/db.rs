use crate::models::{
    AnalyticsSummary, AppSettings, CreateJobInput, DailyStat, ServiceStat, TransferJob,
    TransferMode, TransferRun,
};
use chrono::Utc;
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;
use uuid::Uuid;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create db dir: {e}"))?;
        }
        let bak_path = db_path.with_extension("db.bak");
        let conn = match Self::open_and_verify(db_path) {
            Ok(c) => {
                // Only snapshot verified healthy DB so we never overwrite a good backup with a corrupt DB
                if db_path.is_file() {
                    let _ = std::fs::copy(db_path, &bak_path);
                }
                c
            }
            Err(err) => {
                if bak_path.is_file() {
                    tracing::warn!("Primary DB failed integrity check ({err}); restoring from backup");
                    let _ = std::fs::copy(&bak_path, db_path);
                    Self::open_and_verify(db_path)
                        .map_err(|e| format!("Failed to recover SQLite from backup: {e}"))?
                } else {
                    return Err(err);
                }
            }
        };

        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn open_and_verify(db_path: &Path) -> Result<Connection, String> {
        let conn = Connection::open(db_path).map_err(|e| format!("Failed to open SQLite: {e}"))?;

        // Low-resource, high-throughput SQLite tuning
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            PRAGMA cache_size = -16000;
            PRAGMA temp_store = MEMORY;
            PRAGMA foreign_keys = ON;
            ",
        )
        .map_err(|e| format!("Failed to configure SQLite PRAGMAs: {e}"))?;

        let check: String = conn
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .map_err(|e| format!("SQLite quick_check failed: {e}"))?;
        if !check.eq_ignore_ascii_case("ok") {
            return Err(format!("SQLite integrity check failed: {check}"));
        }

        Ok(conn)
    }

    fn migrate(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                source_remote TEXT NOT NULL DEFAULT 'local',
                source_path TEXT NOT NULL,
                dest_remote TEXT NOT NULL,
                dest_path TEXT NOT NULL,
                mode TEXT NOT NULL DEFAULT 'copy',
                schedule_cron TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1,
                transfers INTEGER NOT NULL DEFAULT 8,
                checkers INTEGER NOT NULL DEFAULT 16,
                bw_limit TEXT NOT NULL DEFAULT '',
                backup_dir TEXT NOT NULL DEFAULT '',
                last_run_at TEXT,
                next_run_at TEXT,
                last_status TEXT NOT NULL DEFAULT 'idle',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runs (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL,
                job_name TEXT NOT NULL,
                mode TEXT NOT NULL,
                source_label TEXT NOT NULL,
                dest_label TEXT NOT NULL,
                status TEXT NOT NULL,
                bytes_transferred INTEGER NOT NULL DEFAULT 0,
                files_transferred INTEGER NOT NULL DEFAULT 0,
                avg_speed_bps REAL NOT NULL DEFAULT 0,
                peak_speed_bps REAL NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                error_message TEXT,
                started_at TEXT NOT NULL,
                finished_at TEXT
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_jobs_enabled ON jobs(enabled);
            CREATE INDEX IF NOT EXISTS idx_runs_started_at ON runs(started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_runs_job_id ON runs(job_id);
            ",
        )
        .map_err(|e| format!("SQLite migration failed: {e}"))?;
        // Safe incremental column migrations for existing v3 databases
        let _ = conn.execute(
            "ALTER TABLE jobs ADD COLUMN backup_dir TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = conn.execute("ALTER TABLE jobs ADD COLUMN last_error TEXT", []);
        let _ = conn.execute(
            "ALTER TABLE jobs ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE jobs ADD COLUMN zip_before_upload INTEGER NOT NULL DEFAULT 0",
            [],
        );
        Ok(())
    }

    /// Reconciles any zombie "running" runs/jobs left behind if the app crashed or restarted mid-transfer.
    pub fn recover_interrupted_runs(&self) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        let msg = "Interrupted by app shutdown or restart";
        let runs_fixed = conn
            .execute(
                "UPDATE runs
                 SET status = 'failed',
                     error_message = COALESCE(error_message, ?1),
                     finished_at = COALESCE(finished_at, ?2)
                 WHERE status = 'running'",
                params![msg, now],
            )
            .map_err(|e| e.to_string())?;
        let _ = conn.execute(
            "UPDATE jobs
             SET last_status = 'failed',
                 last_error = COALESCE(last_error, ?1)
             WHERE last_status IN ('running', 'retrying')",
            params![msg],
        );
        Ok(runs_fixed)
    }

    // ── Jobs ──────────────────────────────────────────────────────────────────

    pub fn list_jobs(&self) -> Result<Vec<TransferJob>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, source_remote, source_path, dest_remote, dest_path, mode,
                        schedule_cron, enabled, transfers, checkers, bw_limit, backup_dir,
                        last_run_at, next_run_at, last_status, last_error, consecutive_failures,
                        created_at, zip_before_upload
                 FROM jobs ORDER BY created_at DESC",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map([], |row| {
                let mode_str: String = row.get(6)?;
                Ok(TransferJob {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    source_remote: row.get(2)?,
                    source_path: row.get(3)?,
                    dest_remote: row.get(4)?,
                    dest_path: row.get(5)?,
                    mode: TransferMode::from_str(&mode_str),
                    schedule_cron: row.get(7)?,
                    enabled: row.get::<_, i64>(8)? != 0,
                    transfers: row.get::<_, u32>(9)?,
                    checkers: row.get::<_, u32>(10)?,
                    bw_limit: row.get(11)?,
                    backup_dir: row.get(12)?,
                    zip_before_upload: row.get::<_, i64>(19).unwrap_or(0) != 0,
                    last_run_at: row.get(13)?,
                    next_run_at: row.get(14)?,
                    last_status: row.get(15)?,
                    last_error: row.get(16)?,
                    consecutive_failures: row.get::<_, i64>(17).unwrap_or(0).max(0) as u32,
                    created_at: row.get(18)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut jobs = Vec::new();
        for r in rows {
            jobs.push(r.map_err(|e| e.to_string())?);
        }
        Ok(jobs)
    }

    pub fn get_job(&self, id: &str) -> Result<Option<TransferJob>, String> {
        let jobs = self.list_jobs()?;
        Ok(jobs.into_iter().find(|j| j.id == id))
    }

    pub fn create_job(
        &self,
        input: CreateJobInput,
        next_run_at: Option<String>,
    ) -> Result<TransferJob, String> {
        let now = Utc::now().to_rfc3339();
        let job = TransferJob {
            id: Uuid::new_v4().to_string(),
            name: input.name.trim().to_string(),
            source_remote: if input.source_remote.trim().is_empty() {
                "local".into()
            } else {
                input.source_remote.trim().to_string()
            },
            source_path: input.source_path.trim().to_string(),
            dest_remote: if input.dest_remote.trim().is_empty() {
                "local".into()
            } else {
                input.dest_remote.trim().to_string()
            },
            dest_path: input.dest_path.trim().to_string(),
            mode: input.mode,
            schedule_cron: input.schedule_cron.trim().to_string(),
            enabled: input.enabled,
            transfers: input.transfers.unwrap_or(8).clamp(1, 64),
            checkers: input.checkers.unwrap_or(16).clamp(1, 64),
            bw_limit: input.bw_limit.unwrap_or_default().trim().to_string(),
            backup_dir: input.backup_dir.unwrap_or_default().trim().to_string(),
            zip_before_upload: input.zip_before_upload.unwrap_or(false),
            last_run_at: None,
            next_run_at,
            last_status: "idle".into(),
            last_error: None,
            consecutive_failures: 0,
            created_at: now,
        };

        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO jobs (id, name, source_remote, source_path, dest_remote, dest_path, mode,
                               schedule_cron, enabled, transfers, checkers, bw_limit, backup_dir,
                               zip_before_upload, last_run_at, next_run_at, last_status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                job.id,
                job.name,
                job.source_remote,
                job.source_path,
                job.dest_remote,
                job.dest_path,
                job.mode.as_str(),
                job.schedule_cron,
                if job.enabled { 1 } else { 0 },
                job.transfers,
                job.checkers,
                job.bw_limit,
                job.backup_dir,
                if job.zip_before_upload { 1 } else { 0 },
                job.last_run_at,
                job.next_run_at,
                job.last_status,
                job.created_at,
            ],
        )
        .map_err(|e| format!("Failed to create job: {e}"))?;
        Ok(job)
    }

    pub fn update_job(
        &self,
        id: &str,
        input: CreateJobInput,
        next_run_at: Option<String>,
    ) -> Result<TransferJob, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE jobs
             SET name = ?2, source_remote = ?3, source_path = ?4, dest_remote = ?5, dest_path = ?6,
                 mode = ?7, schedule_cron = ?8, enabled = ?9, transfers = ?10, checkers = ?11,
                 bw_limit = ?12, backup_dir = ?13, next_run_at = ?14, zip_before_upload = ?15
             WHERE id = ?1",
            params![
                id,
                input.name.trim(),
                if input.source_remote.trim().is_empty() {
                    "local"
                } else {
                    input.source_remote.trim()
                },
                input.source_path.trim(),
                if input.dest_remote.trim().is_empty() {
                    "local"
                } else {
                    input.dest_remote.trim()
                },
                input.dest_path.trim(),
                input.mode.as_str(),
                input.schedule_cron.trim(),
                if input.enabled { 1 } else { 0 },
                input.transfers.unwrap_or(8).clamp(1, 64),
                input.checkers.unwrap_or(16).clamp(1, 64),
                input.bw_limit.unwrap_or_default().trim(),
                input.backup_dir.unwrap_or_default().trim(),
                next_run_at,
                if input.zip_before_upload.unwrap_or(false) { 1 } else { 0 },
            ],
        )
        .map_err(|e| format!("Failed to update job: {e}"))?;
        drop(conn);
        self.get_job(id)?
            .ok_or_else(|| format!("Job not found: {id}"))
    }

    pub fn toggle_job(&self, id: &str, enabled: bool, next_run_at: Option<String>) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE jobs SET enabled = ?2, next_run_at = ?3 WHERE id = ?1",
            params![id, if enabled { 1 } else { 0 }, next_run_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_job_status(
        &self,
        id: &str,
        status: &str,
        last_run_at: Option<&str>,
        next_run_at: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE jobs
             SET last_status = ?2,
                 last_run_at = COALESCE(?3, last_run_at),
                 next_run_at = COALESCE(?4, next_run_at)
             WHERE id = ?1",
            params![id, status, last_run_at, next_run_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_job_next_run(&self, id: &str, next_run_at: Option<&str>) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE jobs SET next_run_at = ?2 WHERE id = ?1",
            params![id, next_run_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Updates job outcome, error text, consecutive failure counter, and next scheduled run time.
    /// Returns the updated consecutive_failures count.
    pub fn record_job_outcome(
        &self,
        id: &str,
        status: &str,
        last_run_at: Option<&str>,
        next_run_at: Option<&str>,
        last_error: Option<&str>,
        reset_failures: bool,
        increment_failures: bool,
    ) -> Result<u32, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let fail_expr = if reset_failures {
            "0"
        } else if increment_failures {
            "consecutive_failures + 1"
        } else {
            "consecutive_failures"
        };
        let sql = format!(
            "UPDATE jobs
             SET last_status = ?2,
                 last_run_at = COALESCE(?3, last_run_at),
                 next_run_at = CASE WHEN ?4 IS NOT NULL THEN ?4 ELSE next_run_at END,
                 last_error = ?5,
                 consecutive_failures = {fail_expr}
             WHERE id = ?1"
        );
        conn.execute(&sql, params![id, status, last_run_at, next_run_at, last_error])
            .map_err(|e| e.to_string())?;
        let count: i64 = conn
            .query_row(
                "SELECT consecutive_failures FROM jobs WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        Ok(count.max(0) as u32)
    }

    pub fn delete_job(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM jobs WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Updates all jobs referencing `old_name` as source_remote or dest_remote to `new_name`.
    pub fn rename_remote_in_jobs(&self, old_name: &str, new_name: &str) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let c1 = conn
            .execute(
                "UPDATE jobs SET source_remote = ?2 WHERE source_remote = ?1",
                params![old_name, new_name],
            )
            .map_err(|e| e.to_string())?;
        let c2 = conn
            .execute(
                "UPDATE jobs SET dest_remote = ?2 WHERE dest_remote = ?1",
                params![old_name, new_name],
            )
            .map_err(|e| e.to_string())?;
        Ok(c1 + c2)
    }

    // ── Runs & Analytics ──────────────────────────────────────────────────────

    pub fn insert_run(&self, run: &TransferRun) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO runs (id, job_id, job_name, mode, source_label, dest_label, status,
                               bytes_transferred, files_transferred, avg_speed_bps, peak_speed_bps,
                               duration_ms, error_message, started_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                run.id,
                run.job_id,
                run.job_name,
                run.mode,
                run.source_label,
                run.dest_label,
                run.status,
                run.bytes_transferred as i64,
                run.files_transferred as i64,
                run.avg_speed_bps,
                run.peak_speed_bps,
                run.duration_ms as i64,
                run.error_message,
                run.started_at,
                run.finished_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn finish_run(
        &self,
        run_id: &str,
        status: &str,
        bytes_transferred: u64,
        files_transferred: u64,
        avg_speed_bps: f64,
        peak_speed_bps: f64,
        duration_ms: u64,
        error_message: Option<&str>,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let finished_at = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE runs
             SET status = ?2, bytes_transferred = ?3, files_transferred = ?4,
                 avg_speed_bps = ?5, peak_speed_bps = ?6, duration_ms = ?7,
                 error_message = ?8, finished_at = ?9
             WHERE id = ?1",
            params![
                run_id,
                status,
                bytes_transferred as i64,
                files_transferred as i64,
                avg_speed_bps,
                peak_speed_bps,
                duration_ms as i64,
                error_message,
                finished_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_runs(&self, limit: u32) -> Result<Vec<TransferRun>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, job_id, job_name, mode, source_label, dest_label, status,
                        bytes_transferred, files_transferred, avg_speed_bps, peak_speed_bps,
                        duration_ms, error_message, started_at, finished_at
                 FROM runs ORDER BY started_at DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![limit.clamp(1, 200)], |row| {
                Ok(TransferRun {
                    id: row.get(0)?,
                    job_id: row.get(1)?,
                    job_name: row.get(2)?,
                    mode: row.get(3)?,
                    source_label: row.get(4)?,
                    dest_label: row.get(5)?,
                    status: row.get(6)?,
                    bytes_transferred: row.get::<_, i64>(7)?.max(0) as u64,
                    files_transferred: row.get::<_, i64>(8)?.max(0) as u64,
                    avg_speed_bps: row.get(9)?,
                    peak_speed_bps: row.get(10)?,
                    duration_ms: row.get::<_, i64>(11)?.max(0) as u64,
                    error_message: row.get(12)?,
                    started_at: row.get(13)?,
                    finished_at: row.get(14)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut runs = Vec::new();
        for r in rows {
            runs.push(r.map_err(|e| e.to_string())?);
        }
        Ok(runs)
    }

    pub fn get_analytics(&self, days: u32) -> Result<AnalyticsSummary, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let window_days = days.clamp(7, 90) as i64;

        let (total_bytes_all_time, total_files_all_time, total_runs, success_runs, avg_speed_bps, peak_speed_bps): (
            i64,
            i64,
            i64,
            i64,
            f64,
            f64,
        ) = conn
            .query_row(
                "SELECT
                    COALESCE(SUM(bytes_transferred), 0),
                    COALESCE(SUM(files_transferred), 0),
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN status IN ('success', 'up_to_date') THEN 1 ELSE 0 END), 0),
                    COALESCE(AVG(CASE WHEN avg_speed_bps > 0 THEN avg_speed_bps END), 0),
                    COALESCE(MAX(peak_speed_bps), 0)
                 FROM runs",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            )
            .map_err(|e| e.to_string())?;

        let total_bytes_30d: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(bytes_transferred), 0)
                 FROM runs
                 WHERE started_at >= datetime('now', '-30 days')",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let total_bytes_today: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(bytes_transferred), 0)
                 FROM runs
                 WHERE substr(started_at, 1, 10) = date('now')",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        // Daily series
        let mut daily_stmt = conn
            .prepare(
                "SELECT substr(started_at, 1, 10) as day,
                        COALESCE(SUM(bytes_transferred), 0),
                        COALESCE(SUM(files_transferred), 0),
                        COUNT(*),
                        COALESCE(SUM(CASE WHEN status IN ('success', 'up_to_date') THEN 1 ELSE 0 END), 0)
                 FROM runs
                 WHERE started_at >= datetime('now', ?1)
                 GROUP BY day
                 ORDER BY day ASC",
            )
            .map_err(|e| e.to_string())?;

        let offset_arg = format!("-{window_days} days");
        let daily_rows = daily_stmt
            .query_map(params![offset_arg], |row| {
                Ok(DailyStat {
                    date: row.get(0)?,
                    bytes_transferred: row.get::<_, i64>(1)?.max(0) as u64,
                    files_transferred: row.get::<_, i64>(2)?.max(0) as u64,
                    runs_count: row.get::<_, i64>(3)?.max(0) as u64,
                    success_count: row.get::<_, i64>(4)?.max(0) as u64,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut daily = Vec::new();
        for r in daily_rows {
            daily.push(r.map_err(|e| e.to_string())?);
        }

        // Per-service breakdown (destination remote)
        let mut svc_stmt = conn
            .prepare(
                "SELECT dest_label,
                        COALESCE(SUM(bytes_transferred), 0),
                        COUNT(*)
                 FROM runs
                 GROUP BY dest_label
                 ORDER BY SUM(bytes_transferred) DESC
                 LIMIT 8",
            )
            .map_err(|e| e.to_string())?;

        let svc_rows = svc_stmt
            .query_map([], |row| {
                let raw: String = row.get(0)?;
                let service = raw.split(':').next().unwrap_or(&raw).to_string();
                Ok(ServiceStat {
                    service,
                    bytes_transferred: row.get::<_, i64>(1)?.max(0) as u64,
                    runs_count: row.get::<_, i64>(2)?.max(0) as u64,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut by_service = Vec::new();
        for r in svc_rows {
            by_service.push(r.map_err(|e| e.to_string())?);
        }

        let success_rate = if total_runs > 0 {
            (success_runs as f64 / total_runs as f64) * 100.0
        } else {
            100.0
        };

        Ok(AnalyticsSummary {
            total_bytes_all_time: total_bytes_all_time.max(0) as u64,
            total_bytes_30d: total_bytes_30d.max(0) as u64,
            total_bytes_today: total_bytes_today.max(0) as u64,
            total_files_all_time: total_files_all_time.max(0) as u64,
            total_runs: total_runs.max(0) as u64,
            success_rate,
            avg_speed_bps,
            peak_speed_bps,
            daily,
            by_service,
        })
    }

    // ── Settings ──────────────────────────────────────────────────────────────

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let res: Result<String, _> = conn.query_row(
            "SELECT value FROM settings WHERE key = 'app_settings'",
            [],
            |row| row.get(0),
        );
        match res {
            Ok(json) => Ok(serde_json::from_str(&json).unwrap_or_default()),
            Err(_) => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}
