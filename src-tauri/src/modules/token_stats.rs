use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Aggregated token statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenStatsAggregated {
    pub period: String, // e.g., "2024-01-15 14:00" for hourly, "2024-01-15" for daily
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cached_tokens: u64,
    #[serde(default)]
    pub total_reasoning_tokens: u64,
    pub total_tokens: u64,
    pub request_count: u64,
}

/// Summary statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenStatsSummary {
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cached_tokens: u64,
    #[serde(default)]
    pub total_reasoning_tokens: u64,
    pub total_tokens: u64,
    pub total_requests: u64,
    #[serde(default)]
    pub avg_ttft_ms: Option<f64>,
}

/// Per-model token statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelTokenStats {
    pub model: String,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cached_tokens: u64,
    #[serde(default)]
    pub total_reasoning_tokens: u64,
    pub total_tokens: u64,
    pub request_count: u64,
    #[serde(default)]
    pub avg_ttft_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelTrendPoint {
    pub period: String,
    pub model_data: std::collections::HashMap<String, u64>,
}

pub(crate) fn get_db_path() -> Result<PathBuf, String> {
    let data_dir = crate::modules::data_dir::get_data_dir()?;
    Ok(data_dir.join("token_stats.db"))
}

fn connect_db() -> Result<Connection, String> {
    let db_path = get_db_path()?;
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;

    // Enable WAL mode for better concurrency
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "busy_timeout", 5000)
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(|e| e.to_string())?;

    Ok(conn)
}

fn add_column_if_missing(conn: &Connection, table: &str, column_def: &str) -> Result<(), String> {
    let sql = format!("ALTER TABLE {} ADD COLUMN {}", table, column_def);
    match conn.execute(&sql, []) {
        Ok(_) => Ok(()),
        Err(e) if e.to_string().contains("duplicate column name") => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Initialize the token stats database
pub fn init_db() -> Result<(), String> {
    let conn = connect_db()?;

    // Create main usage table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS token_usage (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            timestamp INTEGER NOT NULL,
            account_email TEXT NOT NULL,
            model TEXT NOT NULL,
            input_tokens INTEGER NOT NULL DEFAULT 0,
            output_tokens INTEGER NOT NULL DEFAULT 0,
            cached_tokens INTEGER NOT NULL DEFAULT 0,
            total_tokens INTEGER NOT NULL DEFAULT 0
        )",
        [],
    )
    .map_err(|e| e.to_string())?;

    // Create indexes for efficient queries
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_token_timestamp ON token_usage (timestamp DESC)",
        [],
    )
    .map_err(|e| e.to_string())?;

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_token_account ON token_usage (account_email)",
        [],
    )
    .map_err(|e| e.to_string())?;

    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_token_account_timestamp ON token_usage (account_email, timestamp DESC)",
        [],
    );

    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_token_model ON token_usage (model)",
        [],
    );

    // Create hourly aggregation table for fast queries
    conn.execute(
        "CREATE TABLE IF NOT EXISTS token_stats_hourly (
            hour_bucket TEXT NOT NULL,
            account_email TEXT NOT NULL,
            total_input_tokens INTEGER NOT NULL DEFAULT 0,
            total_output_tokens INTEGER NOT NULL DEFAULT 0,
            total_cached_tokens INTEGER NOT NULL DEFAULT 0,
            total_tokens INTEGER NOT NULL DEFAULT 0,
            request_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (hour_bucket, account_email)
        )",
        [],
    )
    .map_err(|e| e.to_string())?;

    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_hourly_account ON token_stats_hourly (account_email, hour_bucket)",
        [],
    );

    add_column_if_missing(
        &conn,
        "token_usage",
        "cached_tokens INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        &conn,
        "token_usage",
        "reasoning_tokens INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(&conn, "token_usage", "requested_model TEXT")?;
    add_column_if_missing(&conn, "token_usage", "ttft_ms REAL")?;
    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_token_requested_model ON token_usage (requested_model)",
        [],
    );
    let _ = conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_token_timestamp_ttft ON token_usage (timestamp, ttft_ms) WHERE ttft_ms IS NOT NULL AND ttft_ms > 0",
        [],
    );
    add_column_if_missing(
        &conn,
        "token_stats_hourly",
        "total_cached_tokens INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        &conn,
        "token_stats_hourly",
        "total_reasoning_tokens INTEGER NOT NULL DEFAULT 0",
    )?;

    // 历史数据平滑迁移：针对旧版本未记录 requested_model 的记录，依据默认路由规则反推并回填实际路由模型
    migrate_legacy_unmapped_models(&conn);

    Ok(())
}

