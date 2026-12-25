export type UsageRangeKey = 'today' | '24h' | '7d';

export interface TokenSummaryData {
    total_input_tokens: number;
    total_output_tokens: number;
    total_cached_tokens: number;
    total_reasoning_tokens?: number;
    total_tokens: number;
    total_requests: number;
    avg_ttft_ms?: number | null;
}

export interface ProxyStatsData {
    total_requests: number;
    success_count: number;
    error_count: number;
}

export interface ModelTokenStat {
    model: string;
    total_input_tokens?: number;
    total_output_tokens?: number;
    total_tokens: number;
    request_count: number;
}

export interface LastRequestInfo {
    id?: string;
    timestamp: number;
    model?: string | null;
    mapped_model?: string | null;
    status: number;
    duration: number;
    error?: string | null;
}

function localDayStartSeconds(now: Date, daysAgo: number): number {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - daysAgo, 0, 0, 0, 0);
    return Math.max(0, Math.floor(d.getTime() / 1000));
}

/** 与 TokenStats 页的今日 / 近 24h / 近 7 天口径保持一致；startTs 为秒级 Unix 时间戳。 */
export function resolveUsageRange(
    range: UsageRangeKey,
    now: Date = new Date()
): { hours: number; startTs: number } {
    const nowSec = Math.floor(now.getTime() / 1000);
    switch (range) {
        case 'today':
            return { hours: 24, startTs: localDayStartSeconds(now, 0) };
        case '24h':
            return { hours: 24, startTs: Math.max(0, nowSec - 86400) };
        case '7d':
            return { hours: 168, startTs: localDayStartSeconds(now, 6) };
    }
}

export function filterModels(models: readonly string[] | null | undefined, query: string): string[] {
    if (!Array.isArray(models)) return [];
    const seen = new Set<string>();
    const unique: string[] = [];
    for (const item of models) {
        if (typeof item !== 'string') continue;
        const name = item.trim();
        if (!name || seen.has(name)) continue;
        seen.add(name);
        unique.push(name);
    }
    const q = query.trim().toLowerCase();
    if (!q) return unique;
    return unique.filter(name => name.toLowerCase().includes(q));
}

export function selectTopModels(
    models: readonly ModelTokenStat[] | null | undefined,
    limit = 5
): ModelTokenStat[] {
    if (!Array.isArray(models) || limit <= 0) return [];
    return models
        .filter(m => m && typeof m.model === 'string' && m.model.trim().length > 0)
        .map(m => ({
            ...m,
            model: m.model,
            total_tokens: Number.isFinite(m.total_tokens) ? Math.max(0, m.total_tokens) : 0,
            request_count: Number.isFinite(m.request_count) ? Math.max(0, m.request_count) : 0,
        }))
        .filter(m => m.total_tokens > 0 || m.request_count > 0)
        .sort((a, b) =>
            b.total_tokens - a.total_tokens ||
            b.request_count - a.request_count ||
            a.model.localeCompare(b.model)
        )
        .slice(0, limit);
}

export function maxModelTokens(models: readonly ModelTokenStat[]): number {
    return models.reduce((max, m) => Math.max(max, m.total_tokens), 0);
}

/** 返回 0-100 的百分比（保留 1 位小数）；无请求时返回 null。 */
export function resolveProxySuccessRate(stats: ProxyStatsData | null | undefined): number | null {
    if (!stats || !Number.isFinite(stats.total_requests) || stats.total_requests <= 0) return null;
    return Math.round((stats.success_count / stats.total_requests) * 1000) / 10;
}

/** 数据库日志 timestamp 为毫秒，内存监控日志为秒，统一归一为毫秒。 */
export function normalizeLogTimestampMs(timestamp: number): number {
    if (!Number.isFinite(timestamp) || timestamp <= 0) return 0;
    return timestamp < 1e11 ? Math.round(timestamp * 1000) : Math.round(timestamp);
}

export function resolveLogModel(log: Pick<LastRequestInfo, 'model' | 'mapped_model'>): string {
    return log.model?.trim() || log.mapped_model?.trim() || '';
}
