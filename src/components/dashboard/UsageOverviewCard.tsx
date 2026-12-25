import { BarChart3 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { formatCompactNumber } from '../../utils/format';
import { cn } from '../../utils/cn';
import {
    maxModelTokens,
    resolveProxySuccessRate,
    resolveUsageRange,
    selectTopModels,
    type ModelTokenStat,
    type ProxyStatsData,
    type TokenSummaryData,
    type UsageRangeKey,
} from './overviewUtils';

interface UsageOverviewCardProps {
    usageRange: UsageRangeKey;
    onRangeChange: (range: UsageRangeKey) => void;
    summary: TokenSummaryData | null;
    summaryLoading: boolean;
    summaryError: string | null;
    proxyStats: ProxyStatsData | null;
    proxyStatsError: string | null;
    modelsStats: ModelTokenStat[] | null;
    modelsLoading: boolean;
    modelsError: string | null;
}

const RANGE_OPTIONS: UsageRangeKey[] = ['today', '24h', '7d'];

export function UsageOverviewCard({
    usageRange,
    onRangeChange,
    summary,
    summaryLoading,
    summaryError,
    proxyStats,
    proxyStatsError,
    modelsStats,
    modelsLoading,
    modelsError,
}: UsageOverviewCardProps) {
    const { t, i18n } = useTranslation();
    const { startTs } = resolveUsageRange(usageRange);
    const sinceLabel = new Date(startTs * 1000).toLocaleString(i18n.language, {
        month: '2-digit',
        day: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
        hour12: false,
    });

    const rangeLabel = usageRange === 'today'
        ? t('token_stats.today')
        : usageRange === '24h'
            ? t('dashboard.range_24h', '近 24 小时')
            : t('dashboard.range_7d', '近 7 天');

    const topModels = selectTopModels(modelsStats, 5);
    const maxTokens = maxModelTokens(topModels);
    const successRate = resolveProxySuccessRate(proxyStats);

    const kpis = [
        { label: t('token_stats.total_tokens'), value: summary?.total_tokens ?? 0 },
        { label: t('token_stats.input_tokens'), value: summary?.total_input_tokens ?? 0 },
        { label: t('token_stats.output_tokens'), value: summary?.total_output_tokens ?? 0 },
        { label: t('token_stats.cached_token'), value: summary?.total_cached_tokens ?? 0 },
        { label: t('token_stats.requests'), value: summary?.total_requests ?? 0 },
    ];

    return (
        <section className="bg-white dark:bg-[#15161b] rounded-2xl p-4 sm:p-5 shadow-sm dark:shadow-xl dark:shadow-black/40 border border-gray-100 dark:border-white/[0.10] space-y-4">
            <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
                <div className="flex items-center gap-2 min-w-0">
                    <div className="p-1.5 rounded-lg bg-emerald-50 dark:bg-emerald-500/15 text-emerald-600 dark:text-emerald-400">
                        <BarChart3 className="w-4 h-4" aria-hidden="true" />
                    </div>
                    <h2 className="text-sm font-bold text-gray-900 dark:text-zinc-100">{t('dashboard.usage_overview', '用量概览')}</h2>
                </div>

                <div className="flex items-center gap-3 flex-wrap">
                    <div className="flex items-center bg-gray-100 dark:bg-white/[0.06] p-1 rounded-xl text-xs" role="group" aria-label={t('dashboard.usage_range_label', '用量统计时间范围')}>
                        {RANGE_OPTIONS.map(opt => (
                            <button
                                key={opt}
                                type="button"
                                aria-pressed={usageRange === opt}
                                onClick={() => onRangeChange(opt)}
                                className={cn(
                                    'px-2.5 py-1 rounded-lg font-medium transition-all cursor-pointer whitespace-nowrap',
                                    usageRange === opt
                                        ? 'bg-white dark:bg-zinc-800 text-blue-600 dark:text-blue-300 shadow-sm font-bold'
                                        : 'text-gray-500 dark:text-zinc-400 hover:text-gray-800 dark:hover:text-zinc-200'
                                )}
                            >
                                {opt === 'today'
                                    ? t('token_stats.today')
                                    : opt === '24h'
                                        ? t('dashboard.range_24h_short', '24 小时')
                                        : t('dashboard.range_7d_short', '7 天')}
                            </button>
                        ))}
                    </div>
                </div>
            </div>

            <p className="text-[11px] text-gray-500 dark:text-zinc-400">
                {t('dashboard.usage_range_caption', {
                    range: rangeLabel,
                    time: sinceLabel,
                    defaultValue: 'Token 统计范围：{{range}}（自 {{time}} 起，本地时间）',
                })}
            </p>

            {summaryError && (
                <p dir="auto" className="text-xs text-rose-600 dark:text-rose-400 bg-rose-50 dark:bg-rose-500/10 rounded-xl px-3 py-2 break-words">
                    {summaryError}
                </p>
            )}

            <div className="relative">
                <div className={cn('grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-5 gap-3 transition-opacity', summaryLoading && summary && 'opacity-60')}>
                    {summaryLoading && !summary
                        ? Array.from({ length: 5 }).map((_, i) => (
                            <div key={i} className="rounded-xl bg-gray-50 dark:bg-white/[0.03] border border-gray-100 dark:border-white/[0.06] p-3 space-y-2">
                                <div className="h-3 w-16 rounded bg-gray-200 dark:bg-white/10 animate-pulse" />
                                <div className="h-6 w-20 rounded bg-gray-200 dark:bg-white/10 animate-pulse" />
                            </div>
                        ))
                        : kpis.map(kpi => (
                            <div key={kpi.label} className="rounded-xl bg-gray-50 dark:bg-white/[0.03] border border-gray-100 dark:border-white/[0.06] p-3 min-w-0">
                                <p className="text-[11px] text-gray-500 dark:text-zinc-400 truncate">{kpi.label}</p>
                                <p className="text-xl sm:text-2xl font-black font-mono tabular-nums text-gray-900 dark:text-white mt-1 truncate" title={summary ? kpi.value.toLocaleString() : undefined}>
                                    {summary ? formatCompactNumber(kpi.value) : '-'}
                                </p>
                            </div>
                        ))}
                </div>
            </div>

            {summary && !summaryError && summary.total_requests === 0 && !summaryLoading && (
                <p className="text-xs text-gray-500 dark:text-zinc-400">{t('dashboard.no_usage_in_range', '该时间范围内暂无 Token 用量记录')}</p>
            )}

            {/* 反代进程累计请求结果（与上方 Token 时间窗口口径不同，单独标注） */}
            <div className="rounded-xl border border-gray-100 dark:border-white/[0.08] bg-gray-50/60 dark:bg-white/[0.02] px-3.5 py-3">
                <div className="flex flex-wrap items-center justify-between gap-2 mb-2">
                    <span className="text-[11px] font-semibold text-gray-600 dark:text-zinc-300">
                        {t('dashboard.proxy_lifetime_stats', '反代服务累计（本次服务启动以来）')}
                    </span>
                    {successRate !== null && (
                        <span className="text-[11px] font-mono font-bold text-emerald-600 dark:text-emerald-400">
                            {t('dashboard.success_rate', '成功率')} {successRate}%
                        </span>
                    )}
                </div>
                {proxyStatsError ? (
                    <p dir="auto" className="text-xs text-rose-600 dark:text-rose-400 break-words">{proxyStatsError}</p>
                ) : (
                    <div className="flex flex-wrap items-center gap-x-6 gap-y-1 text-xs font-mono tabular-nums">
                        <span className="text-gray-700 dark:text-zinc-200">
                            {t('token_stats.requests')} <strong className="ms-1">{proxyStats ? proxyStats.total_requests.toLocaleString() : '-'}</strong>
                        </span>
                        <span className="text-emerald-600 dark:text-emerald-400">
                            {t('dashboard.success_requests', '成功')} <strong className="ms-1">{proxyStats ? proxyStats.success_count.toLocaleString() : '-'}</strong>
                        </span>
                        <span className="text-rose-600 dark:text-rose-400">
                            {t('dashboard.failed_requests', '失败')} <strong className="ms-1">{proxyStats ? proxyStats.error_count.toLocaleString() : '-'}</strong>
                        </span>
                    </div>
                )}
            </div>

            {/* Top 模型 */}
            <div className="space-y-2.5">
                <h3 className="text-xs font-bold text-gray-700 dark:text-zinc-300">{t('token_stats.top_models')}</h3>
                {modelsError ? (
                    <p dir="auto" className="text-xs text-rose-600 dark:text-rose-400 break-words">{modelsError}</p>
                ) : modelsLoading && !modelsStats ? (
                    <div className="space-y-2">
                        {[0, 1, 2].map(i => (
                            <div key={i} className="h-7 rounded-lg bg-gray-100 dark:bg-white/[0.05] animate-pulse" />
                        ))}
                    </div>
                ) : topModels.length === 0 ? (
                    <p className="text-xs text-gray-400 dark:text-zinc-500 py-2">{t('token_stats.no_data')}</p>
                ) : (
                    <div className="space-y-2">
                        {topModels.map(m => {
                            const pct = maxTokens > 0 ? Math.max(4, Math.round((m.total_tokens / maxTokens) * 100)) : 0;
                            return (
                                <div key={m.model} className="space-y-1">
                                    <div className="flex items-center justify-between gap-3 text-xs">
                                        <code dir="ltr" className="font-mono text-gray-800 dark:text-zinc-200 truncate min-w-0" title={m.model}>
                                            {m.model}
                                        </code>
                                        <span className="font-mono tabular-nums text-gray-600 dark:text-zinc-400 shrink-0">
                                            <strong className="text-gray-900 dark:text-zinc-100">{formatCompactNumber(m.total_tokens)}</strong>
                                            <span className="ms-2 text-[11px] text-gray-400">{m.request_count} {t('token_stats.requests_unit')}</span>
                                        </span>
                                    </div>
                                    <div className="h-1.5 rounded-full bg-gray-100 dark:bg-white/10 overflow-hidden">
                                        <div className="h-full rounded-full bg-gradient-to-r from-blue-500 to-cyan-400" style={{ width: `${pct}%` }} />
                                    </div>
                                </div>
                            );
                        })}
                    </div>
                )}
            </div>
        </section>
    );
}