/// 历史数据兼容迁移：针对 requested_model IS NULL 的历史记录，将其原先记录的模型保留至 requested_model，
/// 并通过网关统一路由解析器计算其真实生效的物理/路由模型填入 model 字段。
fn migrate_legacy_unmapped_models(conn: &Connection) {
    let unmapped_models: Vec<String> = {
        let mut stmt = match conn
            .prepare("SELECT DISTINCT model FROM token_usage WHERE requested_model IS NULL")
        {
            Ok(s) => s,
            Err(_) => return,
        };
        let rows = match stmt.query_map([], |row| row.get::<_, String>(0)) {
            Ok(r) => r,
            Err(_) => return,
        };
        rows.filter_map(|r| r.ok()).collect()
    };

    if unmapped_models.is_empty() {
        return;
    }

    let default_custom = crate::proxy::config::default_custom_mapping();
    for original_model in unmapped_models {
        let routed_model = crate::proxy::common::model_mapping::resolve_model_route(
            &original_model,
            &default_custom,
        );

        // 如果原始模型与路由模型不同，说明历史记录存的是客户端原始名，需要迁移成：
        // model = routed_model (实际路由模型), requested_model = original_model (原始请求模型)
        // 如果相同，直接将 requested_model 置为 original_model
        let _ = conn.execute(
            "UPDATE token_usage SET model = ?1, requested_model = ?2 WHERE model = ?2 AND requested_model IS NULL",
            params![routed_model, original_model],
        );
    }
}

/// Record token usage from a request
pub fn record_usage(
    account_email: &str,
    model: &str,
    requested_model: Option<&str>,
    input_tokens: u32,
    output_tokens: u32,
    cached_tokens: u32,
    reasoning_tokens: u32,
    ttft_ms: Option<f64>,
) -> Result<(), String> {
    let conn = connect_db()?;
    let now = chrono::Local::now();
    let timestamp = now.timestamp();
    // Canonicalize input tokens when protocol reports uncached incremental prompt tokens separately from cached tokens
    let canonical_input = if cached_tokens > 0 && input_tokens < cached_tokens {
        input_tokens.saturating_add(cached_tokens)
    } else {
        input_tokens.max(cached_tokens)
    };
    let total_tokens = canonical_input.saturating_add(output_tokens);

    // Insert into raw usage table
    conn.execute(
        "INSERT INTO token_usage (timestamp, account_email, model, requested_model, input_tokens, output_tokens, cached_tokens, reasoning_tokens, total_tokens, ttft_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![timestamp, account_email, model, requested_model, canonical_input, output_tokens, cached_tokens, reasoning_tokens, total_tokens, ttft_ms],
    ).map_err(|e| e.to_string())?;

    let hour_bucket = now.format("%Y-%m-%d %H:00").to_string();
    conn.execute(
        "INSERT INTO token_stats_hourly (hour_bucket, account_email, total_input_tokens, total_output_tokens, total_cached_tokens, total_reasoning_tokens, total_tokens, request_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)
         ON CONFLICT(hour_bucket, account_email) DO UPDATE SET
            total_input_tokens = total_input_tokens + ?3,
            total_output_tokens = total_output_tokens + ?4,
            total_cached_tokens = total_cached_tokens + ?5,
            total_reasoning_tokens = total_reasoning_tokens + ?6,
            total_tokens = total_tokens + ?7,
            request_count = request_count + 1",
        params![hour_bucket, account_email, canonical_input, output_tokens, cached_tokens, reasoning_tokens, total_tokens],
    ).map_err(|e| e.to_string())?;

    Ok(())
}

fn resolve_cutoff_from_minutes(minutes: i64, start_ts: Option<i64>, now_ts: i64) -> i64 {
    if let Some(ts) = start_ts {
        return ts.max(0);
    }
    if minutes <= 0 {
        0
    } else {
        now_ts.saturating_sub(minutes.saturating_mul(60)).max(0)
    }
}

fn resolve_cutoff_from_hours(hours: i64, start_ts: Option<i64>, now_ts: i64) -> i64 {
    if let Some(ts) = start_ts {
        return ts.max(0);
    }
    if hours <= 0 {
        0
    } else {
        now_ts.saturating_sub(hours.saturating_mul(3600)).max(0)
    }
}

pub(crate) fn local_day_start_timestamp(
    days: i64,
    now_local: chrono::DateTime<chrono::Local>,
) -> i64 {
    if days <= 0 {
        return 0;
    }
    use chrono::TimeZone;
    let Some(target_date) = now_local
        .date_naive()
        .checked_sub_days(chrono::Days::new((days - 1) as u64))
    else {
        return 0;
    };
    if let Some(naive_midnight) = target_date.and_hms_opt(0, 0, 0) {
        if let Some(local_dt) = chrono::Local
            .from_local_datetime(&naive_midnight)
            .earliest()
        {
            return local_dt.timestamp().max(0);
        }
    }
    // Handle DST spring-forward gaps occurring right at 00:00:00 by taking 1s after previous day's 23:59:59.
    if let Some(first_valid_ts) = target_date
        .pred_opt()
        .and_then(|prev| prev.and_hms_opt(23, 59, 59))
        .and_then(|dt| chrono::Local.from_local_datetime(&dt).latest())
        .map(|dt| dt.timestamp().saturating_add(1).max(0))
    {
        return first_valid_ts;
    }
    now_local
        .timestamp()
        .saturating_sub(days.saturating_mul(86400))
        .max(0)
}

fn resolve_cutoff_from_days(
    days: i64,
    start_ts: Option<i64>,
    now_local: chrono::DateTime<chrono::Local>,
) -> i64 {
    if let Some(ts) = start_ts {
        return ts.max(0);
    }
    local_day_start_timestamp(days, now_local)
}

