import { useCallback, useEffect, useRef, useState } from 'react';
import {
    Maximize2, RefreshCw, Power, Feather, Pin, X,
    Play, Square, Zap,
} from 'lucide-react';
import { useViewStore } from '../../stores/useViewStore';
import { useConfigStore } from '../../stores/useConfigStore';
import { useAcpStore } from '../../stores/useAcpStore';
import { isTauri } from '../../utils/env';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from 'react-i18next';
import clsx from 'clsx';
import { formatCompactNumber } from '../../utils/format';
import { request } from '../../utils/request';
import { resolveAcpBadgeKind } from '../../utils/acp';
import { showToast } from '../common/ToastContainer';
import { AcpStatusBadge } from '../dashboard/AcpStatusBadge';
import { CopyButton } from '../dashboard/CopyButton';
import { toErrorMessage, type ProxyStatusInfo } from '../dashboard/useDashboardData';
import {
    normalizeLogTimestampMs,
    resolveLogModel,
    resolveUsageRange,
    type LastRequestInfo,
    type TokenSummaryData,
} from '../dashboard/overviewUtils';

export default function MiniView() {
    const { setMiniView } = useViewStore();
    const { config, saveConfig, loadConfig } = useConfigStore();
    const { status: acpStatus, loading: acpLoading, loadError: acpLoadError, fetchStatus } = useAcpStore();
    const { t } = useTranslation();

    const [isPinned, setIsPinned] = useState(false);
    const [refreshing, setRefreshing] = useState(false);
    const [proxyActionLoading, setProxyActionLoading] = useState(false);

    const [proxyStatus, setProxyStatus] = useState<ProxyStatusInfo | null>(null);
    const [proxyError, setProxyError] = useState<string | null>(null);
    const [summary, setSummary] = useState<TokenSummaryData | null>(null);
    const [summaryError, setSummaryError] = useState<string | null>(null);
    const [lastLog, setLastLog] = useState<LastRequestInfo | null>(null);
    const [logsError, setLogsError] = useState<string | null>(null);

    const mountedRef = useRef(true);

    const refreshData = useCallback(async () => {
        if (!mountedRef.current) return;
        setRefreshing(true);
        const acpTask = fetchStatus();
        const proxyTask = request<ProxyStatusInfo>('get_proxy_status')
            .then(res => {
                if (!mountedRef.current) return;
                setProxyStatus({
                    running: !!res?.running,
                    port: Number(res?.port ?? 0),
                    base_url: typeof res?.base_url === 'string' ? res.base_url : '',
                });
                setProxyError(null);
            })
            .catch(err => {
                if (!mountedRef.current) return;
                setProxyError(toErrorMessage(err));
            });

        const summaryTask = request<TokenSummaryData>('get_token_stats_summary', resolveUsageRange('today'))
            .then(res => {
                if (!mountedRef.current) return;
                setSummary({
                    total_input_tokens: Number(res?.total_input_tokens ?? 0),
                    total_output_tokens: Number(res?.total_output_tokens ?? 0),
                    total_cached_tokens: Number(res?.total_cached_tokens ?? 0),
                    total_tokens: Number(res?.total_tokens ?? 0),
                    total_requests: Number(res?.total_requests ?? 0),
                });
                setSummaryError(null);
            })
            .catch(err => {
                if (!mountedRef.current) return;
                setSummaryError(toErrorMessage(err));
            });

        const logsTask = request<LastRequestInfo[]>('get_proxy_logs_filtered', {
            filter: '',
            errorsOnly: false,
            limit: 1,
            offset: 0,
        })
            .then(res => {
                if (!mountedRef.current) return;
                setLastLog(Array.isArray(res) && res.length > 0 ? res[0] : null);
                setLogsError(null);
            })
            .catch(err => {
                if (!mountedRef.current) return;
                setLogsError(toErrorMessage(err));
            });

        await Promise.all([acpTask, proxyTask, summaryTask, logsTask]);
        if (mountedRef.current) setRefreshing(false);
    }, [fetchStatus]);

    useEffect(() => {
        mountedRef.current = true;
        if (!useConfigStore.getState().config) {
            void loadConfig();
        }
        void refreshData();

        const handleFocus = () => {
            void loadConfig();
            void refreshData();
        };
        window.addEventListener('focus', handleFocus);

        if (isTauri()) {
            invoke<boolean>('is_mini_view_pinned')
                .then(pinned => {
                    if (mountedRef.current) setIsPinned(!!pinned);
                })
                .catch(() => {});
        }

        return () => {
            mountedRef.current = false;
            window.removeEventListener('focus', handleFocus);
        };
    }, [loadConfig, refreshData]);

    // 保持迷你窗口置顶状态与图钉同步
    useEffect(() => {
        if (isTauri()) {
            getCurrentWindow().setAlwaysOnTop(isPinned).catch(() => {});
        }
    }, [isPinned]);

    // 支持 ESC 快捷键一键收起迷你悬浮窗至托盘
    useEffect(() => {
        const handleKeyDown = (e: KeyboardEvent) => {
            if (e.key === 'Escape' && isTauri()) {
                invoke('hide_mini_view').catch(() => {});
            }
        };
        window.addEventListener('keydown', handleKeyDown);
        return () => window.removeEventListener('keydown', handleKeyDown);
    }, []);

    const handleTogglePin = async () => {
        const next = !isPinned;
        setIsPinned(next);
        if (isTauri()) {
            try {
                await invoke('set_mini_view_pinned', { pinned: next });
                await getCurrentWindow().setAlwaysOnTop(next);
            } catch (e) {
                console.error('Failed to toggle pin always-on-top:', e);
            }
        }
    };

    const handleClose = async () => {
        if (isTauri()) {
            await invoke('hide_mini_view').catch(() => {});
        } else {
            setMiniView(false);
        }
    };

    const handleMaximize = () => {
        if (isTauri()) {
            invoke('switch_to_main_window').catch(err => {
                console.error('Failed to switch to main window:', err);
            });
        } else {
            setMiniView(false);
        }
    };

    const handleQuitApp = async () => {
        if (isTauri()) {
            try {
                await invoke('exit_app');
            } catch (e) {
                console.error('Failed to exit app:', e);
            }
        }
    };

    const handleToggleLightweight = async () => {
        if (!config) return;
        try {
            await saveConfig({ ...config, lightweight_mode: !config.lightweight_mode }, true);
        } catch (e) {
            console.error('Failed to toggle lightweight mode:', e);
        }
    };

    const handleToggleProxy = async () => {
        if (proxyActionLoading) return;
        setProxyActionLoading(true);
        try {
            if (proxyStatus?.running) {
                await useConfigStore.getState().mutateConfig(() => request('stop_proxy_service'));
            } else {
                await useConfigStore.getState().mutateConfig(current =>
                    request('start_proxy_service', { config: current.proxy })
                );
            }
            await refreshData();
        } catch (err) {
            showToast(t('proxy.dialog.operate_failed', { error: toErrorMessage(err) }), 'error');
            void refreshData();
        } finally {
            if (mountedRef.current) setProxyActionLoading(false);
        }
    };

    const badgeKind = resolveAcpBadgeKind(acpStatus, acpLoadError);
    const acpErrorText = acpLoadError || acpStatus?.error?.trim() || '';
    const loginCommand = acpStatus?.login_command?.trim() || '';
    const running = !!proxyStatus?.running;

    const logTimestampMs = lastLog ? normalizeLogTimestampMs(lastLog.timestamp) : 0;
    const logTimeLabel = logTimestampMs ? new Date(logTimestampMs).toLocaleTimeString() : '';
    const logStatusOk = lastLog ? lastLog.status >= 200 && lastLog.status < 300 : false;

    return (
        <div className={clsx(
            'w-full h-full flex flex-col bg-white/95 dark:bg-[#15161a]/95 backdrop-blur-2xl rounded-2xl border border-gray-200/80 dark:border-white/[0.12] overflow-hidden select-none',
            !isTauri() && 'shadow-2xl'
        )}>
            {/* 顶栏：状态标题 + 拖拽区 + 刷新 / 置顶 / 关闭 */}
            <div
                className="flex-none h-9 flex items-center justify-between pl-3 pr-2 bg-gray-50/80 dark:bg-white/[0.03] rounded-t-2xl border-b border-gray-100 dark:border-white/[0.06] cursor-default"
                data-tauri-drag-region
                onMouseDown={(e) => {
                    const target = e.target as HTMLElement;
                    if (target.closest('button, a, input')) return;
                    if (isTauri()) {
                        getCurrentWindow().startDragging().catch(() => {});
                    }
                }}
            >
                <div className="flex items-center gap-1.5 text-xs font-bold text-gray-700 dark:text-zinc-200" data-tauri-drag-region>
                    <Zap className="w-3.5 h-3.5 text-indigo-500" aria-hidden="true" />
                    <span data-tauri-drag-region>ACP</span>
                </div>

                <div
                    className="flex-1 h-full cursor-move"
                    data-tauri-drag-region
                    onMouseDown={(e) => {
                        e.preventDefault();
                        if (isTauri()) getCurrentWindow().startDragging().catch(() => {});
                    }}
                />

                <div className="flex items-center gap-0.5 shrink-0" onMouseDown={e => e.stopPropagation()}>
                    <button
                        type="button"
                        onClick={() => void refreshData()}
                        disabled={refreshing}
                        className="p-1 rounded-lg text-gray-500 hover:text-gray-900 dark:text-gray-400 dark:hover:text-white hover:bg-black/[0.04] dark:hover:bg-white/[0.08] transition-colors cursor-pointer"
                        title={t('common.refresh')}
                    >
                        <RefreshCw size={13} className={clsx(refreshing && 'animate-spin text-blue-500')} />
                    </button>
                    <button
                        type="button"
                        onClick={() => void handleTogglePin()}
                        className={clsx(
                            'p-1 rounded-lg transition-colors cursor-pointer',
                            isPinned
                                ? 'text-blue-500 bg-blue-50 dark:bg-blue-900/30 dark:text-blue-400'
                                : 'text-gray-400 hover:text-gray-700 dark:hover:text-gray-200 hover:bg-black/[0.04] dark:hover:bg-white/[0.08]'
                        )}
                        title={isPinned ? t('tray.unpin_desc') : t('tray.pin_desc')}
                    >
                        <Pin size={13} className={clsx('transition-transform', isPinned && 'fill-current rotate-45')} />
                    </button>
                    <button
                        type="button"
                        onClick={() => void handleClose()}
                        className="p-1 rounded-lg text-gray-400 hover:text-gray-700 dark:hover:text-gray-200 hover:bg-black/[0.04] dark:hover:bg-white/[0.08] transition-colors cursor-pointer"
                        title={`${t('common.close')} (Esc)`}
                    >
                        <X size={13} />
                    </button>
                </div>
            </div>

            {/* 内容区：上游 / 反代开关 / 今日用量 / 最近一次请求 */}
            <div className="flex-1 min-h-0 overflow-y-auto overflow-x-hidden p-2 space-y-1.5">
                {/* 上游状态 */}
                <div className="rounded-xl border border-gray-100 dark:border-white/[0.08] bg-gray-50/70 dark:bg-white/[0.03] px-2.5 py-2 space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                        <AcpStatusBadge kind={badgeKind} loading={acpLoading && !acpStatus} compact />
                        <span className="text-[10px] text-gray-500 dark:text-zinc-400 font-mono truncate" dir="ltr">
                            {acpStatus?.agy_version ? `v${acpStatus.agy_version}` : ''}
                            {acpStatus ? ` · ${t('proxy.config.acp.models_count', { count: acpStatus.models.length })}` : ''}
                        </span>
                    </div>

                    {badgeKind === 'not_logged_in' && loginCommand && (
                        <div className="rounded-lg bg-amber-50 dark:bg-amber-500/10 border border-amber-200/70 dark:border-amber-500/20 px-2 py-1.5 space-y-1">
                            <div className="flex items-center gap-1.5">
                                <code dir="ltr" className="flex-1 min-w-0 font-mono text-[10px] text-amber-900 dark:text-amber-200 truncate" title={loginCommand}>
                                    {loginCommand}
                                </code>
                                <CopyButton text={loginCommand} className="px-1 py-0.5" />
                            </div>
                            <p className="text-[10px] text-amber-700 dark:text-amber-300">
                                {t('dashboard.mini_login_hint', '在终端执行登录命令后点击刷新')}
                            </p>
                        </div>
                    )}

                    {acpErrorText && badgeKind === 'error' && (
                        <p dir="auto" className="text-[10px] text-rose-600 dark:text-rose-400 line-clamp-2 break-words" title={acpErrorText}>
                            {acpErrorText}
                        </p>
                    )}
                </div>

                {/* 反代服务开关 */}
                <div className="rounded-xl border border-gray-100 dark:border-white/[0.08] bg-gray-50/70 dark:bg-white/[0.03] px-2.5 py-2 space-y-1">
                    <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-1.5 min-w-0 text-xs">
                            <span className={clsx('w-1.5 h-1.5 rounded-full shrink-0', running ? 'bg-emerald-500' : 'bg-gray-400')} />
                            <span className="font-semibold text-gray-700 dark:text-zinc-200 shrink-0">
                                {t('dashboard.proxy_service_short', '反代服务')}
                            </span>
                            <span className="text-[10px] text-gray-500 dark:text-zinc-400 truncate">
                                {running ? t('proxy.status.running') : t('proxy.status.stopped')}
                            </span>
                        </div>
                        <button
                            type="button"
                            onClick={() => void handleToggleProxy()}
                            disabled={proxyActionLoading}
                            className={clsx(
                                'inline-flex items-center gap-1 px-2 py-0.5 rounded-lg text-[10px] font-semibold transition-colors cursor-pointer shrink-0 disabled:opacity-60',
                                running
                                    ? 'bg-gray-200/80 hover:bg-gray-200 text-gray-800 dark:bg-white/10 dark:text-zinc-200'
                                    : 'bg-blue-600 hover:bg-blue-700 text-white'
                            )}
                        >
                            {running ? <Square className="w-2.5 h-2.5" /> : <Play className="w-2.5 h-2.5" />}
                            {proxyActionLoading
                                ? '...'
                                : running ? t('proxy.action.stop') : t('proxy.action.start')}
                        </button>
                    </div>
                    {(proxyStatus?.base_url || proxyError) && (
                        <p
                            dir="ltr"
                            className={clsx(
                                'text-[10px] font-mono truncate text-left',
                                proxyError ? 'text-rose-500' : 'text-gray-400 dark:text-zinc-500'
                            )}
                            title={proxyError || proxyStatus?.base_url}
                        >
                            {proxyError || proxyStatus?.base_url}
                        </p>
                    )}
                </div>

                {/* 今日用量 */}
                <div className="rounded-xl border border-gray-100 dark:border-white/[0.08] bg-gray-50/70 dark:bg-white/[0.03] px-2.5 py-2">
                    <div className="flex items-center justify-between mb-1">
                        <span className="text-[10px] font-semibold text-gray-600 dark:text-zinc-300">{t('dashboard.today_usage', '今日用量')}</span>
                        <span className="text-[9px] text-gray-400 dark:text-zinc-500">{t('token_stats.today')}</span>
                    </div>
                    {summaryError ? (
                        <p dir="auto" className="text-[10px] text-rose-500 line-clamp-1" title={summaryError}>{summaryError}</p>
                    ) : (
                        <div className="grid grid-cols-2 gap-2">
                            <div>
                                <p className="text-sm font-black font-mono tabular-nums text-gray-900 dark:text-white leading-tight">
                                    {summary ? summary.total_requests.toLocaleString() : '-'}
                                </p>
                                <p className="text-[9px] text-gray-500 dark:text-zinc-400">{t('token_stats.requests')}</p>
                            </div>
                            <div>
                                <p className="text-sm font-black font-mono tabular-nums text-gray-900 dark:text-white leading-tight" title={summary ? String(summary.total_tokens) : undefined}>
                                    {summary ? formatCompactNumber(summary.total_tokens) : '-'}
                                </p>
                                <p className="text-[9px] text-gray-500 dark:text-zinc-400">{t('token_stats.total_tokens')}</p>
                            </div>
                        </div>
                    )}
                </div>

                {/* 最近一次请求 */}
                <div className="rounded-xl border border-gray-100 dark:border-white/[0.08] bg-gray-50/70 dark:bg-white/[0.03] px-2.5 py-2">
                    <div className="flex items-center justify-between gap-2 mb-1">
                        <span className="text-[10px] font-semibold text-gray-600 dark:text-zinc-300">{t('dashboard.last_request', '最近一次请求')}</span>
                        {logTimeLabel && <span className="text-[9px] text-gray-400 font-mono">{logTimeLabel}</span>}
                    </div>
                    {logsError ? (
                        <p dir="auto" className="text-[10px] text-rose-500 line-clamp-1" title={logsError}>{logsError}</p>
                    ) : lastLog ? (
                        <div className="space-y-0.5">
                            <div className="flex items-center justify-between gap-2">
                                <code dir="ltr" className="text-[11px] font-mono text-gray-800 dark:text-zinc-100 truncate min-w-0" title={resolveLogModel(lastLog)}>
                                    {resolveLogModel(lastLog) || '-'}
                                </code>
                                <span className={clsx(
                                    'text-[10px] font-mono font-bold px-1.5 rounded shrink-0',
                                    logStatusOk
                                        ? 'bg-emerald-50 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-300'
                                        : 'bg-rose-50 text-rose-600 dark:bg-rose-500/15 dark:text-rose-300'
                                )}>
                                    {lastLog.status}
                                </span>
                            </div>
                            <p className="text-[9px] text-gray-400 dark:text-zinc-500 font-mono">
                                {lastLog.duration} ms
                            </p>
                        </div>
                    ) : (
                        <p className="text-[10px] text-gray-400 dark:text-zinc-500">{t('monitor.table.empty')}</p>
                    )}
                </div>
            </div>

            {/* 底部托盘综合控制栏 */}
            <div
                className="flex-none h-10 bg-gray-50/95 dark:bg-black/40 rounded-b-2xl flex items-center justify-between px-2.5 text-[11px] text-gray-500 dark:text-gray-400 border-t border-gray-100 dark:border-white/[0.06] cursor-default"
                data-tauri-drag-region
                onMouseDown={(e) => {
                    const target = e.target as HTMLElement;
                    if (target.closest('button, a, input')) return;
                    if (isTauri()) getCurrentWindow().startDragging().catch(() => {});
                }}
            >
                <div
                    onClick={() => void handleToggleLightweight()}
                    className="flex items-center gap-1 cursor-pointer hover:opacity-80 transition-opacity"
                    title={t('settings.lightweight_mode_desc', '开启后退出或最小化到托盘将彻底释放 WebView 内存')}
                >
                    <Feather size={12} className={clsx(config?.lightweight_mode ? 'text-emerald-500' : 'text-gray-400')} />
                    <span className="font-medium text-gray-600 dark:text-gray-300">
                        {t('dashboard.mini_lightweight_short', '轻量')}
                    </span>
                    <div className={clsx(
                        'w-6 h-3.5 rounded-full p-0.5 transition-colors relative flex items-center',
                        config?.lightweight_mode ? 'bg-emerald-500' : 'bg-gray-300 dark:bg-zinc-600'
                    )}>
                        <div className={clsx(
                            'w-2.5 h-2.5 rounded-full bg-white shadow-xs transition-transform',
                            config?.lightweight_mode ? 'translate-x-2.5' : 'translate-x-0'
                        )} />
                    </div>
                </div>

                <button
                    type="button"
                    onClick={handleMaximize}
                    className="flex items-center gap-1.5 px-3 py-1 rounded-xl text-[11px] font-semibold bg-white dark:bg-zinc-800 hover:bg-gray-100 dark:hover:bg-zinc-700 text-gray-800 dark:text-zinc-100 border border-gray-200/90 dark:border-white/10 shadow-xs transition-all active:scale-95 cursor-pointer"
                    title={t('tray.open_console')}
                >
                    <Maximize2 size={11} className="text-blue-500" />
                    <span>{t('tray.open_console')}</span>
                </button>

                <button
                    type="button"
                    onClick={() => void handleQuitApp()}
                    className="p-1 rounded-lg text-gray-400 hover:text-rose-500 hover:bg-rose-50 dark:hover:bg-rose-950/30 transition-colors cursor-pointer"
                    title={t('tray.quit')}
                    aria-label={t('tray.quit')}
                >
                    <Power size={13} />
                </button>
            </div>
        </div>
    );
}