fn resolve_cutoff_from_weeks(weeks: i64, start_ts: Option<i64>, now_ts: i64) -> i64 {
    if let Some(ts) = start_ts {
        return ts.max(0);
    }
    if weeks <= 0 {
        0
    } else {
        now_ts
            .saturating_sub(weeks.saturating_mul(7).saturating_mul(86400))
            .max(0)
    }
}

struct HourlyWindowSplit {
    head_range: Option<(i64, i64)>,
    tail_bucket: Option<String>,
}

fn can_use_hourly_table(conn: &Connection) -> bool {
    let has_table: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'token_stats_hourly' LIMIT 1",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if !has_table {
        return false;
    }
    let has_hourly_rows: bool = conn
        .query_row("SELECT 1 FROM token_stats_hourly LIMIT 1", [], |_| Ok(true))
        .unwrap_or(false);
    if has_hourly_rows {
        return true;
    }
    let has_raw_rows: bool = conn
        .query_row("SELECT 1 FROM token_usage LIMIT 1", [], |_| Ok(true))
        .unwrap_or(false);
    !has_raw_rows
}

fn split_hourly_window(cutoff: i64) -> Option<HourlyWindowSplit> {
    if cutoff <= 0 {
        return Some(HourlyWindowSplit {
            head_range: None,
            tail_bucket: None,
        });
    }
    use chrono::{TimeZone, Timelike};
    let dt = chrono::Local.timestamp_opt(cutoff, 0).single()?;
    let current_bucket = dt.format("%Y-%m-%d %H:00").to_string();
    let offset_secs = (dt.minute() * 60 + dt.second()) as i64;
    if offset_secs == 0 {
        // Fall back to raw token_usage if two consecutive hours share the same local bucket label (DST fall-back).
        let prev_dt = chrono::Local
            .timestamp_opt(cutoff.checked_sub(3600)?, 0)
            .single()?;
        if prev_dt.format("%Y-%m-%d %H:00").to_string() == current_bucket {
            return None;
        }
        return Some(HourlyWindowSplit {
            head_range: None,
            tail_bucket: Some(current_bucket),
        });
    }
    let next_hour_ts = cutoff.checked_add(3600 - offset_secs)?;
    let next_dt = chrono::Local.timestamp_opt(next_hour_ts, 0).single()?;
    let next_bucket = next_dt.format("%Y-%m-%d %H:00").to_string();
    if next_dt.minute() != 0 || next_dt.second() != 0 || next_bucket <= current_bucket {
        return None;
    }
    Some(HourlyWindowSplit {
        head_range: Some((cutoff, next_hour_ts)),
        tail_bucket: Some(next_bucket),
    })
}

fn merge_aggregated_row(
    map: &mut std::collections::BTreeMap<String, TokenStatsAggregated>,
    item: TokenStatsAggregated,
) {
    if let Some(existing) = map.get_mut(&item.period) {
        existing.total_input_tokens += item.total_input_tokens;
        existing.total_output_tokens += item.total_output_tokens;
        existing.total_cached_tokens += item.total_cached_tokens;
        existing.total_reasoning_tokens += item.total_reasoning_tokens;
        existing.total_tokens += item.total_tokens;
        existing.request_count += item.request_count;
    } else {
        map.insert(item.period.clone(), item);
    }
}

fn read_aggregated_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TokenStatsAggregated> {
    Ok(TokenStatsAggregated {
        period: row.get(0)?,
        total_input_tokens: row.get(1)?,
        total_output_tokens: row.get(2)?,
        total_cached_tokens: row.get(3)?,
        total_reasoning_tokens: row.get(4)?,
        total_tokens: row.get(5)?,
        request_count: row.get(6)?,
    })
}

fn query_aggregated_hybrid(
    conn: &Connection,
    split: &HourlyWindowSplit,
    raw_period_expr: &str,
    hourly_period_expr: &str,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let mut map = std::collections::BTreeMap::new();

    if let Some((head_start, head_end)) = split.head_range {
        let raw_sql = format!(
            "SELECT {period} as period_bucket,
                SUM(input_tokens) as input,
                SUM(output_tokens) as output,
                SUM(cached_tokens) as cached,
                SUM(COALESCE(reasoning_tokens, 0)) as reasoning,
                SUM(total_tokens) as total,
                COUNT(*) as count
             FROM token_usage
             WHERE timestamp >= ?1 AND timestamp < ?2
             GROUP BY period_bucket",
            period = raw_period_expr
        );
        let mut stmt = conn.prepare(&raw_sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![head_start, head_end], read_aggregated_row)
            .map_err(|e| e.to_string())?;
        for row in rows {
            merge_aggregated_row(&mut map, row.map_err(|e| e.to_string())?);
        }
    }

    let where_clause = if split.tail_bucket.is_some() {
        "WHERE hour_bucket >= ?1"
    } else {
        ""
    };
    let hourly_sql = format!(
        "SELECT {period} as period_bucket,
            SUM(total_input_tokens) as input,
            SUM(total_output_tokens) as output,
            SUM(total_cached_tokens) as cached,
            SUM(COALESCE(total_reasoning_tokens, 0)) as reasoning,
            SUM(total_tokens) as total,
            SUM(request_count) as count
         FROM token_stats_hourly
         {where_clause}
         GROUP BY period_bucket",
        period = hourly_period_expr
    );
    let mut stmt = conn.prepare(&hourly_sql).map_err(|e| e.to_string())?;
    let rows = match &split.tail_bucket {
        Some(bucket) => stmt
            .query_map([bucket], read_aggregated_row)
            .map_err(|e| e.to_string())?,
        None => stmt
            .query_map([], read_aggregated_row)
            .map_err(|e| e.to_string())?,
    };
    for row in rows {
        merge_aggregated_row(&mut map, row.map_err(|e| e.to_string())?);
    }

    Ok(map.into_values().collect())
}

/// Get minute-level aggregated stats for a time range
pub fn get_minute_stats(
    minutes: i64,
    step_minutes: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let conn = connect_db()?;
    get_minute_stats_with_conn(
        &conn,
        minutes,
        step_minutes,
        start_ts,
        chrono::Local::now().timestamp(),
    )
}

pub(crate) fn get_minute_stats_with_conn(
    conn: &Connection,
    minutes: i64,
    step_minutes: i64,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let step_secs = step_minutes.max(1) * 60;
    let cutoff = resolve_cutoff_from_minutes(minutes, start_ts, now_ts);

    let mut stmt = conn
        .prepare(
            "SELECT strftime('%Y-%m-%d %H:%M', datetime(timestamp - (timestamp % ?2), 'unixepoch', 'localtime')) as minute_bucket, 
                SUM(input_tokens) as input, 
                SUM(output_tokens) as output,
                SUM(cached_tokens) as cached,
                SUM(COALESCE(reasoning_tokens, 0)) as reasoning,
                SUM(total_tokens) as total,
                COUNT(*) as count
         FROM token_usage 
         WHERE timestamp >= ?1
         GROUP BY minute_bucket
         ORDER BY minute_bucket ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![cutoff, step_secs], read_aggregated_row)
        .map_err(|e| e.to_string())?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

/// Get hourly aggregated stats for a time range
pub fn get_hourly_stats(
    hours: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let conn = connect_db()?;
    get_hourly_stats_with_conn(&conn, hours, start_ts, chrono::Local::now().timestamp())
}

pub(crate) fn get_hourly_stats_with_conn(
    conn: &Connection,
    hours: i64,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let cutoff = resolve_cutoff_from_hours(hours, start_ts, now_ts);
    if can_use_hourly_table(conn) {
        if let Some(split) = split_hourly_window(cutoff) {
            return query_aggregated_hybrid(
                conn,
                &split,
                "strftime('%Y-%m-%d %H:00', datetime(timestamp, 'unixepoch', 'localtime'))",
                "hour_bucket",
            );
        }
    }

    let mut stmt = conn
        .prepare(
            "SELECT strftime('%Y-%m-%d %H:00', datetime(timestamp, 'unixepoch', 'localtime')) as hour_bucket,
                SUM(input_tokens) as input,
                SUM(output_tokens) as output,
                SUM(cached_tokens) as cached,
                SUM(COALESCE(reasoning_tokens, 0)) as reasoning,
                SUM(total_tokens) as total,
                COUNT(*) as count
         FROM token_usage
         WHERE timestamp >= ?1
         GROUP BY hour_bucket
         ORDER BY hour_bucket ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([cutoff], read_aggregated_row)
        .map_err(|e| e.to_string())?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

/// Get daily aggregated stats for a time range
pub fn get_daily_stats(
    days: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let conn = connect_db()?;
    get_daily_stats_with_conn(&conn, days, start_ts, chrono::Local::now())
}

pub(crate) fn get_daily_stats_with_conn(
    conn: &Connection,
    days: i64,
    start_ts: Option<i64>,
    now_local: chrono::DateTime<chrono::Local>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let cutoff = resolve_cutoff_from_days(days, start_ts, now_local);
    if can_use_hourly_table(conn) {
        if let Some(split) = split_hourly_window(cutoff) {
            return query_aggregated_hybrid(
                conn,
                &split,
                "strftime('%Y-%m-%d', datetime(timestamp, 'unixepoch', 'localtime'))",
                "SUBSTR(hour_bucket, 1, 10)",
            );
        }
    }

    let mut stmt = conn
        .prepare(
            "SELECT strftime('%Y-%m-%d', datetime(timestamp, 'unixepoch', 'localtime')) as day_bucket,
                SUM(input_tokens) as input,
                SUM(output_tokens) as output,
                SUM(cached_tokens) as cached,
                SUM(COALESCE(reasoning_tokens, 0)) as reasoning,
                SUM(total_tokens) as total,
                COUNT(*) as count
         FROM token_usage
         WHERE timestamp >= ?1
         GROUP BY day_bucket
         ORDER BY day_bucket ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([cutoff], read_aggregated_row)
        .map_err(|e| e.to_string())?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

/// Get weekly aggregated stats
pub fn get_weekly_stats(
    weeks: i64,
    start_ts: Option<i64>,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let conn = connect_db()?;
    get_weekly_stats_with_conn(&conn, weeks, start_ts, chrono::Local::now().timestamp())
}

pub(crate) fn get_weekly_stats_with_conn(
    conn: &Connection,
    weeks: i64,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<Vec<TokenStatsAggregated>, String> {
    let cutoff_timestamp = resolve_cutoff_from_weeks(weeks, start_ts, now_ts);
    if can_use_hourly_table(conn) {
        if let Some(split) = split_hourly_window(cutoff_timestamp) {
            return query_aggregated_hybrid(
                conn,
                &split,
                "strftime('%Y-W%W', datetime(timestamp, 'unixepoch', 'localtime'))",
                "strftime('%Y-W%W', hour_bucket)",
            );
        }
    }

    let mut stmt = conn
        .prepare(
            "SELECT strftime('%Y-W%W', datetime(timestamp, 'unixepoch', 'localtime')) as week_bucket,
                SUM(input_tokens) as input, 
                SUM(output_tokens) as output,
                SUM(cached_tokens) as cached,
                SUM(COALESCE(reasoning_tokens, 0)) as reasoning,
                SUM(total_tokens) as total,
                COUNT(*) as count
         FROM token_usage 
         WHERE timestamp >= ?1
         GROUP BY week_bucket
         ORDER BY week_bucket ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([cutoff_timestamp], read_aggregated_row)
        .map_err(|e| e.to_string())?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

/// Get summary statistics for a time range
pub fn get_summary_stats(hours: i64, start_ts: Option<i64>) -> Result<TokenStatsSummary, String> {
    let conn = connect_db()?;
    get_summary_stats_with_conn(&conn, hours, start_ts, chrono::Local::now().timestamp())
}

pub(crate) fn get_summary_stats_with_conn(
    conn: &Connection,
    hours: i64,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<TokenStatsSummary, String> {
    let cutoff = resolve_cutoff_from_hours(hours, start_ts, now_ts);
    if can_use_hourly_table(conn) {
        if split_hourly_window(cutoff).is_some() {
            let hourly = get_hourly_stats_with_conn(conn, hours, start_ts, now_ts)?;
            let mut summary = TokenStatsSummary {
                total_input_tokens: 0,
                total_output_tokens: 0,
                total_cached_tokens: 0,
                total_reasoning_tokens: 0,
                total_tokens: 0,
                total_requests: 0,
                avg_ttft_ms: None,
            };
            for row in hourly {
                summary.total_input_tokens += row.total_input_tokens;
                summary.total_output_tokens += row.total_output_tokens;
                summary.total_cached_tokens += row.total_cached_tokens;
                summary.total_reasoning_tokens += row.total_reasoning_tokens;
                summary.total_tokens += row.total_tokens;
                summary.total_requests += row.request_count;
            }
            summary.avg_ttft_ms = conn
                .query_row(
                    "SELECT ROUND(AVG(ttft_ms), 1) FROM token_usage WHERE timestamp >= ?1 AND ttft_ms IS NOT NULL AND ttft_ms > 0",
                    [cutoff],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            return Ok(summary);
        }
    }

    conn.query_row(
        "SELECT COALESCE(SUM(input_tokens), 0),
                COALESCE(SUM(output_tokens), 0),
                COALESCE(SUM(cached_tokens), 0),
                COALESCE(SUM(COALESCE(reasoning_tokens, 0)), 0),
                COALESCE(SUM(total_tokens), 0),
                COUNT(*),
                ROUND(AVG(CASE WHEN ttft_ms > 0 THEN ttft_ms ELSE NULL END), 1)
         FROM token_usage
         WHERE timestamp >= ?1",
        [cutoff],
        |row| {
            Ok(TokenStatsSummary {
                total_input_tokens: row.get(0)?,
                total_output_tokens: row.get(1)?,
                total_cached_tokens: row.get(2)?,
                total_reasoning_tokens: row.get(3)?,
                total_tokens: row.get(4)?,
                total_requests: row.get(5)?,
                avg_ttft_ms: row.get(6)?,
            })
        },
    )
    .map_err(|e| e.to_string())
}

fn model_column_expr(view_mode: Option<&str>) -> &'static str {
    match view_mode {
        Some("requested") => "COALESCE(NULLIF(requested_model, ''), model)",
        _ => "model",
    }
}

pub fn get_model_stats(
    hours: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
) -> Result<Vec<ModelTokenStats>, String> {
    let conn = connect_db()?;
    get_model_stats_with_conn(
        &conn,
        hours,
        view_mode,
        start_ts,
        chrono::Local::now().timestamp(),
    )
}

pub(crate) fn get_model_stats_with_conn(
    conn: &Connection,
    hours: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<Vec<ModelTokenStats>, String> {
    let cutoff = resolve_cutoff_from_hours(hours, start_ts, now_ts);

    let model_expr = model_column_expr(view_mode);
    let sql = format!(
        "SELECT {col} as agg_model,
                SUM(input_tokens) as input,
                SUM(output_tokens) as output,
                SUM(cached_tokens) as cached,
                SUM(COALESCE(reasoning_tokens, 0)) as reasoning,
                SUM(total_tokens) as total,
                COUNT(*) as count,
                ROUND(AVG(CASE WHEN ttft_ms > 0 THEN ttft_ms ELSE NULL END), 1) as avg_ttft
         FROM token_usage
         WHERE timestamp >= ?1
         GROUP BY agg_model
         ORDER BY total DESC",
        col = model_expr
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([cutoff], |row| {
            Ok(ModelTokenStats {
                model: row.get(0)?,
                total_input_tokens: row.get(1)?,
                total_output_tokens: row.get(2)?,
                total_cached_tokens: row.get(3)?,
                total_reasoning_tokens: row.get(4)?,
                total_tokens: row.get(5)?,
                request_count: row.get(6)?,
                avg_ttft_ms: row.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| e.to_string())?);
    }
    Ok(result)
}

pub fn get_model_trend_minute(
    minutes: i64,
    step_minutes: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
) -> Result<Vec<ModelTrendPoint>, String> {
    let conn = connect_db()?;
    get_model_trend_minute_with_conn(
        &conn,
        minutes,
        step_minutes,
        view_mode,
        start_ts,
        chrono::Local::now().timestamp(),
    )
}

pub(crate) fn get_model_trend_minute_with_conn(
    conn: &Connection,
    minutes: i64,
    step_minutes: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<Vec<ModelTrendPoint>, String> {
    let step_secs = step_minutes.max(1) * 60;
    let cutoff = resolve_cutoff_from_minutes(minutes, start_ts, now_ts);

    let model_expr = model_column_expr(view_mode);
    let sql = format!(
        "SELECT strftime('%Y-%m-%d %H:%M', datetime(timestamp - (timestamp % ?2), 'unixepoch', 'localtime')) as minute_bucket,
                {col} as agg_model,
                SUM(total_tokens) as total
         FROM token_usage
         WHERE timestamp >= ?1
         GROUP BY minute_bucket, agg_model
         ORDER BY minute_bucket ASC",
        col = model_expr
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;

    let mut trend_map: std::collections::BTreeMap<String, std::collections::HashMap<String, u64>> =
        std::collections::BTreeMap::new();

    let rows = stmt
        .query_map(params![cutoff, step_secs], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    for row in rows {
        let (period, model, total) = row.map_err(|e| e.to_string())?;
        trend_map.entry(period).or_default().insert(model, total);
    }

    Ok(trend_map
        .into_iter()
        .map(|(period, model_data)| ModelTrendPoint { period, model_data })
        .collect())
}

pub fn get_model_trend_hourly(
    hours: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
) -> Result<Vec<ModelTrendPoint>, String> {
    let conn = connect_db()?;
    get_model_trend_hourly_with_conn(
        &conn,
        hours,
        view_mode,
        start_ts,
        chrono::Local::now().timestamp(),
    )
}

pub(crate) fn get_model_trend_hourly_with_conn(
    conn: &Connection,
    hours: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
    now_ts: i64,
) -> Result<Vec<ModelTrendPoint>, String> {
    let cutoff = resolve_cutoff_from_hours(hours, start_ts, now_ts);

    let model_expr = model_column_expr(view_mode);
    let sql = format!(
        "SELECT strftime('%Y-%m-%d %H:00', datetime(timestamp, 'unixepoch', 'localtime')) as hour_bucket,
                {col} as agg_model,
                SUM(total_tokens) as total
         FROM token_usage
         WHERE timestamp >= ?1
         GROUP BY hour_bucket, agg_model
         ORDER BY hour_bucket ASC",
        col = model_expr
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;

    let mut trend_map: std::collections::BTreeMap<String, std::collections::HashMap<String, u64>> =
        std::collections::BTreeMap::new();

    let rows = stmt
        .query_map([cutoff], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    for row in rows {
        let (period, model, total) = row.map_err(|e| e.to_string())?;
        trend_map.entry(period).or_default().insert(model, total);
    }

    Ok(trend_map
        .into_iter()
        .map(|(period, model_data)| ModelTrendPoint { period, model_data })
        .collect())
}

pub fn get_model_trend_daily(
    days: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
) -> Result<Vec<ModelTrendPoint>, String> {
    let conn = connect_db()?;
    get_model_trend_daily_with_conn(&conn, days, view_mode, start_ts, chrono::Local::now())
}

pub(crate) fn get_model_trend_daily_with_conn(
    conn: &Connection,
    days: i64,
    view_mode: Option<&str>,
    start_ts: Option<i64>,
    now_local: chrono::DateTime<chrono::Local>,
) -> Result<Vec<ModelTrendPoint>, String> {
    let cutoff = resolve_cutoff_from_days(days, start_ts, now_local);

    let model_expr = model_column_expr(view_mode);
    let sql = format!(
        "SELECT strftime('%Y-%m-%d', datetime(timestamp, 'unixepoch', 'localtime')) as day_bucket,
                {col} as agg_model,
                SUM(total_tokens) as total
         FROM token_usage
         WHERE timestamp >= ?1
         GROUP BY day_bucket, agg_model
         ORDER BY day_bucket ASC",
        col = model_expr
    );

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;

    let mut trend_map: std::collections::BTreeMap<String, std::collections::HashMap<String, u64>> =
        std::collections::BTreeMap::new();

    let rows = stmt
        .query_map([cutoff], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    for row in rows {
        let (period, model, total) = row.map_err(|e| e.to_string())?;
        trend_map.entry(period).or_default().insert(model, total);
    }

    Ok(trend_map
        .into_iter()
        .map(|(period, model_data)| ModelTrendPoint { period, model_data })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_record_and_query() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE token_usage (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp INTEGER NOT NULL,
                account_email TEXT NOT NULL,
                model TEXT NOT NULL,
                requested_model TEXT,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cached_tokens INTEGER NOT NULL DEFAULT 0,
                reasoning_tokens INTEGER NOT NULL DEFAULT 0,
                total_tokens INTEGER NOT NULL DEFAULT 0
            );",
        )
        .unwrap();

        // 模拟：请求 claude-3-7-sonnet，实际路由到了 fable-5
        conn.execute(
            "INSERT INTO token_usage (timestamp, account_email, model, requested_model, input_tokens, output_tokens, cached_tokens, reasoning_tokens, total_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![1_700_000_000, "user@example.com", "fable-5", "claude-3-7-sonnet", 100, 200, 0, 0, 300],
        ).unwrap();

        // 验证按 routed 聚合（默认）
        let expr_routed = model_column_expr(None);
        let sql_routed = format!("SELECT {expr_routed} as agg_model, SUM(total_tokens) FROM token_usage GROUP BY agg_model");
        let (m_routed, total_routed): (String, i64) = conn
            .query_row(&sql_routed, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(m_routed, "fable-5");
        assert_eq!(total_routed, 300);

        // 验证按 requested 聚合
        let expr_requested = model_column_expr(Some("requested"));
        let sql_requested = format!("SELECT {expr_requested} as agg_model, SUM(total_tokens) FROM token_usage GROUP BY agg_model");
        let (m_req, total_req): (String, i64) = conn
            .query_row(&sql_requested, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(m_req, "claude-3-7-sonnet");
        assert_eq!(total_req, 300);

        // 验证历史旧数据迁移逻辑 (针对 requested_model 为 NULL 的老数据)
        conn.execute(
            "INSERT INTO token_usage (timestamp, account_email, model, requested_model, input_tokens, output_tokens, cached_tokens, reasoning_tokens, total_tokens)
             VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8)",
            params![1_700_000_100, "user@example.com", "claude-haiku-4-5-20251001", 50, 50, 0, 0, 100],
        ).unwrap();

        migrate_legacy_unmapped_models(&conn);

        // 迁移后，根据 default_custom_mapping 动态路由解析结果更新 model，requested_model 保留原始请求名
        let expected_routed = crate::proxy::common::model_mapping::resolve_model_route(
            "claude-haiku-4-5-20251001",
            &crate::proxy::config::default_custom_mapping(),
        );
        let (m_migrated, req_migrated): (String, Option<String>) = conn
            .query_row(
                "SELECT model, requested_model FROM token_usage WHERE timestamp = 1700000100",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();

        assert_eq!(m_migrated, expected_routed);
        assert_eq!(req_migrated.as_deref(), Some("claude-haiku-4-5-20251001"));
    }

    fn setup_in_memory_token_usage_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE token_usage (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp INTEGER NOT NULL,
                account_email TEXT NOT NULL,
                model TEXT NOT NULL,
                requested_model TEXT,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cached_tokens INTEGER NOT NULL DEFAULT 0,
                reasoning_tokens INTEGER NOT NULL DEFAULT 0,
                total_tokens INTEGER NOT NULL DEFAULT 0,
                ttft_ms REAL
            );",
        )
        .unwrap();
        conn
    }

    fn insert_usage(
        conn: &Connection,
        timestamp: i64,
        account_email: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) {
        let total = input_tokens + output_tokens;
        conn.execute(
            "INSERT INTO token_usage (timestamp, account_email, model, requested_model, input_tokens, output_tokens, cached_tokens, reasoning_tokens, total_tokens, ttft_ms)
             VALUES (?1, ?2, ?3, ?3, ?4, ?5, 10, 5, ?6, 120.0)",
            params![timestamp, account_email, model, input_tokens, output_tokens, total],
        )
        .unwrap();
    }
    fn setup_hybrid_token_stats_db() -> Connection {
        let conn = setup_in_memory_token_usage_db();
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_token_timestamp_ttft
                ON token_usage (timestamp, ttft_ms)
                WHERE ttft_ms IS NOT NULL AND ttft_ms > 0;
            CREATE TABLE token_stats_hourly (
                hour_bucket TEXT NOT NULL,
                account_email TEXT NOT NULL,
                total_input_tokens INTEGER NOT NULL DEFAULT 0,
                total_output_tokens INTEGER NOT NULL DEFAULT 0,
                total_cached_tokens INTEGER NOT NULL DEFAULT 0,
                total_reasoning_tokens INTEGER NOT NULL DEFAULT 0,
                total_tokens INTEGER NOT NULL DEFAULT 0,
                request_count INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (hour_bucket, account_email)
            );",
        )
        .unwrap();
        conn
    }

    fn agg_signature(
        items: Vec<TokenStatsAggregated>,
    ) -> Vec<(String, u64, u64, u64, u64, u64, u64)> {
        items
            .into_iter()
            .map(|x| {
                (
                    x.period,
                    x.total_input_tokens,
                    x.total_output_tokens,
                    x.total_cached_tokens,
                    x.total_reasoning_tokens,
                    x.total_tokens,
                    x.request_count,
                )
            })
            .collect()
    }

    fn summary_signature(s: TokenStatsSummary) -> (u64, u64, u64, u64, u64, u64, Option<f64>) {
        (
            s.total_input_tokens,
            s.total_output_tokens,
            s.total_cached_tokens,
            s.total_reasoning_tokens,
            s.total_tokens,
            s.total_requests,
            s.avg_ttft_ms,
        )
    }
    #[test]
    fn hybrid_falls_back_to_raw_when_hourly_table_is_empty() {
        use chrono::TimeZone;
        let conn = setup_hybrid_token_stats_db();
        let now_local = chrono::Local
            .with_ymd_and_hms(2025, 3, 15, 14, 40, 0)
            .unwrap();
        let now = now_local.timestamp();

        insert_usage(&conn, now - 100, "a@example.com", "m1", 200, 100);

        let summary = get_summary_stats_with_conn(&conn, 1, None, now).unwrap();
        assert_eq!(summary.total_tokens, 300);
        assert_eq!(summary.total_requests, 1);

        let hourly = get_hourly_stats_with_conn(&conn, 0, None, now).unwrap();
        assert_eq!(hourly.iter().map(|h| h.total_tokens).sum::<u64>(), 300);
    }

    #[test]
    fn hybrid_summary_and_window_queries_read_hourly_tail() {
        use chrono::TimeZone;
        let conn = setup_hybrid_token_stats_db();
        let now_local = chrono::Local
            .with_ymd_and_hms(2025, 3, 15, 14, 40, 0)
            .unwrap();
        let now = now_local.timestamp();
        let cutoff = now - 3600;

        insert_usage(&conn, cutoff + 60, "a@example.com", "m1", 100, 50);

        let next_bucket = chrono::Local
            .with_ymd_and_hms(2025, 3, 15, 14, 0, 0)
            .unwrap()
            .format("%Y-%m-%d %H:00")
            .to_string();
        conn.execute(
            "INSERT INTO token_stats_hourly (hour_bucket, account_email, total_input_tokens, total_output_tokens, total_cached_tokens, total_reasoning_tokens, total_tokens, request_count)
             VALUES (?1, 'a@example.com', 200, 100, 20, 10, 300, 2), (?1, 'b@example.com', 50, 50, 0, 0, 100, 1)",
            [&next_bucket],
        )
        .unwrap();

        let summary = get_summary_stats_with_conn(&conn, 1, None, now).unwrap();
        assert_eq!(
            summary_signature(summary),
            (350, 200, 30, 15, 550, 4, Some(120.0))
        );
        let hourly = get_hourly_stats_with_conn(&conn, 1, None, now).unwrap();
        assert_eq!(hourly.iter().map(|h| h.total_tokens).sum::<u64>(), 550);
        let daily = get_daily_stats_with_conn(&conn, 1, Some(cutoff), now_local).unwrap();
        assert_eq!(daily.iter().map(|d| d.total_tokens).sum::<u64>(), 550);
        let weekly = get_weekly_stats_with_conn(&conn, 1, Some(cutoff), now).unwrap();
        assert_eq!(weekly.iter().map(|w| w.total_tokens).sum::<u64>(), 550);
    }

    #[test]
    fn rolling_hour_cutoff_applies_consistently_across_queries() {
        let conn = setup_in_memory_token_usage_db();
        let now = 1_700_000_000;
        let cutoff = now - 3600;
        insert_usage(&conn, cutoff - 1, "a@example.com", "m1", 100, 100);
        insert_usage(&conn, cutoff, "a@example.com", "m1", 30, 20);
        insert_usage(&conn, now - 1, "b@example.com", "m2", 10, 10);

        let summary = get_summary_stats_with_conn(&conn, 1, None, now).unwrap();
        assert_eq!(summary.total_tokens, 70);
        assert_eq!(summary.total_requests, 2);

        let hourly_sum: u64 =
            agg_signature(get_hourly_stats_with_conn(&conn, 1, None, now).unwrap())
                .into_iter()
                .map(|x| x.5)
                .sum();
        assert_eq!(hourly_sum, 70);
        let minute_sum: u64 =
            agg_signature(get_minute_stats_with_conn(&conn, 60, 1, None, now).unwrap())
                .into_iter()
                .map(|x| x.5)
                .sum();
        assert_eq!(minute_sum, 70);

        let models = get_model_stats_with_conn(&conn, 1, None, None, now).unwrap();
        assert_eq!(models.iter().map(|m| m.total_tokens).sum::<u64>(), 70);
    }
}
